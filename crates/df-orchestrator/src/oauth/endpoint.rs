//! The token endpoint of an authorization server: one refresh request and its checked answer
//! (RFC 6749 §5.1 and §6, RFC 8707; design D8 of `oauth-grant-storage`).
//!
//! Errors carry the HTTP status and, from an error response, the `error` code only when it is
//! `[a-z_]{1,64}`. They never carry a token, a client secret or a response body.

use async_trait::async_trait;
use df_core::MintRetry;
use df_db::oauth_grants::NO_EXPIRY;
use jiff::{SignedDuration, Timestamp};
use reqwest::header::ACCEPT;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use thiserror::Error;

use crate::outbound::{OutboundClients, refused_host};

pub use crate::outbound::REQUEST_TIMEOUT;

/// The largest response body read.
const MAX_BODY_BYTES: usize = 64 * 1024;
/// The longest access token or refresh token accepted.
const MAX_TOKEN_BYTES: usize = 16 * 1024;
/// The longest `expires_in` accepted: 10 years.
const MAX_EXPIRES_IN: u64 = 10 * 365 * 24 * 3600;
/// A shorter `expires_in` counts as this many seconds, so a grant is not due on every use.
const MIN_EXPIRES_IN: u64 = 60;

/// How a client authenticates at the token endpoint.
pub enum ClientAuth<'a> {
    /// A public client: `client_id` in the body.
    None,
    /// HTTP Basic with form-encoded client ID and secret (RFC 6749 §2.3.1).
    Basic(&'a SecretString),
    /// `client_id` and `client_secret` in the body.
    Post(&'a SecretString),
}

/// One `grant_type=refresh_token` request.
pub struct RefreshRequest<'a> {
    pub endpoint: &'a str,
    pub client_id: &'a str,
    pub auth: ClientAuth<'a>,
    pub refresh_token: &'a SecretString,
    /// RFC 8707 resource indicator, sent when the client has one.
    pub resource: Option<&'a str>,
    /// Refuse a token endpoint on a private address (`oauth_clients.block_private_addresses`).
    pub block_private_addresses: bool,
}

/// One `grant_type=client_credentials` request (RFC 6749 §4.4).
pub struct ClientCredentialsRequest<'a> {
    pub endpoint: &'a str,
    pub client_id: &'a str,
    pub auth: ClientAuth<'a>,
    pub resource: Option<&'a str>,
    pub scope: Option<&'a str>,
    pub block_private_addresses: bool,
}

/// One `grant_type=authorization_code` request (RFC 6749 §4.1.3, PKCE RFC 7636).
pub struct ExchangeRequest<'a> {
    pub endpoint: &'a str,
    pub client_id: &'a str,
    pub auth: ClientAuth<'a>,
    pub code: &'a str,
    pub redirect_uri: &'a str,
    pub code_verifier: &'a SecretString,
    /// RFC 8707 resource indicator, sent when the client has one.
    pub resource: Option<&'a str>,
    pub block_private_addresses: bool,
}

/// A checked token response.
#[derive(Debug, Clone)]
pub struct TokenResponse {
    pub access_token: SecretString,
    /// `None`: the server keeps the previous refresh token valid.
    pub refresh_token: Option<SecretString>,
    /// Seconds, at least 60; `None`: the token has no known lifetime.
    pub expires_in: Option<u64>,
    /// The granted scopes; `None`: unchanged.
    pub scopes: Option<Vec<String>>,
}

impl TokenResponse {
    /// When the token stops working, counted from `now`; [`NO_EXPIRY`] without a known lifetime.
    pub fn expires_at(&self, now: Timestamp) -> Timestamp {
        self.expires_in
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(|seconds| now.checked_add(SignedDuration::from_secs(seconds)).ok())
            .unwrap_or(NO_EXPIRY)
    }
}

/// Why a refresh request failed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TokenEndpointError {
    /// A status other than 2xx. `error` is the OAuth error code, when it is a plain code.
    #[error("the token endpoint answered HTTP {status}{}", error_suffix(.error.as_deref()))]
    Status { status: u16, error: Option<String> },
    #[error("the token endpoint did not answer in time")]
    Timeout,
    #[error("the token endpoint could not be reached")]
    Connect,
    /// The token endpoint is on a private address and the credential does not allow those.
    #[error("the token endpoint is on a private address, which this credential does not allow")]
    Blocked,
    /// The answer is not a usable token response; the text is fixed.
    #[error("the token endpoint answer is not usable: {0}")]
    Response(&'static str),
}

fn error_suffix(error: Option<&str>) -> String {
    error.map_or_else(String::new, |code| format!(" ({code})"))
}

