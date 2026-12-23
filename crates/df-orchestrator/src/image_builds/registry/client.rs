//! The OCI delete client (design D5): `DELETE https://<host>/v2/<repository>/manifests/<digest>`,
//! answering the registry's Basic or Bearer challenge with the push credential, and the mapping
//! of the answer to a [`DeleteOutcome`](super::DeleteOutcome).

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header;
use reqwest::{StatusCode, Url};
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;

use super::{DeleteOutcome, PushCredential, RegistryClient};

/// Timeout of one request to the registry or its token endpoint (design D5).
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// `Accept` of the delete: OCI and Docker manifests.
const ACCEPT: &str = "application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// Longest refusal text recorded on a build (design D5).
const REFUSAL_MAX_CHARS: usize = 200;

/// Deletes image manifests with the OCI distribution API (design D5). Registries served only
/// over plain `http` are not supported: their deletes end as `Unavailable` on the TLS error.
pub struct OciRegistryClient {
    http: reqwest::Client,
    /// The scheme of the registry URL; `https` in production.
    scheme: &'static str,
    /// The scheme a token realm must use; `https` in production, so the credential never leaves
    /// TLS.
    realm_scheme: &'static str,
}

impl OciRegistryClient {
    /// The client production uses: `https` registries and token realms, redirects not followed,
    /// 30 s per request.
    pub fn new() -> Result<Self, reqwest::Error> {
        Self::with_schemes("https", "https", REQUEST_TIMEOUT)
    }

    fn with_schemes(
        scheme: &'static str,
        realm_scheme: &'static str,
        timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        // Exempt from `OutboundClients`/`BlockedRanges` (docs/architecture.md, `outbound`, which
        // holds the clients for what users or remote metadata name): the registry (the host of a
        // build's recorded image name, under the operator's registry prefix) and its token realm
        // (named in the registry's challenge) are operator-configured and may be in-cluster;
        // only `https` realms are used and redirects are not followed.
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()?;
        Ok(Self {
            http,
            scheme,
            realm_scheme,
        })
    }

    /// One DELETE of the manifest URL; a transport error (timeout, TLS error, connection
    /// refused) is `Unavailable`.
    async fn delete(&self, url: &str, auth: Auth<'_>) -> Result<reqwest::Response, DeleteOutcome> {
        let request = self.http.delete(url).header(header::ACCEPT, ACCEPT);
        let request = match auth {
            Auth::None => request,
            Auth::Basic(credential) => request.basic_auth(
                credential.username().expose_secret(),
                Some(credential.password().expose_secret()),
            ),
            Auth::Bearer(token) => request.bearer_auth(token.expose_secret()),
        };
        request
            .send()
            .await
            .map_err(|error| DeleteOutcome::Unavailable(format!("DELETE {url} failed: {error}")))
    }

