//! Builds the policy snapshot from the database: active sandboxes, their effective
//! `http-host` allowlists, their Git routes, the forge credentials of those routes, the push
//! policies of their projects, the push check exceptions of their tasks, their inference routes
//! and the model provider credentials of those routes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use df_core::TaskKey;
use df_core::config::{AgentConfig, NetworkConfig};
use df_core::routing::RoutingTable;
use df_core::{CredentialKind, CredentialRef, CredentialTokens, RewritePolicy, SecretStore};
use df_db::model_providers::{self, RunModelProvider};
use df_db::push_checks::{self, CheckMode, PushPolicy};
use df_db::{ActiveRun, DbError, HostEntry, PgPool};
use df_proto::gateway::v1 as pb;
use df_proto::gateway::v1::{
    ForgeCredential, GitRoute, HostRule, PolicyUpdate, SandboxEntry, Snapshot,
};
use secrecy::ExposeSecret;
use uuid::Uuid;

use super::inference_routes;
use super::mcp_servers::{self, McpData};

/// Instance settings of the Git routes: the same values the run's `Assign` carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSettings {
    /// User name sent with the forge token (`agent.gitUsername`).
    pub username: String,
    /// Routes for `http://` repositories too (`network.allowPlainHttp`).
    pub allow_plain_http: bool,
}

impl GitSettings {
    pub fn from_config(agent: &AgentConfig, network: &NetworkConfig) -> Self {
        Self {
            username: agent.git_username.clone(),
            allow_plain_http: network.allow_plain_http,
        }
    }
}

/// What a policy snapshot reads besides the database: the secret store for the model provider
/// and MCP server credentials, the forge tokens and the forge routes.
#[derive(Clone)]
pub struct PolicySources {
    pub secrets: Arc<dyn SecretStore>,
    pub tokens: Arc<dyn CredentialTokens>,
    pub routes: RoutingTable,
}

impl PolicySources {
    pub fn new(
        secrets: Arc<dyn SecretStore>,
        tokens: Arc<dyn CredentialTokens>,
        routes: RoutingTable,
    ) -> Self {
        Self {
            secrets,
            tokens,
            routes,
        }
    }
}

/// The next policy version and the snapshot of the database and the forge secrets as of now.
///
/// The version comes first, so an update never has a higher version than data newer than it.
///
/// `sources` yield the forge tokens, the model provider and MCP server credentials, and which
/// forge serves each repository (a GitHub App credential only goes to its own forge).
pub async fn build(
    pool: &PgPool,
    sources: &PolicySources,
    git: &GitSettings,
) -> Result<PolicyUpdate, DbError> {
    let PolicySources {
        secrets,
        tokens,
        routes,
    } = sources;
    let version = df_db::next_policy_version(pool).await?;
    let runs = df_db::active_runs(pool).await?;
    let entries = df_db::http_host_entries(pool).await?;
    let refusals = Refusals::load(pool, &runs).await?;
    let push = PushData::load(pool, &runs).await?;
    let run_ids: Vec<Uuid> = runs.iter().map(|run| run.run_id).collect();
    let providers = model_providers::run_model_providers(pool, &run_ids).await?;
    let mcp = McpData::load(pool, &runs).await?;
    let routing = Routing { git, routes };
    let egress = Egress {
        entries: &entries,
        refusals: &refusals,
    };
    let mut update = assemble(version, &runs, &egress, &routing, &push, &providers, &mcp);
    if let Some(snapshot) = update.snapshot.as_mut() {
        snapshot.forge_credentials =
            forge_credentials(tokens.as_ref(), &runs, &snapshot.sandboxes, &git.username).await;
        let references = df_db::catalog::list_credential_refs(pool).await?;
        snapshot.provider_credentials =
            inference_routes::credentials(secrets.as_ref(), &snapshot.sandboxes, &references).await;
        let mcp_credentials = mcp_servers::read_credentials_and_mark_oauth_servers(
            secrets.as_ref(),
            tokens.as_ref(),
            &mut snapshot.mcp_servers,
            &references,
        )
        .await;
        snapshot.provider_credentials.extend(mcp_credentials);
        if let Some((route, credentials)) =
            inference_routes::minion_route(pool, secrets.as_ref(), &references).await?
        {
            snapshot.minion = Some(route);
            snapshot.provider_credentials.extend(credentials);
        }
    }
    Ok(update)
}

/// What the Git routes of a snapshot are built from besides the runs.
struct Routing<'a> {
    git: &'a GitSettings,
    routes: &'a RoutingTable,
}

/// The allowlist entries and the refusals of a snapshot.
struct Egress<'a> {
    entries: &'a [HostEntry],
    refusals: &'a Refusals,
}