impl TokenEndpointError {
    /// `400` with `error=invalid_grant` (revoked) or `unauthorized_client` (Forgejo's answer to a
    /// refresh token it already rotated): the refresh token is dead.
    pub fn is_invalid_grant(&self) -> bool {
        matches!(self, Self::Status { status: 400, error: Some(code) }
            if code == "invalid_grant" || code == "unauthorized_client")
    }

    /// Whether and how a later attempt may succeed: a timeout, a connection error, `5xx` or `429`.
    pub fn retry(&self) -> Option<MintRetry> {
        match self {
            Self::Timeout | Self::Connect => Some(MintRetry::Unavailable {
                retry_after_seconds: None,
            }),
            Self::Status { status: 429, .. } => Some(MintRetry::RateLimited {
                retry_after_seconds: None,
            }),
            Self::Status { status, .. } if *status >= 500 => Some(MintRetry::Unavailable {
                retry_after_seconds: None,
            }),
            Self::Status { .. } | Self::Response(_) | Self::Blocked => None,
        }
    }

    /// The authorization server refused the client itself: its credentials, scope, resource or
    /// grant type (`client_credentials`), so a retry with the same values cannot succeed.
    pub fn is_client_rejected(&self) -> bool {
        matches!(self, Self::Status { error: Some(code), .. }
            if matches!(code.as_str(), "invalid_client" | "unauthorized_client"
                | "invalid_scope" | "invalid_target" | "unsupported_grant_type"))
    }
}

/// Sends refresh requests to a token endpoint.
#[async_trait]
pub trait TokenEndpoint: Send + Sync {
    async fn refresh(
        &self,
        request: &RefreshRequest<'_>,
    ) -> Result<TokenResponse, TokenEndpointError>;

    /// Exchanges the code of an authorization response for tokens.
    async fn exchange(
        &self,
        request: &ExchangeRequest<'_>,
    ) -> Result<TokenResponse, TokenEndpointError>;

    /// Requests a token for the client itself (RFC 6749 §4.4).
    async fn client_credentials(
        &self,
        request: &ClientCredentialsRequest<'_>,
    ) -> Result<TokenResponse, TokenEndpointError>;
}

/// The `reqwest` implementation over the clients of [`OutboundClients`]: no proxy, no redirects,
/// 10 second timeout, and for a client that blocks private addresses a resolver that refuses them.
pub struct HttpTokenEndpoint {
    clients: OutboundClients,
}

impl HttpTokenEndpoint {
    pub fn new(clients: OutboundClients) -> Self {
        Self { clients }
    }
}

