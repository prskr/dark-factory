//! The code exchange and the storage of the grant of a connect (`specs/oauth-connect`, design D2
//! and D3). The authorization URL and the state are `df_core::oauth_connect`.
//!
//! Nothing here is specific to Forgejo.

use df_core::oauth_connect::{ConnectError, FirstTokenRequest, SecretAuth};
use df_db::oauth_clients::{Client, TokenEndpointAuth};
use df_db::oauth_grants::TokenSet;
use jiff::Timestamp;
use secrecy::SecretString;

use super::{
    ClientAuth, ClientCredentialsRequest, ExchangeRequest, OAuthError, OAuthGrants,
    TokenEndpointError, TokenResponse,
};

/// The longest authorization code accepted, in bytes.
const MAX_CODE_BYTES: usize = 4096;

/// A failure of the store or of the client secret: the text of the error, which never carries a
/// token or a secret value.
fn failed(error: impl std::fmt::Display) -> ConnectError {
    ConnectError::Failed(error.to_string())
}

/// The tokens of a code exchange; a response without lifetime gives [`NO_EXPIRY`].
fn token_set(client: &Client, response: TokenResponse, now: Timestamp) -> TokenSet {
    let expires_at = response.expires_at(now);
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
            block_private_addresses: client.block_private_addresses,
        };
        let response = self
            .endpoint
            .exchange(&request)
            .await
            .map_err(|error| ConnectError::Exchange(error.to_string()))?;
        Ok(token_set(client, response, Timestamp::now()))
    }

    /// Requests the first token of a client credentials client that is not stored yet (design
    /// D12). Stores nothing; a refresh token in the answer is ignored.
    pub async fn request_client_credentials(
        &self,
        request: &FirstTokenRequest,
    ) -> Result<TokenSet, ConnectError> {
        if request.token_endpoint.starts_with("http://") && !self.allow_plain_http {
            return Err(failed(OAuthError::PlainHttpRefused {
                client_id: request.client_id.clone(),
            }));
        }
        let secret = self
            .secrets
            .get(&request.secret_ref)
            .await
            .map_err(|_error| ConnectError::Failed("the client secret could not be read".into()))?;
        let auth = match request.auth {
            SecretAuth::Post => ClientAuth::Post(&secret),
            SecretAuth::Basic => ClientAuth::Basic(&secret),
        };
        let scope = request.scopes.join(" ");
        let response = self
            .endpoint
            .client_credentials(&ClientCredentialsRequest {
                endpoint: &request.token_endpoint,
                client_id: &request.client_id,
                auth,
                resource: Some(&request.resource),
                scope: (!scope.is_empty()).then_some(scope.as_str()),
                block_private_addresses: !request.private_network,
            })
            .await
            .map_err(|error| match &error {
                TokenEndpointError::Status {
                    error: Some(code), ..
                } if error.is_client_rejected() => ConnectError::Exchange(format!(
                    "The authorization server refused the client credentials ({code})."
                )),
                _ => ConnectError::Exchange(format!("The token request failed: {error}.")),
            })?;
        let now = Timestamp::now();
        let expires_at = response.expires_at(now);
        Ok(TokenSet {
            access_token: response.access_token,
            refresh_token: None,
            obtained_at: now,
            expires_at,
            scopes: response.scopes.unwrap_or_else(|| request.scopes.clone()),
        })
    }
}

#[cfg(test)]
mod tests;