    /// The token of the Bearer handshake (design D5): `GET <realm>?service=…&scope=
    /// repository:<repository>:delete` with the Basic credential. The realm must use
    /// [`Self::realm_scheme`], so the credential never leaves TLS.
    async fn fetch_token(
        &self,
        realm: &str,
        service: Option<&str>,
        repository: &str,
        credential: &PushCredential,
    ) -> Result<SecretString, DeleteOutcome> {
        let url = Url::parse(realm).map_err(|_error| {
            DeleteOutcome::ConfigFault(format!("the token realm is not a URL: {realm}"))
        })?;
        if url.scheme() != self.realm_scheme {
            return Err(DeleteOutcome::ConfigFault(format!(
                "the token realm does not use {}: {realm}",
                self.realm_scheme
            )));
        }
        let mut url = url;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(service) = service {
                pairs.append_pair("service", service);
            }
            pairs.append_pair("scope", &format!("repository:{repository}:delete"));
        }
        let response = self
            .http
            .get(url.clone())
            .basic_auth(
                credential.username().expose_secret(),
                Some(credential.password().expose_secret()),
            )
            .send()
            .await
            .map_err(|error| DeleteOutcome::Unavailable(format!("GET {url} failed: {error}")))?;
        let status = response.status();
        match status {
            StatusCode::OK => {
                // A body that fails to read is a transport problem, like a send error.
                let body = response.bytes().await.map_err(|error| {
                    DeleteOutcome::Unavailable(format!("reading the token answer failed: {error}"))
                })?;
                let answer: TokenAnswer = serde_json::from_slice(&body).map_err(|_error| {
                    DeleteOutcome::ConfigFault(
                        "the token endpoint answered 200 without a token".to_owned(),
                    )
                })?;
                answer
                    .token
                    .or(answer.access_token)
                    .map(SecretString::from)
                    .ok_or_else(|| {
                        DeleteOutcome::ConfigFault(
                            "the token endpoint answered 200 without a token".to_owned(),
                        )
                    })
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                Err(DeleteOutcome::ConfigFault(format!(
                    "the token endpoint answered {} to the push credential",
                    status_line(status)
                )))
            }
            s if s.is_redirection() => Err(DeleteOutcome::ConfigFault(format!(
                "the token endpoint answered {}; redirects are not followed",
                status_line(s)
            ))),
            s if s.is_client_error() => Err(DeleteOutcome::ConfigFault(format!(
                "the token endpoint answered {}",
                status_line(s)
            ))),
            s => Err(DeleteOutcome::Unavailable(format!(
                "the token endpoint answered {}",
                status_line(s)
            ))),
        }
    }
}

/// The authentication of one delete request.
enum Auth<'a> {
    None,
    Basic(&'a PushCredential),
    Bearer(SecretString),
}

/// The authentication a 401 challenge asks for.
enum Challenge {
    Basic,
    Bearer {
        realm: String,
        service: Option<String>,
    },
    Unsupported,
}

/// The challenge of a 401 answer: `Basic` or `Bearer realm=…,service=…`.
fn challenge(response: &reqwest::Response) -> Challenge {
    let Some(header) = response.headers().get(header::WWW_AUTHENTICATE) else {
        return Challenge::Unsupported;
    };
    let Ok(header) = header.to_str() else {
        return Challenge::Unsupported;
    };
    let (scheme, rest) = header.split_once(' ').unwrap_or((header, ""));
    if scheme.eq_ignore_ascii_case("basic") {
        return Challenge::Basic;
    }
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Challenge::Unsupported;
    }
    let params = auth_params(rest);
    let Some(realm) = params.get("realm") else {
        return Challenge::Unsupported;
    };
    Challenge::Bearer {
        realm: realm.clone(),
        service: params.get("service").cloned(),
    }
}

/// The `key="value"` pairs of a challenge, with lower-case keys and quotes stripped.
fn auth_params(rest: &str) -> BTreeMap<String, String> {
    rest.split(',')
        .filter_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            Some((
                key.trim().to_ascii_lowercase(),
                value.trim().trim_matches('"').to_owned(),
            ))
        })
        .collect()
}

/// The answer of a token endpoint: `token` or `access_token`.
#[derive(Debug, Deserialize)]
struct TokenAnswer {
    token: Option<String>,
    access_token: Option<String>,
}

/// The first error of a registry error answer (`{"errors":[{"code":…,"message":…}]}`).
#[derive(Debug, Default, Deserialize)]
struct RegistryError {
    code: Option<String>,
    message: Option<String>,
}

/// The first error of the body, if the body is a registry error answer.
fn registry_error(body: &[u8]) -> RegistryError {
    #[derive(Deserialize)]
    struct ErrorAnswer {
        errors: Option<Vec<RegistryError>>,
    }
    serde_json::from_slice::<ErrorAnswer>(body)
        .ok()
        .and_then(|answer| answer.errors)
        .and_then(|mut errors| {
            if errors.is_empty() {
                None
            } else {
                Some(errors.remove(0))
            }
        })
        .unwrap_or_default()
}

