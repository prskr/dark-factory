//! The one [`CredentialTokens`] of the control plane: the implementation of each credential kind
//! behind a `match` on the kind (design D3). The plugin host and the policy snapshot share it.

use std::sync::Arc;

use anyhow::Context as _;
use async_trait::async_trait;
use df_core::routing::RoutingTable;
use df_core::{
    CredentialKind, CredentialRef, CredentialToken, CredentialTokenError, CredentialTokens,
    SecretStore,
};
use df_plugins::HostCredentialTokens;
use secrecy::SecretString;

/// The token source of the instance, over the `credentials` view of the secret stores. `routes`
/// tells which API URLs a GitHub App may use.
pub(crate) fn build(
    secrets: Arc<dyn SecretStore>,
    routes: RoutingTable,
) -> anyhow::Result<Arc<dyn CredentialTokens>> {
    let host = HostCredentialTokens::new(secrets, routes)
        .context("cannot build the HTTP client of the GitHub App token mint")?;
    Ok(Arc::new(CredentialTokensByKind { host }))
}

/// Hands a credential to the implementation of its kind. `HostCredentialTokens` serves `token`
/// and `github-app`; a kind added later gets its own arm.
pub(crate) struct CredentialTokensByKind {
    host: HostCredentialTokens,
}

#[async_trait]
impl CredentialTokens for CredentialTokensByKind {
    async fn token(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError> {
        match &credential.kind {
            CredentialKind::Token { .. } | CredentialKind::GitHubApp { .. } => {
                self.host.token(credential).await
            }
        }
    }

    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString) {
        match &credential.kind {
            CredentialKind::Token { .. } | CredentialKind::GitHubApp { .. } => {
                self.host.reject(credential, rejected).await;
            }
        }
    }
}
