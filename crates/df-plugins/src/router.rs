//! [`ForgeClient`] over the loaded forge plugins: resolves the project once per call and routes it
//! by the host of its repository URL (design D4).

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use df_core::routing::RoutingTable;
use df_core::webhooks::ParsedEvent;
use secrecy::SecretString;

use df_core::{
    ApiUrl, AuthorRole, CiJobLog, CiStatus, Comment, CredentialRef, Feedback, ForgeClient,
    ForgeKind, IntegrationError, Issue, IssueFilter, IssuePage, ListedPullRequest, NewIssue,
    NewPullRequest, ProjectId, PullRequest, PullRequestFilter, PullRequestUpdate, RepoFile,
    RepoListing, RepoRef, Revision,
};

use crate::forge::{PluginForgeClient, RepoTarget, WebhookError};

/// Where a project's repository lives and who acts on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeTarget {
    pub repo_url: String,
    pub credential: Option<CredentialRef>,
}

/// Looks up the forge details of a project.
#[async_trait]
pub trait ProjectDirectory: Send + Sync {
    async fn forge_target(&self, project: &ProjectId) -> Result<ForgeTarget, IntegrationError>;
}

/// Picks the plugin client for a project by the host of its repository URL.
pub struct ForgeRouter {
    projects: Arc<dyn ProjectDirectory>,
    routes: RoutingTable,
    clients: BTreeMap<String, PluginForgeClient>,
}

impl ForgeRouter {
    /// `clients` are the loaded plugins by their name under `plugins`. They may reach `http://`
    /// base URLs only if `routes` allows plain HTTP.
    pub fn new(
        projects: Arc<dyn ProjectDirectory>,
        routes: RoutingTable,
        clients: BTreeMap<String, PluginForgeClient>,
    ) -> Self {
        let clients = if routes.allows_plain_http() {
            clients
                .into_iter()
                .map(|(name, client)| (name, client.allow_plain_http()))
                .collect()
        } else {
            clients
        };
        Self {
            projects,
            routes,
            clients,
        }
    }

    /// Whether `plugin` (the name under `plugins`) loaded.
    pub fn has_plugin(&self, plugin: &str) -> bool {
        self.clients.contains_key(plugin)
    }

    /// The loaded plugin `plugin`, the name under `plugins`.
    pub fn client(&self, plugin: &str) -> Option<&PluginForgeClient> {
        self.clients.get(plugin)
    }

    /// Parses a webhook delivery with the plugin `plugin`, the name under `plugins`.
    pub async fn handle_webhook(
        &self,
        plugin: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Vec<ParsedEvent>, WebhookError> {
        let client = self.clients.get(plugin).ok_or(WebhookError::NotFound)?;
        client.handle_webhook(headers, body).await
    }

    /// [`PluginForgeClient::handle_preverified_webhook`] of the plugin `plugin`.
    pub async fn handle_preverified_webhook(
        &self,
        plugin: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Vec<ParsedEvent>, WebhookError> {
        let client = self.clients.get(plugin).ok_or(WebhookError::NotFound)?;
        client.handle_preverified_webhook(headers, body).await
    }

    /// Login of the account `token` acts as on the Forgejo route whose API URL is `issuer`, for a
    /// token that is not stored yet (the account step of a connect, design D5). The credential
    /// must fit the route (`credential_fits`), else a `config` error and no request. The token is
    /// sent as `Bearer`; the repository is none.
    pub async fn whoami_with(
        &self,
        issuer: &ApiUrl,
        credential: &CredentialRef,
        token: SecretString,
    ) -> Result<String, IntegrationError> {
        let (host, route) = self
            .routes
            .hosts()
            .find(|(_, route)| route.api_url.as_deref() == Some(issuer.as_str()))
            .ok_or_else(|| {
                IntegrationError::Config(format!("no forge route has the API URL `{issuer}`"))
            })?;
        let client = self.clients.get(&route.plugin).ok_or_else(|| {
            IntegrationError::Config(format!(
                "forge plugin `{}` serving host `{host}` did not load",
                route.plugin
            ))
        })?;
        let target = RepoTarget {
            forge: ForgeKind::from_plugin(&route.plugin),
            base_url: issuer.to_string(),
            auth_scheme: route.auth_scheme,
            repo: RepoRef {
                owner: String::new(),
                name: String::new(),
            },
            credential: credential.clone(),
        };
        client.whoami_with(&target, token).await
    }

    async fn resolve(
        &self,
        project: &ProjectId,
    ) -> Result<(&PluginForgeClient, RepoTarget), IntegrationError> {
        let target = self.projects.forge_target(project).await?;
        let resolved = self
            .routes
            .resolve(&target.repo_url)
            .map_err(|e| IntegrationError::Config(e.to_string()))?;
        // An unloaded claimer never falls through to the default: the credential is for its forge.
        let client = self.clients.get(&resolved.plugin).ok_or_else(|| {
            IntegrationError::Config(format!(
                "forge plugin `{}` serving host `{}` did not load",
                resolved.plugin, resolved.host
            ))
        })?;
        let credential = target.credential.ok_or_else(|| {
            IntegrationError::Config("the project has no forge credential".to_string())
        })?;
        Ok((
            client,
            RepoTarget {
                forge: ForgeKind::from_plugin(&resolved.plugin),
                base_url: resolved.base_url,
                auth_scheme: resolved.auth_scheme,
                repo: resolved.repo,
                credential,
            },
        ))
    }
}

#[async_trait]
impl ForgeClient for ForgeRouter {
    async fn create_pull_request(
        &self,
        p: &ProjectId,
        req: NewPullRequest,
    ) -> Result<PullRequest, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.create_pull_request(&target, req).await
    }

    async fn find_open_pull_request(
        &self,
        p: &ProjectId,
        head: &str,
        base: &str,
    ) -> Result<Option<PullRequest>, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.find_open_pull_request(&target, head, base).await
    }

