//! The GitHub App token mint (design D5): a JWT signed with the App's private key buys a
//! one-hour installation token. Errors never carry the key, the JWT or a response body.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use df_core::routing::RoutingTable;
use df_core::{
    ApiUrl, CredentialKind, CredentialRef, CredentialTokenError, MintRetry, SecretStore,
};
use jiff::Timestamp;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::{Client, Method, Response, StatusCode, redirect};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use super::Clock;
use super::jwt;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Wait for a rate limit that names none.
const DEFAULT_RATE_LIMIT_WAIT_SECONDS: u32 = 60;
/// A response body is only inspected for a rate limit message; this much is read.
const MAX_BODY_BYTES: usize = 16 * 1024;

/// An installation token with its expiry and the login of the bot behind it.
pub(crate) struct Minted {
    pub(crate) token: SecretString,
    pub(crate) expires_at: Timestamp,
    /// `<slug>[bot]`.
    pub(crate) bot_login: String,
}

/// Obtains a token for a `github-app` credential.
#[async_trait]
pub(crate) trait Mint: Send + Sync {
    async fn mint(&self, credential: &CredentialRef) -> Result<Minted, CredentialTokenError>;
}

/// The minter that talks to GitHub.
pub(crate) struct GitHubAppMinter {
    secrets: Arc<dyn SecretStore>,
    http: Client,
    routes: RoutingTable,
    clock: Arc<dyn Clock>,
}

#[derive(Deserialize)]
struct AppInfo {
    slug: Option<String>,
}

#[derive(Deserialize)]
struct InstallationToken {
    token: String,
    expires_at: String,
}

