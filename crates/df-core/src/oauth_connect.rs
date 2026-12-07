//! The start, the state and the outcomes of the connect flow of an `oauth` credential reference
//! (`specs/oauth-connect`). The code exchange and the storage are in `df-orchestrator` and
//! `df-db`, the pages in `df-web`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use url::Url;
use uuid::Uuid;

/// Why a connect could not start, or ended without a grant. The texts never carry a token, the
/// code, the state, the verifier or text from the authorization server.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConnectError {
    /// The authorization endpoint is `http://` and `network.allowPlainHttp` is not set.
    #[error("the authorization endpoint uses plain HTTP; set `network.allowPlainHttp` to allow it")]
    PlainHttpRefused,
    /// The code is longer than 4096 bytes or has characters other than printable ASCII.
    #[error("the authorization server sent no usable code")]
    UnusableCode,
    /// The token endpoint refused the code or did not answer: the HTTP status and the OAuth error
    /// code only.
    #[error("{0}")]
    Exchange(String),
    /// Another failure; a fixed text.
    #[error("{0}")]
    Failed(String),
}

/// What a started connect keeps in the board member's session until the callback. `Debug` hides
/// the state and the verifier.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingConnect {
    pub state: String,
    pub verifier: String,
    pub credential_id: Uuid,
    /// The client ID and the issuer as read at the start.
    pub client_id: String,
    /// As stored, with a trailing slash if the authorization server wrote one: the callback
    /// compares the `iss` parameter exactly.
    pub issuer: String,
    /// `oauth_clients.generation` as read at the start.
    pub generation: i64,
    pub started_at: Timestamp,
    /// The local path of the page the connect started from; the callback returns there after a
    /// stored grant. `None` returns to the credential's page.
    #[serde(default)]
    pub return_to: Option<String>,
}

/// `value` when it is a local path: it starts with `/` and its second character is neither `/`
/// nor `\` (both can make a browser leave the site).
pub fn local_path(value: &str) -> Option<String> {
    let mut chars = value.chars();
    let local = chars.next() == Some('/') && !matches!(chars.next(), Some('/' | '\\'));
    local.then(|| value.to_owned())
}

impl std::fmt::Debug for PendingConnect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingConnect")
            .field("credential_id", &self.credential_id)
            .field("client_id", &self.client_id)
            .field("issuer", &self.issuer)
            .field("generation", &self.generation)
            .field("started_at", &self.started_at)
            .finish_non_exhaustive()
    }
}

/// The form field a discovery or registration failure belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryField {
    /// The MCP server URL.
    Url,
    /// The authorization server URL.
    AuthorizationServer,
    /// The client choice.
    Client,
}

/// Why discovery or registration failed: a fixed text for the person, at `field`. It names the
/// URL that failed, never a response body.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct DiscoveryFailure {
    pub field: DiscoveryField,
    pub message: String,
}

/// How a client with a secret authenticates at the token endpoint (RFC 6749 §2.3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretAuth {
    /// `client_secret_basic`: HTTP Basic.
    Basic,
    /// `client_secret_post`: in the body.
    Post,
}

impl SecretAuth {
    /// The name in the authorization server metadata (`token_endpoint_auth_methods_supported`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Basic => "client_secret_basic",
            Self::Post => "client_secret_post",
        }
    }
}

/// What the credential form enters before discovery (design D4 steps 1 to 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverRequest {
    /// The MCP server URL.
    pub url: Url,
    /// The credential's "Private network" switch.
    pub private_network: bool,
    /// The authorization server the person entered (a registered client with a secret, client
    /// credentials); `None` takes the first one the server names.
    pub authorization_server: Option<String>,
    /// The scopes entered; empty takes the server's.
    pub scopes: Vec<String>,
    /// The authentication of a client credentials client, which needs no sign-in endpoints;
    /// `None` for a sign-in client.
    pub client_credentials_auth: Option<SecretAuth>,
}