/// The status line of an answer, e.g. `405 Method Not Allowed`.
fn status_line(status: StatusCode) -> String {
    match status.canonical_reason() {
        Some(reason) => format!("{} {reason}", status.as_u16()),
        None => status.as_u16().to_string(),
    }
}

/// The recorded refusal (design D5): the status line and the registry's first error message,
/// truncated to 200 characters.
fn refusal_text(status: StatusCode, error: &RegistryError) -> String {
    let mut text = status_line(status);
    if let Some(message) = &error.message {
        text.push_str(": ");
        text.push_str(message);
    }
    text.chars().take(REFUSAL_MAX_CHARS).collect()
}

/// Maps the answer of a delete to its outcome (design D5).
async fn classify(response: reqwest::Response) -> DeleteOutcome {
    let status = response.status();
    // A body that cannot be read carries no error code or message; the status alone classifies.
    let body = response.bytes().await.unwrap_or_default();
    let error = registry_error(&body);
    match status {
        StatusCode::OK | StatusCode::ACCEPTED | StatusCode::NOT_FOUND => DeleteOutcome::Deleted,
        s if s.is_server_error() => {
            DeleteOutcome::Unavailable(format!("the registry answered {}", status_line(s)))
        }
        StatusCode::METHOD_NOT_ALLOWED => DeleteOutcome::Refused(refusal_text(status, &error)),
        s if s.is_client_error() && error.code.as_deref() == Some("UNSUPPORTED") => {
            DeleteOutcome::Refused(refusal_text(status, &error))
        }
        s if s.is_redirection() => DeleteOutcome::ConfigFault(format!(
            "the registry answered {}; redirects are not followed",
            status_line(s)
        )),
        s if s.is_client_error() => {
            DeleteOutcome::ConfigFault(format!("the registry answered {}", status_line(s)))
        }
        s => DeleteOutcome::Unavailable(format!("the registry answered {}", status_line(s))),
    }
}

#[async_trait]
impl RegistryClient for OciRegistryClient {
    async fn delete_manifest(
        &self,
        host: &str,
        repository: &str,
        digest: &str,
        credential: &PushCredential,
    ) -> DeleteOutcome {
        let url = format!(
            "{}://{host}/v2/{repository}/manifests/{digest}",
            self.scheme
        );
        // 1. Without credentials; the challenge says which authentication the registry wants.
        let response = match self.delete(&url, Auth::None).await {
            Ok(response) => response,
            Err(outcome) => return outcome,
        };
        if response.status() != StatusCode::UNAUTHORIZED {
            return classify(response).await;
        }
        // 2./3. Answer the challenge.
        match challenge(&response) {
            Challenge::Basic => {
                let response = match self.delete(&url, Auth::Basic(credential)).await {
                    Ok(response) => response,
                    Err(outcome) => return outcome,
                };
                if response.status() == StatusCode::UNAUTHORIZED {
                    return DeleteOutcome::ConfigFault(
                        "the registry answered 401 after the push credential was sent".to_owned(),
                    );
                }
                classify(response).await
            }
            Challenge::Bearer { realm, service } => {
                let token = match self
                    .fetch_token(&realm, service.as_deref(), repository, credential)
                    .await
                {
                    Ok(token) => token,
                    Err(outcome) => return outcome,
                };
                let response = match self.delete(&url, Auth::Bearer(token)).await {
                    Ok(response) => response,
                    Err(outcome) => return outcome,
                };
                if response.status() == StatusCode::UNAUTHORIZED {
                    return DeleteOutcome::ConfigFault(
                        "the registry answered 401 after the bearer token was sent".to_owned(),
                    );
                }
                classify(response).await
            }
            Challenge::Unsupported => DeleteOutcome::ConfigFault(
                "the registry answered 401 without a Basic or Bearer challenge".to_owned(),
            ),
        }
    }
}

#[cfg(test)]
mod tests;
