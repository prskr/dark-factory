//! The connect protocol of `df-web` over `df-orchestrator` (exchange, storage) and the forge
//! router (the account step), `specs/oauth-connect`.

use std::sync::Arc;

use async_trait::async_trait;
use df_core::config::InstanceConfig;
use df_core::oauth_connect::{
    ConnectError, DiscoverRequest, Discovered, DiscoveryFailure, FirstTokenRequest,
    RegisterRequest, Registered,
};
use df_core::{CredentialRef, IntegrationError};
use df_db::oauth_clients::Client;
use df_db::oauth_grants::TokenSet;
use df_orchestrator::oauth::OAuthGrants;
use df_orchestrator::oauth::discovery::Discovery;
use df_orchestrator::outbound::OutboundClients;
use df_plugins::ForgeRouter;
use df_web::oauth_connect::{AccountError, OAuthConnector};
use secrecy::SecretString;

/// The connector of the control plane.
pub(crate) struct Connector {
    grants: Arc<OAuthGrants>,
    forge: Arc<ForgeRouter>,
    discovery: Discovery,
}

impl Connector {
    /// The connector over `grants` (the exchange), `forge` (the account step) and the discovery of
    /// the credential form of an MCP server (the instance's outbound clients), as `df-web` takes
    /// it.
    pub(crate) fn shared(
        grants: Arc<OAuthGrants>,
        forge: &Arc<ForgeRouter>,
        cfg: &InstanceConfig,
        outbound: &OutboundClients,
    ) -> Arc<dyn OAuthConnector> {
        Arc::new(Self {
            grants,
            forge: forge.clone(),
            discovery: Discovery::new(outbound.clone(), cfg.network.allow_plain_http),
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
        // Only Forgejo clients have an account step; their issuer is a route's API URL.
        let issuer =
            df_core::ApiUrl::parse(&client.issuer).map_err(|_invalid| AccountError::NoAnswer)?;
        let login = self
            .forge
            .whoami_with(&issuer, credential, access_token)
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

    async fn discover(&self, request: &DiscoverRequest) -> Result<Discovered, DiscoveryFailure> {
        self.discovery.discover(request).await
    }

    async fn register(&self, request: &RegisterRequest) -> Result<Registered, DiscoveryFailure> {
        self.discovery.register(request).await
    }

    async fn client_credentials_token(
        &self,
        request: &FirstTokenRequest,
    ) -> Result<TokenSet, ConnectError> {
        self.grants.request_client_credentials(request).await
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