impl GitHubAppMinter {
    pub(crate) fn new(
        secrets: Arc<dyn SecretStore>,
        routes: RoutingTable,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, reqwest::Error> {
        Self::with_timeout(secrets, routes, clock, REQUEST_TIMEOUT)
    }

    /// Like [`Self::new`] with `timeout` per request.
    pub(crate) fn with_timeout(
        secrets: Arc<dyn SecretStore>,
        routes: RoutingTable,
        clock: Arc<dyn Clock>,
        timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        let http = Client::builder()
            .timeout(timeout)
            .redirect(redirect::Policy::none())
            .user_agent("dark-factory")
            .build()?;
        Ok(Self {
            secrets,
            http,
            routes,
            clock,
        })
    }

    /// Refuses an API URL that no GitHub route has (design D4). A route has `http://` only when
    /// the table allows plain HTTP (`network.allowPlainHttp`), so this also refuses plain HTTP
    /// without it.
    fn check_api_url(
        &self,
        credential: &CredentialRef,
        api_url: &ApiUrl,
    ) -> Result<(), CredentialTokenError> {
        if self.routes.serves(&credential.kind) {
            return Ok(());
        }
        Err(CredentialTokenError::Invalid {
            credential: credential.name.clone(),
            reason: format!(
                "API URL `{api_url}` is not the API URL of a route served by the GitHub plugin \
                 (plain HTTP needs `network.allowPlainHttp`)"
            ),
        })
    }

    async fn private_key(
        &self,
        credential: &CredentialRef,
    ) -> Result<ring::signature::RsaKeyPair, CredentialTokenError> {
        let CredentialKind::GitHubApp { secret_ref, .. } = &credential.kind else {
            return Err(CredentialTokenError::Invalid {
                credential: credential.name.clone(),
                reason: "not a GitHub App credential".into(),
            });
        };
        let pem =
            self.secrets
                .get(secret_ref)
                .await
                .map_err(|source| CredentialTokenError::Secret {
                    credential: credential.name.clone(),
                    source,
                })?;
        jwt::load_key(pem.expose_secret()).map_err(|error| CredentialTokenError::Invalid {
            credential: credential.name.clone(),
            reason: format!("secret `{secret_ref}`: {error}"),
        })
    }

    /// Sends one request with the App's JWT and returns its body on `expect`, else the mapped
    /// error.
    async fn send(
        &self,
        credential: &CredentialRef,
        method: Method,
        url: &str,
        jwt: &str,
        expect: StatusCode,
    ) -> Result<bytes::Bytes, CredentialTokenError> {
        let sent = self
            .http
            .request(method, url)
            .bearer_auth(jwt)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await;
        let response = sent.map_err(|error| unreachable_error(credential, &error))?;
        if response.status() == expect {
            return response
                .bytes()
                .await
                .map_err(|error| unreachable_error(credential, &error));
        }
        Err(self.status_error(credential, response).await)
    }

    async fn status_error(
        &self,
        credential: &CredentialRef,
        response: Response,
    ) -> CredentialTokenError {
        let status = response.status();
        let headers = response.headers().clone();
        let secondary = status == StatusCode::FORBIDDEN && body_mentions_rate_limit(response).await;
        let (reason, retry) = classify(
            status,
            &headers,
            secondary,
            installation_id(credential),
            self.clock.now(),
        );
        mint_error(credential, reason, retry)
    }

    async fn slug(
        &self,
        credential: &CredentialRef,
        api_url: &str,
        jwt: &str,
    ) -> Result<String, CredentialTokenError> {
        let body = self
            .send(
                credential,
                Method::GET,
                &format!("{api_url}/app"),
                jwt,
                StatusCode::OK,
            )
            .await?;
        let slug = serde_json::from_slice::<AppInfo>(&body)
            .ok()
            .and_then(|info| info.slug)
            .filter(|slug| {
                !slug.is_empty()
                    && slug
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            });
        slug.ok_or_else(|| mint_error(credential, "unexpected App slug".into(), None))
    }
}

#[async_trait]
impl Mint for GitHubAppMinter {
    async fn mint(&self, credential: &CredentialRef) -> Result<Minted, CredentialTokenError> {
        let CredentialKind::GitHubApp {
            app_id,
            installation_id,
            api_url,
            ..
        } = &credential.kind
        else {
            return Err(CredentialTokenError::Invalid {
                credential: credential.name.clone(),
                reason: "not a GitHub App credential".into(),
            });
        };
        self.check_api_url(credential, api_url)?;
        let api_url = api_url.as_str();
        let key = self.private_key(credential).await?;
        let jwt = jwt::sign(&key, *app_id, self.clock.now()).map_err(|error| {
            CredentialTokenError::Invalid {
                credential: credential.name.clone(),
                reason: error.to_string(),
            }
        })?;
        drop(key);

        let slug = self.slug(credential, api_url, &jwt).await?;
        let url = format!("{api_url}/app/installations/{installation_id}/access_tokens");
        let body = self
            .send(credential, Method::POST, &url, &jwt, StatusCode::CREATED)
            .await?;
        let issued: InstallationToken = serde_json::from_slice(&body).map_err(|_malformed| {
            mint_error(credential, "unexpected answer of GitHub".into(), None)
        })?;
        let expires_at = issued
            .expires_at
            .parse::<Timestamp>()
            .ok()
            .filter(|expires_at| *expires_at > self.clock.now())
            .ok_or_else(|| mint_error(credential, "unexpected token expiry".into(), None))?;
        tracing::debug!(credential = %credential.name, %expires_at, "minted a GitHub App token");
        Ok(Minted {
            token: SecretString::from(issued.token),
            expires_at,
            bot_login: format!("{slug}[bot]"),
        })
    }
}

/// A transport failure: a timeout, a refused connection, a TLS error. The cause goes to the log
/// without the URL; the error carries only a fixed text.
fn unreachable_error(credential: &CredentialRef, error: &reqwest::Error) -> CredentialTokenError {
    tracing::debug!(credential = %credential.name, error = ?error, "GitHub request failed");
    mint_error(
        credential,
        "GitHub is unavailable".into(),
        Some(MintRetry::Unavailable {
            retry_after_seconds: None,
        }),
    )
}

fn installation_id(credential: &CredentialRef) -> u64 {
    match &credential.kind {
        CredentialKind::GitHubApp {
            installation_id, ..
        } => *installation_id,
        CredentialKind::Token { .. } | CredentialKind::OAuth { .. } => 0,
    }
}

fn mint_error(
    credential: &CredentialRef,
    reason: String,
    retry: Option<MintRetry>,
) -> CredentialTokenError {
    CredentialTokenError::Mint {
        credential: credential.name.clone(),
        reason,
        retry,
    }
}

/// Reads at most [`MAX_BODY_BYTES`] and says whether the `message` names a secondary rate limit.
/// The body is forge input: it is only inspected, never copied into an error.
async fn body_mentions_rate_limit(response: Response) -> bool {
    #[derive(Deserialize)]
    struct Message {
        message: Option<String>,
    }
    let Ok(body) = response.bytes().await else {
        return false;
    };
    let body = body
        .get(..MAX_BODY_BYTES.min(body.len()))
        .unwrap_or_default();
    serde_json::from_slice::<Message>(body)
        .ok()
        .and_then(|m| m.message)
        .is_some_and(|message| {
            message
                .to_ascii_lowercase()
                .contains("secondary rate limit")
        })
}

/// The reason and retry hint for an unexpected status (design D5, step 6).
fn classify(
    status: StatusCode,
    headers: &HeaderMap,
    secondary_rate_limit: bool,
    installation_id: u64,
    now: Timestamp,
) -> (String, Option<MintRetry>) {
    let code = status.as_u16();
    let retry_after = header_u32(headers, RETRY_AFTER.as_str());
    let remaining_zero = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        == Some("0");
    let rate_limited = status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN
            && (retry_after.is_some() || remaining_zero || secondary_rate_limit));
    if rate_limited {
        let reset = header_u32(headers, "x-ratelimit-reset").map(|reset| {
            let wait = i64::from(reset) - now.as_second();
            u32::try_from(wait.max(1)).unwrap_or(u32::MAX)
        });
        let wait = retry_after
            .or(reset)
            .unwrap_or(DEFAULT_RATE_LIMIT_WAIT_SECONDS);
        return (
            format!("HTTP {code}: GitHub limits the requests"),
            Some(MintRetry::RateLimited {
                retry_after_seconds: Some(wait),
            }),
        );
    }
    if status.is_server_error() {
        return (
            format!("HTTP {code}: GitHub is unavailable"),
            Some(MintRetry::Unavailable {
                retry_after_seconds: retry_after,
            }),
        );
    }
    let reason = match code {
        401 => "the App ID or the private key was rejected".to_owned(),
        403 => "the App may not create tokens for this installation".to_owned(),
        404 => format!("the App is not installed for installation {installation_id}"),
        422 => "GitHub rejected the request".to_owned(),
        _ => "unexpected HTTP status".to_owned(),
    };
    (format!("HTTP {code}: {reason}"), None)
}

/// A numeric header value; `x-ratelimit-reset` is epoch seconds and fits `u32` until 2106.
fn header_u32(headers: &HeaderMap, name: &str) -> Option<u32> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests;
