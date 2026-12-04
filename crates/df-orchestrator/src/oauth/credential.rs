//! [`CredentialTokens`] for `oauth` credentials (design D6): the access token of the OAuth
//! client's grant for subject `instance`.

use async_trait::async_trait;
use df_core::{CredentialRef, CredentialToken, CredentialTokenError, CredentialTokens};
use secrecy::SecretString;

use super::{OAuthError, OAuthGrants};

/// The `CredentialTokenError` of `error` (design D6, table).
pub(super) fn token_error(credential: &CredentialRef, error: OAuthError) -> CredentialTokenError {
    let name = credential.name.clone();
    match error {
        OAuthError::NotConnected => CredentialTokenError::NotConnected {
            credential: name,
            reason: None,
        },
        OAuthError::AuthorizationNeeded(reason) => CredentialTokenError::NotConnected {
            credential: name,
            reason: Some(reason),
        },
        OAuthError::PlainHttpRefused { .. } => CredentialTokenError::Invalid {
            credential: name,
            reason: error.to_string(),
        },
        OAuthError::ClientSecret(source) => CredentialTokenError::Secret {
            credential: name,
            source,
        },
        OAuthError::Refresh { reason, retry } => CredentialTokenError::Mint {
            credential: name,
            reason,
            retry,
        },
        OAuthError::Expired
        | OAuthError::ReauthorizationNeeded
        | OAuthError::Unreadable(_)
        | OAuthError::Store(_) => CredentialTokenError::Mint {
            credential: name,
            reason: error.to_string(),
            retry: None,
        },
    }
}

#[async_trait]
impl CredentialTokens for OAuthGrants {
    async fn token(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError> {
        let grant = self.grant_of(credential).await?;
        let token = self
            .access_token(grant)
            .await
            .map_err(|error| token_error(credential, error))?;
        Ok(CredentialToken {
            value: token.value,
            // Always `Some`, also without a known expiry: the plugin host reports a rejection
            // only for tokens that have one, and this one must reach `refresh_rejected`.
            expires_at: Some(token.expires_at),
            git_username: None,
            bot_login: None,
        })
    }

    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString) {
        let grant = match self.grant_of(credential).await {
            Ok(grant) => grant,
            Err(error) => {
                tracing::warn!(credential = %credential.name, error = %error, "a rejected access token cannot be refreshed");
                return;
            }
        };
        if let Err(error) = self.refresh_rejected(grant, rejected).await {
            tracing::warn!(credential = %credential.name, error = %error, "refreshing a rejected access token failed");
        }
    }
}
