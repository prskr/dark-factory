//! The sources of a policy snapshot for the tests: the real token implementation over a secret
//! store, no forge routes.

use std::sync::Arc;

use df_core::SecretStore;
use df_core::routing::RoutingTable;
use df_db::PgPool;
use df_plugins::HostCredentialTokens;
use df_proto::gateway::v1::PolicyUpdate;

use crate::snapshot::{self, GitSettings, PolicySources};

/// `secrets` for the credentials of providers and MCP servers and for fixed forge tokens.
pub(crate) fn policy_sources(secrets: Arc<dyn SecretStore>) -> PolicySources {
    let tokens = HostCredentialTokens::new(secrets.clone(), RoutingTable::default())
        .expect("an HTTP client");
    PolicySources::new(secrets, Arc::new(tokens), RoutingTable::default())
}

/// [`snapshot::build`] over [`policy_sources`].
pub(crate) async fn build_snapshot(
    pool: &PgPool,
    secrets: Arc<dyn SecretStore>,
    git: &GitSettings,
) -> Result<PolicyUpdate, df_db::DbError> {
    snapshot::build(pool, &policy_sources(secrets), git).await
}