    async fn list_open_pull_requests(
        &self,
        p: &ProjectId,
        head: &str,
    ) -> Result<Vec<PullRequest>, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.list_open_pull_requests(&target, head).await
    }

    async fn list_pull_requests(
        &self,
        p: &ProjectId,
        filter: &PullRequestFilter,
    ) -> Result<Vec<ListedPullRequest>, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.list_pull_requests(&target, None, filter).await
    }

    async fn get_pull_request(
        &self,
        p: &ProjectId,
        number: u64,
    ) -> Result<PullRequest, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.get_pull_request(&target, number).await
    }

    async fn read_ci_status(
        &self,
        p: &ProjectId,
        git_ref: &str,
    ) -> Result<CiStatus, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.ci_status(&target, git_ref).await
    }

    async fn read_ci_job_log(
        &self,
        p: &ProjectId,
        job_id: u64,
    ) -> Result<CiJobLog, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.ci_job_log(&target, job_id).await
    }

    async fn list_repo_dir(
        &self,
        p: &ProjectId,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoListing, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.list_repo_dir(&target, rev, path).await
    }

    async fn read_repo_file(
        &self,
        p: &ProjectId,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoFile, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.read_repo_file(&target, rev, path).await
    }

    async fn update_pull_request(
        &self,
        p: &ProjectId,
        number: u64,
        ch: PullRequestUpdate,
    ) -> Result<PullRequest, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.update_pull_request(&target, number, ch).await
    }

    async fn merge_pull_request(
        &self,
        p: &ProjectId,
        number: u64,
        head_sha: &str,
    ) -> Result<(), IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.merge_pull_request(&target, number, head_sha).await
    }

    async fn create_branch(
        &self,
        p: &ProjectId,
        name: &str,
        from: &str,
    ) -> Result<(), IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.create_branch(&target, name, from).await
    }

    async fn list_pull_request_feedback(
        &self,
        p: &ProjectId,
        number: u64,
        since: Option<&str>,
    ) -> Result<Feedback, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client
            .list_pull_request_feedback(&target, number, since)
            .await
    }

    async fn reply_to_review_thread(
        &self,
        p: &ProjectId,
        number: u64,
        thread: &str,
        body: &str,
    ) -> Result<Comment, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client
            .reply_to_review_thread(&target, number, thread, body)
            .await
    }

    async fn get_issue(&self, p: &ProjectId, number: u64) -> Result<Issue, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.get_issue(&target, number).await
    }

    async fn list_issues(
        &self,
        p: &ProjectId,
        filter: &IssueFilter,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<IssuePage, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.list_issues(&target, filter, limit, cursor).await
    }

    async fn create_issue(
        &self,
        p: &ProjectId,
        issue: &NewIssue,
    ) -> Result<Issue, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.create_issue(&target, issue).await
    }

    async fn add_issue_comment(
        &self,
        p: &ProjectId,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.add_issue_comment(&target, number, body).await
    }

    async fn whoami(&self, p: &ProjectId) -> Result<String, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.whoami(&target).await
    }

    async fn author_role(
        &self,
        p: &ProjectId,
        login: &str,
    ) -> Result<AuthorRole, IntegrationError> {
        let (client, target) = self.resolve(p).await?;
        client.author_role(&target, login).await
    }
}
