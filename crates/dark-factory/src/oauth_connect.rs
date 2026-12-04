//! The connect protocol of `df-web` over `df-orchestrator` (exchange, storage) and the forge
//! router (the account step), `specs/oauth-connect`.

use std::sync::Arc;

use async_trait::async_trait;
use df_core::oauth_connect::{ConnectError, PendingConnect};
use df_core::{CredentialRef, IntegrationError};
use df_db::catalog::Actor;
use df_db::data_keys::DataKeys;
use df_db::oauth_clients::Client;
use df_db::oauth_grants::TokenSet;
use df_db::{DbError, PgPool};
use df_orchestrator::oauth::OAuthGrants;
use df_plugins::ForgeRouter;
use df_web::oauth_connect::{AccountError, OAuthConnector};
use secrecy::SecretString;

/// The connector of the control plane.
pub(crate) struct Connector {
    grants: Arc<OAuthGrants>,
    pool: PgPool,
    keys: Arc<DataKeys>,
    forge: Arc<ForgeRouter>,
}

impl Connector {
    /// The connector over `grants` (the exchange), `pool` and `keys` (the storage) and `forge`,
    /// as `df-web` takes it.
    pub(crate) fn shared(
        grants: Arc<OAuthGrants>,
        pool: PgPool,
        keys: Arc<DataKeys>,
        forge: &Arc<ForgeRouter>,
    ) -> Arc<dyn OAuthConnector> {
        Arc::new(Self {
            grants,
            pool,
            keys,
            forge: forge.clone(),
        })
    }
}

/// A login of 1 to 255 letters, digits, `.`, `_` or `-`.
fn valid_login(login: &str) -> bool {
    (1..=255).contains(&login.len())
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// What the account step reports of a failed lookup: the status or that there was no answer.
fn account_error(error: &IntegrationError) -> AccountError {
    match error {
        IntegrationError::Upstream(upstream) => AccountError::Status(upstream.status),
        _ => AccountError::NoAnswer,
    }
}

#[async_trait]
impl OAuthConnector for Connector {
    async fn exchange(
        &self,
        client: &Client,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenSet, ConnectError> {
        self.grants
            .exchange(client, code, verifier, redirect_uri)
            .await
    }

    async fn account(
        &self,
        client: &Client,
        credential: &CredentialRef,
        access_token: SecretString,
    ) -> Result<String, AccountError> {
        let login = self
            .forge
            .whoami_with(&client.issuer, credential, access_token)
            .await
            .map_err(|error| {
                tracing::warn!(%error, credential = %credential.name, "the account lookup failed");
                account_error(&error)
            })?;
        if valid_login(&login) {
            Ok(login)
        } else {
            Err(AccountError::InvalidLogin)
        }
    }

    async fn store(
        &self,
        actor: Actor<'_>,
        pending: &PendingConnect,
        tokens: &TokenSet,
        account: &str,
    ) -> Result<(), DbError> {
        df_db::catalog::store_connected(&self.pool, &self.keys, actor, pending, tokens, account)
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use df_core::UpstreamError;

    use super::*;

    #[test]
    fn a_login_has_one_to_255_letters_digits_dots_underscores_or_dashes() {
        for valid in ["df-bot", "a", "bot.1_x", &"a".repeat(255)] {
            assert!(valid_login(valid), "{valid}");
        }
        for invalid in ["", "bad login", "bot@x", "bot/../x", &"a".repeat(256)] {
            assert!(!valid_login(invalid), "{invalid}");
        }
    }

    #[test]
    fn a_failed_lookup_reports_only_the_http_status() {
        let refused = IntegrationError::Upstream(UpstreamError {
            status: 403,
            message: "forge text".into(),
        });
        assert_eq!(account_error(&refused), AccountError::Status(403));
        assert_eq!(
            account_error(&IntegrationError::Transport("down".into())),
            AccountError::NoAnswer
        );
    }
}