/// What stops the gateway from holding a request (egress-held-connections design D2): the
/// instance deny rules and the host and port pairs of the denied `network-access` requests of the
/// tasks of the active runs (by task id).
#[derive(Debug, Default)]
struct Refusals {
    deny_rules: Vec<String>,
    refused: HashMap<Uuid, Vec<(String, u16)>>,
}

impl Refusals {
    async fn load(pool: &PgPool, runs: &[ActiveRun]) -> Result<Self, DbError> {
        let tasks: Vec<Uuid> = runs.iter().map(|run| run.task_id).collect();
        Ok(Self {
            deny_rules: df_db::egress::deny_patterns(pool).await?,
            refused: df_db::network_access::refused_targets(pool, &tasks).await?,
        })
    }
}

/// The stored push policies (by project id) and exceptions (by task id) of the active runs.
#[derive(Debug, Default)]
struct PushData {
    policies: HashMap<Uuid, PushPolicy>,
    exceptions: HashMap<Uuid, Vec<String>>,
}

impl PushData {
    async fn load(pool: &PgPool, runs: &[ActiveRun]) -> Result<Self, DbError> {
        let projects: Vec<Uuid> = runs.iter().map(|run| run.project_id).collect();
        let tasks: Vec<Uuid> = runs.iter().map(|run| run.task_id).collect();
        Ok(Self {
            policies: push_checks::push_policies(pool, &projects).await?,
            exceptions: push_checks::push_check_exceptions(pool, &tasks).await?,
        })
    }
}

/// A run's effective allowlist is the union of the instance entries, the entries of its project
/// and the entries of its task. Every project of a run gets a push policy, the defaults without a
/// stored one. The forge and provider credentials are left empty.
fn assemble(
    version: u64,
    runs: &[ActiveRun],
    egress: &Egress<'_>,
    routing: &Routing<'_>,
    push: &PushData,
    providers: &HashMap<Uuid, RunModelProvider>,
    mcp: &McpData,
) -> PolicyUpdate {
    let sandboxes = runs
        .iter()
        .map(|run| SandboxEntry {
            pod_ip: run.pod_ip.clone(),
            run_id: run.run_id.to_string(),
            task_key: run.task_key.clone(),
            // Never negative (CHECK number >= 1); 0 means unknown.
            run_number: u32::try_from(run.run_number).unwrap_or(0),
            project_key: run.project_key.clone(),
            persona_id: run.persona_id.to_string(),
            hosts: egress
                .entries
                .iter()
                .filter(|entry| entry.scope.applies_to(run.task_id, run.project_id))
                .map(|entry| HostRule {
                    pattern: entry.host.clone(),
                    port: u32::from(entry.port),
                    scope: entry.scope.as_str().into(),
                    entry_id: entry.id.to_string(),
                })
                .collect(),
            git: git_route(run, routing),
            exceptions: push
                .exceptions
                .get(&run.task_id)
                .cloned()
                .unwrap_or_default(),
            inference: providers
                .get(&run.run_id)
                .and_then(|found| inference_routes::route(run, found)),
            mcp_server_ids: mcp.server_ids(run),
            refused: egress
                .refusals
                .refused
                .get(&run.task_id)
                .into_iter()
                .flatten()
                .map(|(host, port)| pb::HostPort {
                    host: host.clone(),
                    port: u32::from(*port),
                })
                .collect(),
        })
        .collect();
    let push_policies = runs
        .iter()
        .map(|run| {
            let policy = push.policies.get(&run.project_id).cloned();
            (
                run.project_key.clone(),
                push_policy(policy.unwrap_or_default()),
            )
        })
        .collect();
    PolicyUpdate {
        version,
        snapshot: Some(Snapshot {
            sandboxes,
            forge_credentials: HashMap::new(),
            push_policies,
            provider_credentials: HashMap::new(),
            mcp_servers: mcp.servers(),
            minion: None,
            deny_rules: egress.refusals.deny_rules.clone(),
        }),
    }
}

fn push_policy(policy: PushPolicy) -> pb::PushPolicy {
    let mode = |mode: CheckMode| -> i32 {
        match mode {
            CheckMode::Reject => pb::CheckMode::Reject,
            CheckMode::Approval => pb::CheckMode::Approval,
        }
        .into()
    };
    pb::PushPolicy {
        protected_globs: policy.protected_globs,
        protected_mode: mode(policy.protected_mode),
        hidden_globs: policy.hidden_globs,
        secret_mode: mode(policy.secret_mode),
        size_mode: mode(policy.size_mode),
        max_blob_bytes: policy.max_blob_bytes,
        linear_history: policy.linear_history,
    }
}

