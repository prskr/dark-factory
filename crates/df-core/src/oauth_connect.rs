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

use crate::seams::ApiUrl;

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
    pub issuer: ApiUrl,
    /// `oauth_clients.generation` as read at the start.
    pub generation: i64,
    pub started_at: Timestamp,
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

/// The stored values of an OAuth client that the authorization URL is built from.
pub struct StartRequest<'a> {
    pub credential_id: Uuid,
    pub client_id: &'a str,
    pub issuer: &'a ApiUrl,
    pub authorization_endpoint: &'a str,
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
    if client.authorization_endpoint.starts_with("http://") && !allow_plain_http {
        return Err(ConnectError::PlainHttpRefused);
    }
    let mut url = Url::parse(client.authorization_endpoint).map_err(|_invalid| {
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
        issuer: client.issuer.clone(),
        generation: client.generation,
        started_at: now,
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

    fn request<'a>(
        issuer: &'a ApiUrl,
        endpoint: &'a str,
        scopes: &'a [String],
    ) -> StartRequest<'a> {
        StartRequest {
            credential_id: Uuid::now_v7(),
            client_id: "docs-client",
            issuer,
            authorization_endpoint: endpoint,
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
        let issuer = ApiUrl::parse("https://auth.example.com").unwrap();
        let scopes = vec!["read".to_owned()];

        let (url, pending) = start(
            &request(&issuer, "https://auth.example.com/authorize", &scopes),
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
        let issuer = ApiUrl::parse("https://auth.example.com").unwrap();
        let req = request(&issuer, "https://auth.example.com/authorize", &[]);

        let (first, a) = start(&req, "https://x/cb", false, Timestamp::now()).unwrap();
        let (second, b) = start(&req, "https://x/cb", false, Timestamp::now()).unwrap();

        let (first, second) = (query(&first), query(&second));
        assert_ne!(first["state"], second["state"]);
        assert_ne!(first["code_challenge"], second["code_challenge"]);
        assert_ne!(a.verifier, b.verifier);
    }

    #[test]
    fn a_plain_http_authorization_endpoint_is_refused_without_allow_plain_http() {
        let issuer = ApiUrl::parse("http://auth.example.com").unwrap();
        let req = request(&issuer, "http://auth.example.com/authorize", &[]);

        let refused = start(&req, "https://x/cb", false, Timestamp::now()).unwrap_err();

        assert!(
            refused.to_string().contains("network.allowPlainHttp"),
            "{refused}"
        );
        assert!(start(&req, "https://x/cb", true, Timestamp::now()).is_ok());
    }

    #[test]
    fn a_pending_connect_debug_hides_state_and_verifier() {
        let issuer = ApiUrl::parse("https://auth.example.com").unwrap();
        let (_url, pending) = start(
            &request(&issuer, "https://auth.example.com/authorize", &[]),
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