/// What discovery found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    /// The protected resource's `resource`, as the server wrote it.
    pub resource: String,
    /// The authorization server's issuer, as written.
    pub issuer: String,
    /// `None` for client credentials.
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    /// The scopes to request.
    pub scopes: Vec<String>,
}

/// A client registration (RFC 7591) to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterRequest {
    pub endpoint: String,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub private_network: bool,
}

/// The client the authorization server registered.
#[derive(Debug, Clone)]
pub struct Registered {
    pub client_id: String,
    /// A secret the server issued and the authentication method that goes with it.
    pub secret: Option<(secrecy::SecretString, SecretAuth)>,
}

/// The first token request of a client credentials save (design D12): the client is not stored
/// yet, so its secret comes from the reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstTokenRequest {
    pub token_endpoint: String,
    pub client_id: String,
    pub auth: SecretAuth,
    pub secret_ref: crate::SecretRef,
    /// The resource, as the server wrote it.
    pub resource: String,
    pub scopes: Vec<String>,
    pub private_network: bool,
}

/// The stored values of an OAuth client that the authorization URL is built from.
pub struct StartRequest<'a> {
    pub credential_id: Uuid,
    pub client_id: &'a str,
    pub issuer: &'a str,
    /// `None` for a client credentials client: there is no browser flow to start.
    pub authorization_endpoint: Option<&'a str>,
    pub scopes: &'a [String],
    /// RFC 8707 resource indicator, when the client has one.
    pub resource: Option<&'a str>,
    pub generation: i64,
}

/// The `S256` code challenge of `verifier` (RFC 7636 §4.2).
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The authorization URL for `client` and the state to keep in the session (design D2). The URL
/// is built from the stored authorization endpoint only; nothing from a request goes into it.
/// `http://` is refused unless `allow_plain_http`.
pub fn start(
    client: &StartRequest<'_>,
    redirect_uri: &str,
    allow_plain_http: bool,
    now: Timestamp,
) -> Result<(Url, PendingConnect), ConnectError> {
    let Some(endpoint) = client.authorization_endpoint else {
        return Err(ConnectError::Failed(
            "this client signs in without a browser and has no authorization endpoint".into(),
        ));
    };
    if endpoint.starts_with("http://") && !allow_plain_http {
        return Err(ConnectError::PlainHttpRefused);
    }
    let mut url = Url::parse(endpoint).map_err(|_invalid| {
        ConnectError::Failed(format!(
            "invalid authorization endpoint of credential `{}`",
            client.credential_id
        ))
    })?;
    let (state, verifier) = (random_token()?, random_token()?);
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", client.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", &client.scopes.join(" "))
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge(&verifier))
            .append_pair("code_challenge_method", "S256");
        if let Some(resource) = client.resource {
            query.append_pair("resource", resource);
        }
    }
    let pending = PendingConnect {
        state,
        verifier,
        credential_id: client.credential_id,
        client_id: client.client_id.to_owned(),
        issuer: client.issuer.to_owned(),
        generation: client.generation,
        started_at: now,
        return_to: None,
    };
    Ok((url, pending))
}