/// Adds the fields every token request carries after its grant: the resource and the client
/// authentication.
fn client_fields(
    fields: &mut Vec<(&'static str, String)>,
    resource: Option<&str>,
    client_id: &str,
    auth: &ClientAuth<'_>,
) {
    if let Some(resource) = resource {
        fields.push(("resource", resource.to_owned()));
    }
    match auth {
        ClientAuth::None => fields.push(("client_id", client_id.to_owned())),
        ClientAuth::Post(secret) => {
            fields.push(("client_id", client_id.to_owned()));
            fields.push(("client_secret", secret.expose_secret().to_owned()));
        }
        ClientAuth::Basic(_) => {}
    }
}

/// `application/x-www-form-urlencoded` encoding of one value, as RFC 6749 §2.3.1 asks for the
/// Basic credentials.
fn form_encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

impl HttpTokenEndpoint {
    /// Posts `fields` to `endpoint` and checks the answer.
    async fn post(
        &self,
        endpoint: &str,
        client_id: &str,
        auth: &ClientAuth<'_>,
        block_private_addresses: bool,
        fields: &[(&'static str, String)],
    ) -> Result<TokenResponse, TokenEndpointError> {
        if block_private_addresses {
            // `reqwest` calls no resolver for an IP literal.
            let url =
                reqwest::Url::parse(endpoint).map_err(|_invalid| TokenEndpointError::Connect)?;
            self.clients
                .check_literal(&url)
                .map_err(|_refused| TokenEndpointError::Blocked)?;
        }
        let mut http = self
            .clients
            .client(block_private_addresses)
            .post(endpoint)
            .header(ACCEPT, "application/json")
            .form(fields);
        if let ClientAuth::Basic(secret) = auth {
            http = http.basic_auth(
                form_encode(client_id),
                Some(form_encode(secret.expose_secret())),
            );
        }
        let response = http.send().await.map_err(transport_error)?;
        let status = response.status();
        // A redirect is never followed: `Location` could name an internal address.
        let body = read_body(response).await?;
        if !status.is_success() {
            return Err(TokenEndpointError::Status {
                status: status.as_u16(),
                error: error_code(&body),
            });
        }
        parse_response(&body)
    }
}

#[async_trait]
impl TokenEndpoint for HttpTokenEndpoint {
    async fn refresh(
        &self,
        request: &RefreshRequest<'_>,
    ) -> Result<TokenResponse, TokenEndpointError> {
        let mut fields = vec![
            ("grant_type", "refresh_token".to_owned()),
            (
                "refresh_token",
                request.refresh_token.expose_secret().to_owned(),
            ),
        ];
        client_fields(
            &mut fields,
            request.resource,
            request.client_id,
            &request.auth,
        );
        self.post(
            request.endpoint,
            request.client_id,
            &request.auth,
            request.block_private_addresses,
            &fields,
        )
        .await
    }

    async fn client_credentials(
        &self,
        request: &ClientCredentialsRequest<'_>,
    ) -> Result<TokenResponse, TokenEndpointError> {
        let mut fields = vec![("grant_type", "client_credentials".to_owned())];
        if let Some(scope) = request.scope {
            fields.push(("scope", scope.to_owned()));
        }
        client_fields(
            &mut fields,
            request.resource,
            request.client_id,
            &request.auth,
        );
        self.post(
            request.endpoint,
            request.client_id,
            &request.auth,
            request.block_private_addresses,
            &fields,
        )
        .await
    }

    async fn exchange(
        &self,
        request: &ExchangeRequest<'_>,
    ) -> Result<TokenResponse, TokenEndpointError> {
        let mut fields = vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", request.code.to_owned()),
            ("redirect_uri", request.redirect_uri.to_owned()),
            (
                "code_verifier",
                request.code_verifier.expose_secret().to_owned(),
            ),
        ];
        client_fields(
            &mut fields,
            request.resource,
            request.client_id,
            &request.auth,
        );
        self.post(
            request.endpoint,
            request.client_id,
            &request.auth,
            request.block_private_addresses,
            &fields,
        )
        .await
    }
}

fn transport_error(error: reqwest::Error) -> TokenEndpointError {
    if refused_host(&error).is_some() {
        TokenEndpointError::Blocked
    } else if error.is_timeout() {
        TokenEndpointError::Timeout
    } else {
        TokenEndpointError::Connect
    }
}

/// The body, at most [`MAX_BODY_BYTES`].
async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, TokenEndpointError> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_BODY_BYTES as u64)
    {
        return Err(TokenEndpointError::Response("the body is too large"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BODY_BYTES {
            return Err(TokenEndpointError::Response("the body is too large"));
        }
    }
    Ok(body)
}

#[derive(Deserialize)]
struct ErrorBody {
    error: Option<String>,
}

/// The `error` code of an error response, only when it is `[a-z_]{1,64}`.
fn error_code(body: &[u8]) -> Option<String> {
    let code = serde_json::from_slice::<ErrorBody>(body).ok()?.error?;
    let plain =
        (1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    plain.then_some(code)
}

#[derive(Deserialize)]
struct TokenResponseBody {
    access_token: Option<String>,
    token_type: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
}

/// Checks a 2xx body (RFC 6749 §5.1).
fn parse_response(body: &[u8]) -> Result<TokenResponse, TokenEndpointError> {
    let wire: TokenResponseBody = serde_json::from_slice(body)
        .map_err(|_error| TokenEndpointError::Response("not a JSON token response"))?;
    let access_token = wire
        .access_token
        .filter(|token| (1..=MAX_TOKEN_BYTES).contains(&token.len()))
        .ok_or(TokenEndpointError::Response("no usable access_token"))?;
    if !wire
        .token_type
        .is_some_and(|kind| kind.eq_ignore_ascii_case("bearer"))
    {
        return Err(TokenEndpointError::Response("token_type is not bearer"));
    }
    if wire
        .refresh_token
        .as_ref()
        .is_some_and(|token| token.len() > MAX_TOKEN_BYTES)
    {
        return Err(TokenEndpointError::Response("refresh_token is too long"));
    }
    if wire
        .expires_in
        .is_some_and(|seconds| seconds > MAX_EXPIRES_IN)
    {
        return Err(TokenEndpointError::Response("expires_in is too large"));
    }
    Ok(TokenResponse {
        access_token: SecretString::from(access_token),
        refresh_token: wire.refresh_token.map(SecretString::from),
        expires_in: wire.expires_in.map(|seconds| seconds.max(MIN_EXPIRES_IN)),
        scopes: wire.scope.map(|scope| {
            scope
                .split(' ')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        }),
    })
}

#[cfg(test)]
mod tests;