/// The Git route of `run`: its project's repository, the base branch and the branches the run may
/// push, as full ref names. `None` (with a warning) unless the URL is `https://`, or `http://`
/// with `network.allowPlainHttp`.
/// `credential_ref` is the id of the project's forge credential reference, empty without one and
/// when a GitHub App credential does not fit the route of the repository (design D4).
fn git_route(run: &ActiveRun, routing: &Routing<'_>) -> Option<GitRoute> {
    let git = routing.git;
    let plain_http_allowed = git.allow_plain_http && has_scheme(&run.repo_url, "http://");
    if !has_scheme(&run.repo_url, "https://") && !plain_http_allowed {
        tracing::warn!(run = %run.run_id, project = %run.project_key, "no Git route: the repository URL is not https");
        return None;
    }
    let key = match run.task_key.parse::<TaskKey>() {
        Ok(key) => key,
        Err(error) => {
            tracing::warn!(run = %run.run_id, %error, "no Git route: invalid task key");
            return None;
        }
    };
    Some(GitRoute {
        upstream_url: run.repo_url.clone(),
        base_branch: format!("refs/heads/{}", run.base_branch),
        // A read-only workspace (a chat) has no task and no WIP branch and may not push.
        task_branch: Some(run.task_branch.as_str())
            .filter(|branch| !run.read_only && !branch.is_empty())
            .map_or_default(|branch| format!("refs/heads/{branch}")),
        wip_branch: key
            .wip_branch()
            .filter(|_| !run.read_only)
            .map_or_default(|branch| format!("refs/heads/{branch}")),
        read_only: run.read_only,
        credential_ref: fitting_credential(run, routing.routes)
            .map_or_default(|reference| reference.id.to_string()),
        commit_name: run.commit_identity.name.clone(),
        commit_email: run.commit_identity.email.clone(),
        signing_public_key: run.signing_public_key.clone().unwrap_or_default(),
        rewrite_policy: match run.rewrite_policy {
            RewritePolicy::Never => pb::RewritePolicy::Never,
            RewritePolicy::WithLease => pb::RewritePolicy::WithLease,
        }
        .into(),
    })
}

/// The project's forge credential, unless the route of the repository does not accept its kind
/// (`credential_fits`): a GitHub App or OAuth credential never reaches another forge. A warning
/// names the credential, the project and both URLs, because the Git client gets no `config`
/// error.
fn fitting_credential<'a>(run: &'a ActiveRun, routes: &RoutingTable) -> Option<&'a CredentialRef> {
    let reference = run.forge_credential.as_ref()?;
    if reference.kind.is_token() {
        return Some(reference);
    }
    let resolved = routes.resolve(&run.repo_url);
    if resolved
        .as_ref()
        .is_ok_and(|resolved| resolved.fits(&reference.kind))
    {
        return Some(reference);
    }
    let credential_url = match &reference.kind {
        CredentialKind::GitHubApp { api_url, .. } => Some(api_url.to_string()),
        CredentialKind::OAuth { issuer, .. } => issuer.clone(),
        CredentialKind::Token { .. } => None,
    };
    tracing::warn!(
        credential = %reference.name,
        kind = reference.kind.kind_name().as_str(),
        project = %run.project_key,
        credential_url = credential_url.as_deref().unwrap_or("none"),
        route_url = resolved.as_ref().map_or("none", |resolved| resolved.base_url.as_str()),
        "credential does not fit the forge route of the project; Git route without credential"
    );
    None
}

fn has_scheme(url: &str, scheme: &str) -> bool {
    url.get(..scheme.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
}

/// The forge credentials referenced by the built Git routes, asked once per credential reference
/// and keyed by its id, with the Git user name of its token (`x-access-token` for a GitHub App,
/// else `username`). A credential without a token is left out with a warning (never its
/// value); its routes stay, so the Git proxy answers their requests with its own error.
async fn forge_credentials(
    tokens: &dyn CredentialTokens,
    runs: &[ActiveRun],
    sandboxes: &[SandboxEntry],
    username: &str,
) -> HashMap<String, ForgeCredential> {
    let wanted: HashSet<&str> = sandboxes
        .iter()
        .filter_map(|sandbox| sandbox.git.as_ref())
        .map(|route| route.credential_ref.as_str())
        .filter(|reference| !reference.is_empty())
        .collect();
    let mut credentials = HashMap::new();
    let mut seen = HashSet::new();
    let references = runs.iter().filter_map(|run| run.forge_credential.as_ref());
    for reference in references {
        let key = reference.id.to_string();
        if !wanted.contains(key.as_str()) || !seen.insert(key.clone()) {
            continue;
        }
        match tokens.token(reference).await {
            Ok(token) => {
                credentials.insert(
                    key,
                    ForgeCredential {
                        username: token.git_username.unwrap_or(username).to_string(),
                        password: token.value.expose_secret().to_string(),
                    },
                );
            }
            Err(error) => {
                tracing::warn!(%error, credential = %reference.name, "forge credential unavailable; Git route without credential");
            }
        }
    }
    credentials
}

#[cfg(test)]
mod tests;