/// 32 random bytes, base64url without padding (43 characters).
fn random_token() -> Result<String, ConnectError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_unspecified| ConnectError::Failed("random generator failed".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(issuer: &'a str, endpoint: &'a str, scopes: &'a [String]) -> StartRequest<'a> {
        StartRequest {
            credential_id: Uuid::now_v7(),
            client_id: "docs-client",
            issuer,
            authorization_endpoint: Some(endpoint),
            scopes,
            resource: Some("https://mcp.example.com/mcp"),
            generation: 3,
        }
    }

    fn query(url: &Url) -> std::collections::HashMap<String, String> {
        url.query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    #[test]
    fn start_sends_the_browser_to_the_stored_endpoint_with_state_and_an_s256_challenge() {
        let issuer = "https://auth.example.com";
        let scopes = vec!["read".to_owned()];

        let (url, pending) = start(
            &request(issuer, "https://auth.example.com/authorize", &scopes),
            "https://df.example.org/oauth/callback",
            false,
            Timestamp::now(),
        )
        .unwrap();

        assert_eq!(url.path(), "/authorize");
        let q = query(&url);
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "docs-client");
        assert_eq!(q["redirect_uri"], "https://df.example.org/oauth/callback");
        assert_eq!(q["scope"], "read");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"].len(), 43);
        assert_eq!(q["code_challenge"], challenge(&pending.verifier));
        assert_eq!(q["state"], pending.state);
        assert_eq!(q["resource"], "https://mcp.example.com/mcp");
        assert_eq!(
            (pending.client_id.as_str(), pending.generation),
            ("docs-client", 3)
        );
    }

    #[test]
    fn the_challenge_is_the_rfc_7636_computation_of_the_verifier() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn two_starts_carry_different_state_and_challenges() {
        let issuer = "https://auth.example.com";
        let req = request(issuer, "https://auth.example.com/authorize", &[]);

        let (first, a) = start(&req, "https://x/cb", false, Timestamp::now()).unwrap();
        let (second, b) = start(&req, "https://x/cb", false, Timestamp::now()).unwrap();

        let (first, second) = (query(&first), query(&second));
        assert_ne!(first["state"], second["state"]);
        assert_ne!(first["code_challenge"], second["code_challenge"]);
        assert_ne!(a.verifier, b.verifier);
    }

    #[test]
    fn a_plain_http_authorization_endpoint_is_refused_without_allow_plain_http() {
        let issuer = "http://auth.example.com";
        let req = request(issuer, "http://auth.example.com/authorize", &[]);

        let refused = start(&req, "https://x/cb", false, Timestamp::now()).unwrap_err();

        assert!(
            refused.to_string().contains("network.allowPlainHttp"),
            "{refused}"
        );
        assert!(start(&req, "https://x/cb", true, Timestamp::now()).is_ok());
    }

    #[test]
    fn a_client_without_authorization_endpoint_cannot_start_a_connect() {
        let mut req = request("https://auth.example.com", "unused", &[]);
        req.authorization_endpoint = None;

        let refused = start(&req, "https://x/cb", true, Timestamp::now()).unwrap_err();

        assert!(
            refused.to_string().contains("without a browser"),
            "{refused}"
        );
    }

    #[test]
    fn the_issuer_is_kept_as_written() {
        let (_url, pending) = start(
            &request(
                "https://tenant.idp.example/",
                "https://tenant.idp.example/authorize",
                &[],
            ),
            "https://x/cb",
            false,
            Timestamp::now(),
        )
        .unwrap();

        assert_eq!(pending.issuer, "https://tenant.idp.example/");
    }

    /// Scenario "Forged return path": only a local path is kept.
    #[test]
    fn only_a_local_path_is_kept_as_the_return_path() {
        for kept in ["/mcp-servers", "/mcp-servers/7?x=1", "/"] {
            assert_eq!(local_path(kept).as_deref(), Some(kept));
        }
        for dropped in [
            "//evil.example/",
            "/\\evil.example",
            "https://evil.example/",
            "mcp-servers",
            "",
        ] {
            assert_eq!(local_path(dropped), None, "{dropped}");
        }
    }

    #[test]
    fn a_pending_connect_debug_hides_state_and_verifier() {
        let issuer = "https://auth.example.com";
        let (_url, pending) = start(
            &request(issuer, "https://auth.example.com/authorize", &[]),
            "https://x/cb",
            false,
            Timestamp::now(),
        )
        .unwrap();

        let debug = format!("{pending:?}");

        assert!(
            !debug.contains(&pending.state) && !debug.contains(&pending.verifier),
            "{debug}"
        );
    }
}
