//! The code exchange and the storage of the grant of a connect (`specs/oauth-connect`, design D2
//! and D3). The authorization URL and the state are `df_core::oauth_connect`.
//!
//! Nothing here is specific to Forgejo.

use df_core::oauth_connect::ConnectError;
use df_db::oauth_clients::{Client, TokenEndpointAuth};
use df_db::oauth_grants::{NO_EXPIRY, TokenSet};
use jiff::{SignedDuration, Timestamp};
use secrecy::SecretString;

use super::{ClientAuth, ExchangeRequest, OAuthError, OAuthGrants, TokenResponse};

/// The longest authorization code accepted, in bytes.
const MAX_CODE_BYTES: usize = 4096;

/// A failure of the store or of the client secret: the text of the error, which never carries a
/// token or a secret value.
fn failed(error: impl std::fmt::Display) -> ConnectError {
    ConnectError::Failed(error.to_string())
}

/// The tokens of a code exchange; a response without lifetime gives [`NO_EXPIRY`].
fn token_set(client: &Client, response: TokenResponse, now: Timestamp) -> TokenSet {
    let expires_at = response
        .expires_in
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| now.checked_add(SignedDuration::from_secs(seconds)).ok())
        .unwrap_or(NO_EXPIRY);
    TokenSet {
        access_token: response.access_token,
        refresh_token: response.refresh_token,
        obtained_at: now,
        expires_at,
        scopes: response.scopes.unwrap_or_else(|| client.scopes.clone()),
    }
}

fn usable_code(code: &str) -> bool {
    code.len() <= MAX_CODE_BYTES
        && !code.is_empty()
        && code.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

impl OAuthGrants {
    /// Exchanges `code` at the client's token endpoint. Stores nothing.
    pub async fn exchange(
        &self,
        client: &Client,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenSet, ConnectError> {
        if !usable_code(code) {
            return Err(ConnectError::UnusableCode);
        }
        if client.token_endpoint.starts_with("http://") && !self.allow_plain_http {
            return Err(failed(OAuthError::PlainHttpRefused {
                client_id: client.client_id.clone(),
            }));
        }
        let secret = self.client_secret(client).await.map_err(failed)?;
        let auth = match (client.auth, &secret) {
            (TokenEndpointAuth::Basic, Some(secret)) => ClientAuth::Basic(secret),
            (TokenEndpointAuth::Post, Some(secret)) => ClientAuth::Post(secret),
            (TokenEndpointAuth::None, _) => ClientAuth::None,
            (_, None) => {
                return Err(ConnectError::Failed(
                    "the client authenticates with a secret and has none".into(),
                ));
            }
        };
        let verifier = SecretString::from(verifier);
        let request = ExchangeRequest {
            endpoint: &client.token_endpoint,
            client_id: &client.client_id,
            auth,
            code,
            redirect_uri,
            code_verifier: &verifier,
            resource: client.resource.as_deref(),
        };
        let response = self
            .endpoint
            .exchange(&request)
            .await
            .map_err(|error| ConnectError::Exchange(error.to_string()))?;
        Ok(token_set(client, response, Timestamp::now()))
    }
}

#[cfg(test)]
mod tests;
