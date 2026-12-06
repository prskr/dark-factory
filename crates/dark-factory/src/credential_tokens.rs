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
/// tells which API URLs a GitHub App may use; `oauth` serves the credentials of kind `oauth`.
pub(crate) fn build(
    secrets: Arc<dyn SecretStore>,
    routes: &RoutingTable,
    oauth: &Arc<impl CredentialTokens + 'static>,
) -> anyhow::Result<Arc<dyn CredentialTokens>> {
    let host = HostCredentialTokens::new(secrets, routes.clone())
        .context("cannot build the HTTP client of the GitHub App token mint")?;
    Ok(Arc::new(CredentialTokensByKind::new(
        Arc::new(host),
        oauth.clone(),
    )))
}

/// Hands a credential to the implementation of its kind. `host` serves `token` and `github-app`,
/// `oauth` serves `oauth`; a kind added later gets its own arm.
pub(crate) struct CredentialTokensByKind {
    host: Arc<dyn CredentialTokens>,
    oauth: Arc<dyn CredentialTokens>,
}

impl CredentialTokensByKind {
    pub(crate) fn new(host: Arc<dyn CredentialTokens>, oauth: Arc<dyn CredentialTokens>) -> Self {
        Self { host, oauth }
    }

    fn of(&self, credential: &CredentialRef) -> &dyn CredentialTokens {
        match &credential.kind {
            CredentialKind::Token { .. } | CredentialKind::GitHubApp { .. } => &*self.host,
            CredentialKind::OAuth { .. } => &*self.oauth,
        }
    }
}

#[async_trait]
impl CredentialTokens for CredentialTokensByKind {
    async fn token(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError> {
        self.of(credential).token(credential).await
    }

    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString) {
        self.of(credential).reject(credential, rejected).await;
    }
}

#[cfg(test)]
mod tests {
    use df_core::testing::FakeCredentialTokens;
    use df_core::{CredentialRefId, SecretRef};
    use secrecy::ExposeSecret;

    use super::*;

    fn credential(kind: CredentialKind) -> CredentialRef {
        CredentialRef {
            id: CredentialRefId::new(),
            name: "c".into(),
            kind,
        }
    }

    #[tokio::test]
    async fn an_oauth_credential_goes_to_oauth_grants_and_a_token_credential_to_the_host() {
        let (host, oauth) = (FakeCredentialTokens::new(), FakeCredentialTokens::new());
        let by_kind = CredentialTokensByKind::new(Arc::new(host.clone()), Arc::new(oauth.clone()));
        let token = credential(CredentialKind::Token {
            secret_ref: SecretRef::parse("k8s://t/token").unwrap(),
        });
        let connected = credential(CredentialKind::OAuth {
            issuer: None,
            resource: None,
        });
        host.push_fixed(token.id, "from-host");
        oauth.push_fixed(connected.id, "from-oauth");

        let from_host = by_kind.token(&token).await.unwrap();
        let from_oauth = by_kind.token(&connected).await.unwrap();

        assert_eq!(from_host.value.expose_secret(), "from-host");
        assert_eq!(from_oauth.value.expose_secret(), "from-oauth");
        assert_eq!(host.token_calls(token.id), 1);
        assert_eq!(oauth.token_calls(connected.id), 1);
        assert_eq!(
            host.token_calls(connected.id),
            0,
            "the host never sees an oauth credential"
        );
    }
}
