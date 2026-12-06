//! The MCP part of the policy snapshot: the servers enabled for the projects of active runs, and
//! the credentials they refer to (iter4-mcp-gateway design D7).

use std::collections::{HashMap, HashSet};

use df_core::mcp::{McpCredentialScheme, canonical_of, url_without_query};
use df_core::{CredentialKind, CredentialRef, CredentialTokenError, CredentialTokens, SecretStore};
use df_db::mcp_servers::{McpServerRecord, enabled_servers_of_projects};
use df_db::{ActiveRun, DbError, PgPool};
use df_proto::gateway::v1 as pb;
use secrecy::ExposeSecret;
use uuid::Uuid;

/// The servers enabled for each project that has an active run.
#[derive(Debug, Default)]
pub(super) struct McpData {
    by_project: HashMap<Uuid, Vec<McpServerRecord>>,
}

impl McpData {
    pub(super) async fn load(pool: &PgPool, runs: &[ActiveRun]) -> Result<Self, DbError> {
        let projects: Vec<Uuid> = runs.iter().map(|run| run.project_id).collect();
        Ok(Self {
            by_project: enabled_servers_of_projects(pool, &projects).await?,
        })
    }

    /// The ids of the servers enabled for the project of `run`, by name.
    pub(super) fn server_ids(&self, run: &ActiveRun) -> Vec<String> {
        self.by_project
            .get(&run.project_id)
            .into_iter()
            .flatten()
            .map(|server| server.id.to_string())
            .collect()
    }

    /// Every server enabled for at least one active run, once, by id.
    pub(super) fn servers(&self) -> HashMap<String, pb::McpServer> {
        self.by_project
            .values()
            .flatten()
            .map(|server| (server.id.to_string(), server_message(server)))
            .collect()
    }
}

fn server_message(server: &McpServerRecord) -> pb::McpServer {
    let input = &server.input;
    let scheme = match &input.scheme {
        McpCredentialScheme::Bearer => {
            pb::mcp_server::CredentialScheme::Bearer(pb::McpBearerScheme {})
        }
        McpCredentialScheme::Header { name, prefix } => {
            pb::mcp_server::CredentialScheme::Header(pb::McpHeaderScheme {
                name: name.clone(),
                prefix: prefix.clone(),
            })
        }
        McpCredentialScheme::Query { parameter } => {
            pb::mcp_server::CredentialScheme::Query(pb::McpQueryScheme {
                parameter: parameter.clone(),
            })
        }
    };
    pb::McpServer {
        id: server.id.to_string(),
        name: input.name.clone(),
        url: input.url.clone(),
        credential_ref: input.credential_ref_id.to_string(),
        credential_scheme: Some(scheme),
        private_network: input.private_network,
        config_version: u64::try_from(server.config_version).unwrap_or_default(),
        oauth: false,
        needs_authorization: false,
    }
}

/// The credentials of `servers`, read once per credential reference. A credential that cannot be
/// read is left out with a warning (never its value); its servers stay, so the gateway answers
/// their calls with its own error.
///
/// A server with an `oauth` credential (design D8) is marked `oauth`, gets the access token from
/// `tokens` and is marked `needs_authorization` when the credential has no usable grant
/// (`NotConnected`, or a failure that needs a person). A passing failure (the authorization server
/// is down, a secret is unavailable) leaves the credential out without the mark. A credential
/// whose resource is not the server's canonical URL stays out, unmarked.
pub(super) async fn read_credentials_and_mark_oauth_servers(
    secrets: &dyn SecretStore,
    tokens: &dyn CredentialTokens,
    servers: &mut HashMap<String, pb::McpServer>,
    references: &[CredentialRef],
) -> HashMap<String, pb::ProviderCredential> {
    let by_id: HashMap<String, &CredentialRef> = references
        .iter()
        .map(|reference| (reference.id.to_string(), reference))
        .collect();
    let mut oauth_tokens: HashMap<String, Option<pb::ProviderCredential>> = HashMap::new();
    for server in servers.values_mut() {
        let Some(reference) = by_id.get(&server.credential_ref) else {
            continue;
        };
        let CredentialKind::OAuth { resource, .. } = &reference.kind else {
            continue;
        };
        server.oauth = true;
        if !resource_matches(resource.as_deref(), &server.url) {
            tracing::warn!(
                server = %server.name,
                credential = %reference.name,
                server_url = %url_without_query(&server.url),
                resource = resource.as_deref().map(url_without_query),
                "the credential's resource is not the MCP server's URL; the server stays without credential"
            );
            // The gateway finds a credential by this key, which another server with the same
            // reference and the right URL shares: this server must not get that token.
            server.credential_ref.clear();
            continue;
        }
        server.needs_authorization =
            fetch_token_and_needs_authorization(tokens, reference, &mut oauth_tokens).await;
    }
    let wanted: HashSet<&str> = servers
        .values()
        .filter(|server| !server.oauth)
        .map(|server| server.credential_ref.as_str())
        .collect();
    let mut found = super::inference_routes::credentials_for(secrets, &wanted, references).await;
    for (key, credential) in oauth_tokens {
        if let Some(credential) = credential {
            found.insert(key, credential);
        }
    }
    found
}

/// Fetches the access token of `reference` once per snapshot and stores it in `cache` by
/// reference id (`None` for a credential without usable grant); says whether the credential needs
/// a board member to connect it.
async fn fetch_token_and_needs_authorization(
    tokens: &dyn CredentialTokens,
    reference: &CredentialRef,
    cache: &mut HashMap<String, Option<pb::ProviderCredential>>,
) -> bool {
    let key = reference.id.to_string();
    if let Some(cached) = cache.get(&key) {
        return cached.is_none();
    }
    match tokens.token(reference).await {
        Ok(token) => {
            let value = token.value.expose_secret().to_owned();
            cache.insert(key, Some(pb::ProviderCredential { value }));
            false
        }
        Err(
            CredentialTokenError::NotConnected { .. }
            | CredentialTokenError::Mint { retry: None, .. },
        ) => {
            cache.insert(key, None);
            true
        }
        Err(error) => {
            // A passing failure: not cached, so the next server asks again.
            tracing::warn!(%error, credential = %reference.name, "an MCP server's OAuth token is unavailable; the server stays without credential");
            false
        }
    }
}

/// Whether the credential's resource is the server's canonical URL.
fn resource_matches(resource: Option<&str>, server_url: &str) -> bool {
    match (resource.and_then(canonical_of), canonical_of(server_url)) {
        (Some(resource), Some(server)) => resource == server,
        _ => false,
    }
}
