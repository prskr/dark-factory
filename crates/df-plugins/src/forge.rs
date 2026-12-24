//! The forge operations of one plugin: one fresh plugin instance per call, configured from a
//! resolved repository target and its forge credential.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};

use df_core::routing::credential_fits;
use df_core::webhooks::{ParsedEvent, SignatureScheme};
use df_core::{
    AuthScheme, AuthorRole, CiJobLog, CiStatus, Comment, CredentialKind, CredentialRef,
    CredentialToken, CredentialTokenError, CredentialTokens, Feedback, ForgeKind, IntegrationError,
    Issue, IssueFilter, IssuePage, ListedPullRequest, MAX_REPO_FILE_BYTES, MintRetry, NewIssue,
    NewPullRequest, PullRequest, PullRequestFilter, PullRequestUpdate, RateLimit, RepoContent,
    RepoFile, RepoListing, RepoRef, Revision,
};
use futures::future::BoxFuture;
use secrecy::{ExposeSecret as _, SecretString};
use wasmtime::Store;

use crate::convert;
use crate::credential;
use crate::host::{CiProvider, ContentsProvider, Export, Forge, InstanceSpec, PluginHost, wit};
use crate::policy::HttpPolicy;
use crate::retry::{Sleeper, TokioSleeper, with_retries};
use crate::state::{State, WebhookCall};

/// A forge call's resolved target: API base URL, how the credential is sent, repository and the
/// credential acting on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepoTarget {
    /// The kind of the plugin the route serves, for the check of a GitHub App credential.
    pub(crate) forge: ForgeKind,
    pub(crate) base_url: String,
    pub(crate) auth_scheme: AuthScheme,
    pub(crate) repo: RepoRef,
    pub(crate) credential: CredentialRef,
}

/// One loaded forge plugin with its settings.
pub struct PluginForgeClient {
    host: PluginHost,
    tokens: Arc<dyn CredentialTokens>,
    settings: BTreeMap<String, String>,
    webhook_secret: Option<SecretString>,
    allow_plain_http: bool,
    extra_hosts: Vec<String>,
    sleeper: Arc<dyn Sleeper>,
}

/// Why a webhook delivery was not turned into events.
#[derive(Debug, thiserror::Error)]
pub enum WebhookError {
    /// The plugin is unknown, did not load, exports no `webhooks` or has no webhook secret.
    #[error("no webhook endpoint for this plugin")]
    NotFound,
    /// The signature check failed or the plugin skipped it.
    #[error("webhook signature not verified")]
    Unverified,
    /// The plugin rejected the payload.
    #[error("invalid webhook payload: {0}")]
    InvalidInput(String),
    /// The plugin call failed.
    #[error("webhook handling failed: {0}")]
    Failed(IntegrationError),
}

impl PluginForgeClient {
    pub fn new(
        host: PluginHost,
        tokens: Arc<dyn CredentialTokens>,
        settings: BTreeMap<String, String>,
    ) -> Self {
        Self {
            host,
            tokens,
            settings,
            webhook_secret: None,
            allow_plain_http: false,
            extra_hosts: Vec::new(),
            sleeper: Arc::new(TokioSleeper),
        }
    }

    /// Waits between retries with `sleeper` instead of the tokio clock; for tests.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_sleeper(mut self, sleeper: Arc<dyn Sleeper>) -> Self {
        self.sleeper = sleeper;
        self
    }

    /// Lets the plugin reach `hosts` (`host`, `*.suffix` or `prefix*.suffix`) without the forge
    /// credential.
    #[must_use]
    pub fn with_extra_hosts(mut self, hosts: Vec<String>) -> Self {
        self.extra_hosts = hosts;
        self
    }

    /// Accepts webhooks signed with `secret`.
    #[must_use]
    pub fn with_webhook_secret(mut self, secret: SecretString) -> Self {
        self.webhook_secret = Some(secret);
        self
    }

    /// Whether the plugin exports `webhooks`.
    pub fn exports_webhooks(&self) -> bool {
        self.host.capabilities().webhooks
    }

    /// How the plugin's deliveries are authenticated; `None` without `webhooks`.
    pub fn signature_scheme(&self) -> Option<&SignatureScheme> {
        self.host.signature_scheme()
    }

    /// The secret webhook deliveries are verified with, only for a plugin that exports
    /// `webhooks`; the settings page of a project reveals it to admins.
    pub fn webhook_secret(&self) -> Option<&SecretString> {
        self.webhook_secret
            .as_ref()
            .filter(|_| self.exports_webhooks())
    }

    /// Parses one webhook delivery on an instance without project, credential or allowed hosts.
    /// Events count only if the plugin verified the signature through the host, or, for a static
    /// credential, if the host accepted it before the call.
    pub async fn handle_webhook(
        &self,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Vec<ParsedEvent>, WebhookError> {
        let secret = self.webhook_secret().ok_or(WebhookError::NotFound)?;
        let mut headers = headers.to_vec();
        let webhook = match self.signature_scheme() {
            Some(SignatureScheme::StaticCredential { header, format }) => {
                let declared = |(name, _): &(String, String)| name.eq_ignore_ascii_case(header);
                let accepted = headers
                    .iter()
                    .find(|h| declared(h))
                    .is_some_and(|(_, value)| {
                        credential::matches(*format, value, secret.expose_secret())
                    });
                if !accepted {
                    return Err(WebhookError::Unverified);
                }
                // The plugin never sees the credential.
                headers.retain(|h| !declared(h));
                WebhookCall::preverified()
            }
            _ => WebhookCall::new(secret, body),
        };
        self.parse(headers, body, webhook).await
    }

    /// [`Self::handle_webhook`] for a delivery the webhook receiver already checked and stripped
    /// of its credential header. Only a `static-credential` plugin takes one.
    pub async fn handle_preverified_webhook(
        &self,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Vec<ParsedEvent>, WebhookError> {
        self.webhook_secret().ok_or(WebhookError::NotFound)?;
        if !matches!(
            self.signature_scheme(),
            Some(SignatureScheme::StaticCredential { .. })
        ) {
            return Err(WebhookError::Unverified);
        }
        self.parse(headers.to_vec(), body, WebhookCall::preverified())
            .await
    }

    async fn parse(
        &self,
        headers: Vec<(String, String)>,
        body: &[u8],
        webhook: WebhookCall,
    ) -> Result<Vec<ParsedEvent>, WebhookError> {
        let mut settings: HashMap<String, String> = self.settings.clone().into_iter().collect();
        settings.remove(BOT_LOGIN);
        let spec = InstanceSpec {
            policy: None,
            settings,
            webhook: Some(webhook),
        };
        let body = body.to_vec();
        let (events, verified) = self
            .host
            .run(spec, |plugin: &Forge, store| {
                Box::pin(async move {
                    let parsed = plugin
                        .darkfactory_integrations_webhooks()
                        .call_handle_webhook(&mut *store, &headers, &body)
                        .await?;
                    let verified = store.data().webhook_verified();
                    Ok(parsed.map(|events| (events, verified)))
                })
            })
            .await
            .map_err(|e| match e {
                wit::Error::Unauthorized(_) => WebhookError::Unverified,
                wit::Error::InvalidInput(m) => WebhookError::InvalidInput(m),
                other => WebhookError::Failed(convert::from_error(other)),
            })?;
        if !verified {
            return Err(WebhookError::Unverified);
        }
        Ok(events.into_iter().map(convert::from_parsed_event).collect())
    }

    /// Login of the account owning the target's credential.
    pub(crate) async fn whoami(&self, target: &RepoTarget) -> Result<String, IntegrationError> {
        self.call(target, |plugin: &Forge, store| {
            Box::pin(async move {
                plugin
                    .darkfactory_integrations_webhooks()
                    .call_whoami(store)
                    .await
            })
        })
        .await
    }

    /// Login of the account `token` acts as, for a token that is not stored yet (the account step
    /// of a connect). One attempt, no retry; the token is used as given.
    pub(crate) async fn whoami_with(
        &self,
        target: &RepoTarget,
        token: SecretString,
    ) -> Result<String, IntegrationError> {
        check_route(target)?;
        let token = CredentialToken {
            value: token,
            expires_at: None,
            git_username: None,
            bot_login: None,
        };
        let status = Arc::new(AtomicU16::new(0));
        let mut spec = self.instance_spec(target, &token, &Arc::new(AtomicBool::new(false)))?;
        spec.policy = spec
            .policy
            .map(|policy| policy.recording_status(status.clone()));
        self.host
            .run(spec, |plugin: &Forge, store| {
                Box::pin(async move {
                    plugin
                        .darkfactory_integrations_webhooks()
                        .call_whoami(store)
                        .await
                })
            })
            .await
            .map_err(|error| refusal_without_text(&status, convert::from_error(error)))
    }

    /// `login`'s relationship to the target repository.
    pub(crate) async fn author_role(
        &self,
        target: &RepoTarget,
        login: &str,
    ) -> Result<AuthorRole, IntegrationError> {
        let repo = convert::repo(&target.repo);
        self.call(target, |plugin: &Forge, store| {
            let (repo, login) = (repo.clone(), login.to_string());
            Box::pin(async move {
                let webhooks = plugin.darkfactory_integrations_webhooks();
                webhooks.call_author_role(store, &repo, &login).await
            })
        })
        .await
        .map(convert::from_role)
    }

    /// Lets plugins reach `http://` base URLs; for tests against a local mock server.
    #[must_use]
    pub(crate) fn allow_plain_http(mut self) -> Self {
        self.allow_plain_http = true;
        self
    }

    pub(crate) async fn create_pull_request(
        &self,
        target: &RepoTarget,
        mut req: NewPullRequest,
    ) -> Result<PullRequest, IntegrationError> {
        req.repo = target.repo.clone();
        let request = convert::new_pull_request(req);
        self.call(target, |plugin: &Forge, store| {
            let request = request.clone();
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_create(store, &request).await
            })
        })
        .await
        .map(convert::from_pull_request)
    }

    pub(crate) async fn find_open_pull_request(
        &self,
        target: &RepoTarget,
        head: &str,
        base: &str,
    ) -> Result<Option<PullRequest>, IntegrationError> {
        let repo = convert::repo(&target.repo);
        self.call(target, |plugin: &Forge, store| {
            let (repo, head, base) = (repo.clone(), head.to_string(), base.to_string());
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_find_open(store, &repo, &head, &base).await
            })
        })
        .await
        .map(|pr| pr.map(convert::from_pull_request))
    }

    pub(crate) async fn list_open_pull_requests(
        &self,
        target: &RepoTarget,
        head: &str,
    ) -> Result<Vec<PullRequest>, IntegrationError> {
        let filter = PullRequestFilter::default();
        let listed = self.list_pull_requests(target, Some(head), &filter).await?;
        Ok(listed.into_iter().map(|l| l.pr).collect())
    }

    /// Open pull requests with author and labels; `head` is the exact head branch in the
    /// repository itself, `filter` the other criteria.
    pub(crate) async fn list_pull_requests(
        &self,
        target: &RepoTarget,
        head: Option<&str>,
        filter: &PullRequestFilter,
    ) -> Result<Vec<ListedPullRequest>, IntegrationError> {
        let repo = convert::repo(&target.repo);
        let filter = convert::open_filter(head, filter);
        self.call(target, |plugin: &Forge, store| {
            let (repo, filter) = (repo.clone(), filter.clone());
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_list_open(store, &repo, &filter).await
            })
        })
        .await
        .map(|prs| prs.into_iter().map(convert::from_listed).collect())
    }

    pub(crate) async fn get_pull_request(
        &self,
        target: &RepoTarget,
        number: u64,
    ) -> Result<PullRequest, IntegrationError> {
        let id = convert::pull_request_ref(&target.repo, number);
        self.call(target, |plugin: &Forge, store| {
            let id = id.clone();
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_get(store, &id).await
            })
        })
        .await
        .map(convert::from_pull_request)
    }

    /// The checks of `git_ref`; `Unsupported` if the plugin has no `ci` export.
    pub(crate) async fn ci_status(
        &self,
        target: &RepoTarget,
        git_ref: &str,
    ) -> Result<CiStatus, IntegrationError> {
        let repo = convert::repo(&target.repo);
        self.call(target, |plugin: &CiProvider, store| {
            let (repo, git_ref) = (repo.clone(), git_ref.to_string());
            Box::pin(async move {
                plugin
                    .darkfactory_integrations_ci()
                    .call_status(store, &repo, &git_ref)
                    .await
            })
        })
        .await
        .map(convert::from_ci_status)
    }

    /// The end of the log of `job_id`; `Unsupported` if the plugin has no `ci` export.
    pub(crate) async fn ci_job_log(
        &self,
        target: &RepoTarget,
        job_id: u64,
    ) -> Result<CiJobLog, IntegrationError> {
        let repo = convert::repo(&target.repo);
        self.call(target, |plugin: &CiProvider, store| {
            let repo = repo.clone();
            Box::pin(async move {
                plugin
                    .darkfactory_integrations_ci()
                    .call_job_log(store, &repo, job_id)
                    .await
            })
        })
        .await
        .map(|log| CiJobLog {
            text: log.text,
            head_dropped: log.head_dropped,
        })
    }

    /// The entries of directory `path` at `rev`; `InvalidInput` for a path that leaves the
    /// repository, `Unsupported` if the plugin has no `contents` export.
    pub(crate) async fn list_repo_dir(
        &self,
        target: &RepoTarget,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoListing, IntegrationError> {
        check_repo_path(path)?;
        check_revision(rev)?;
        let (repo, rev) = (convert::repo(&target.repo), convert::revision(rev));
        self.call(target, |plugin: &ContentsProvider, store| {
            let (repo, rev, path) = (repo.clone(), rev.clone(), path.to_string());
            Box::pin(async move {
                plugin
                    .darkfactory_integrations_contents()
                    .call_list(store, &repo, &rev, &path)
                    .await
            })
        })
        .await
        .map(convert::from_listing)
    }

    /// The file at `path` and `rev`; at most [`MAX_REPO_FILE_BYTES`], also if the plugin returns
    /// more. `InvalidInput` for a path that leaves the repository, `Unsupported` if the plugin has
    /// no `contents` export.
    pub(crate) async fn read_repo_file(
        &self,
        target: &RepoTarget,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoFile, IntegrationError> {
        check_repo_path(path)?;
        check_revision(rev)?;
        let (repo, rev) = (convert::repo(&target.repo), convert::revision(rev));
        let file = self
            .call(target, |plugin: &ContentsProvider, store| {
                let (repo, rev, path) = (repo.clone(), rev.clone(), path.to_string());
                Box::pin(async move {
                    plugin
                        .darkfactory_integrations_contents()
                        .call_get_file(store, &repo, &rev, &path)
                        .await
                })
            })
            .await
            .map(convert::from_file)?;
        match &file.content {
            RepoContent::File(bytes) if bytes.len() as u64 > MAX_REPO_FILE_BYTES => {
                Err(IntegrationError::TooLarge(bytes.len() as u64))
            }
            _ => Ok(file),
        }
    }

    pub(crate) async fn update_pull_request(
        &self,
        target: &RepoTarget,
        number: u64,
        ch: PullRequestUpdate,
    ) -> Result<PullRequest, IntegrationError> {
        let id = convert::pull_request_ref(&target.repo, number);
        let changes = convert::pull_request_update(ch);
        self.call(target, |plugin: &Forge, store| {
            let (id, changes) = (id.clone(), changes.clone());
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_update(store, &id, &changes).await
            })
        })
        .await
        .map(convert::from_pull_request)
    }

    pub(crate) async fn merge_pull_request(
        &self,
        target: &RepoTarget,
        number: u64,
        head_sha: &str,
    ) -> Result<(), IntegrationError> {
        let id = convert::pull_request_ref(&target.repo, number);
        self.call(target, |plugin: &Forge, store| {
            let (id, head_sha) = (id.clone(), head_sha.to_string());
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_merge(store, &id, &head_sha).await
            })
        })
        .await
    }

    pub(crate) async fn create_branch(
        &self,
        target: &RepoTarget,
        name: &str,
        from: &str,
    ) -> Result<(), IntegrationError> {
        let repo = convert::repo(&target.repo);
        self.call(target, |plugin: &Forge, store| {
            let (repo, name, from) = (repo.clone(), name.to_string(), from.to_string());
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_create_branch(store, &repo, &name, &from).await
            })
        })
        .await
    }

    pub(crate) async fn list_pull_request_feedback(
        &self,
        target: &RepoTarget,
        number: u64,
        since: Option<&str>,
    ) -> Result<Feedback, IntegrationError> {
        let id = convert::pull_request_ref(&target.repo, number);
        self.call(target, |plugin: &Forge, store| {
            let (id, since) = (id.clone(), since.map(str::to_string));
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_list_feedback(store, &id, since.as_deref()).await
            })
        })
        .await
        .map(convert::from_feedback)
    }

    pub(crate) async fn reply_to_review_thread(
        &self,
        target: &RepoTarget,
        number: u64,
        thread: &str,
        body: &str,
    ) -> Result<Comment, IntegrationError> {
        let id = convert::pull_request_ref(&target.repo, number);
        self.call(target, |plugin: &Forge, store| {
            let (id, thread, body) = (id.clone(), thread.to_string(), body.to_string());
            Box::pin(async move {
                let prs = plugin.darkfactory_integrations_pull_requests();
                prs.call_reply(store, &id, &thread, &body).await
            })
        })
        .await
        .map(convert::from_posted_comment)
    }

    pub(crate) async fn get_issue(
        &self,
        target: &RepoTarget,
        number: u64,
    ) -> Result<Issue, IntegrationError> {
        let id = convert::issue_ref(&target.repo, number);
        self.call(target, |plugin: &Forge, store| {
            let id = id.clone();
            Box::pin(async move {
                let issues = plugin.darkfactory_integrations_issues();
                issues.call_get(store, &id).await
            })
        })
        .await
        .map(convert::from_issue)
    }

    pub(crate) async fn list_issues(
        &self,
        target: &RepoTarget,
        filter: &IssueFilter,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<IssuePage, IntegrationError> {
        let repo = convert::repo(&target.repo);
        let filter = convert::issue_filter(filter);
        self.call(target, |plugin: &Forge, store| {
            let (repo, filter) = (repo.clone(), filter.clone());
            let cursor = cursor.map(str::to_string);
            Box::pin(async move {
                let issues = plugin.darkfactory_integrations_issues();
                issues
                    .call_list(store, &repo, &filter, limit, cursor.as_deref())
                    .await
            })
        })
        .await
        .map(convert::from_issue_page)
    }

    /// Not idempotent; only `rate-limited` and `transport` errors are retried, like every call.
    pub(crate) async fn create_issue(
        &self,
        target: &RepoTarget,
        issue: &NewIssue,
    ) -> Result<Issue, IntegrationError> {
        let repo = convert::repo(&target.repo);
        let issue = convert::new_issue(issue);
        self.call(target, |plugin: &Forge, store| {
            let (repo, issue) = (repo.clone(), issue.clone());
            Box::pin(async move {
                let issues = plugin.darkfactory_integrations_issues();
                issues.call_create(store, &repo, &issue).await
            })
        })
        .await
        .map(convert::from_issue)
    }

    pub(crate) async fn add_issue_comment(
        &self,
        target: &RepoTarget,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationError> {
        let id = convert::issue_ref(&target.repo, number);
        self.call(target, |plugin: &Forge, store| {
            let (id, body) = (id.clone(), body.to_string());
            Box::pin(async move {
                let issues = plugin.darkfactory_integrations_issues();
                issues.call_add_comment(store, &id, &body).await
            })
        })
        .await
        .map(convert::from_comment)
    }

    /// Runs `op` on a fresh instance allowed to reach the target's base URL with the credential's
    /// token, retrying rate limits and transport errors. The token is obtained inside each attempt.
    /// A `401` for an expiring token reports it as rejected and repeats the call once (design D6).
    /// `E` is the export `op` calls (`Forge`, or `CiProvider`, which a component may lack).
    async fn call<E, R, F>(&self, target: &RepoTarget, op: F) -> Result<R, IntegrationError>
    where
        E: Export,
        F: for<'a> Fn(
                &'a E,
                &'a mut Store<State>,
            ) -> BoxFuture<'a, wasmtime::Result<Result<R, wit::Error>>>
            + Sync,
    {
        check_route(target)?;
        // Before the token: a missing export is `unsupported` even if the token is unavailable.
        self.host.check::<E>().map_err(convert::from_error)?;
        let unauthorized = Arc::new(AtomicBool::new(false));
        let (result, used) = self.attempts(target, &op, &unauthorized).await;
        let is_unauthorized = matches!(result, Err(IntegrationError::Unauthorized(_)));
        // A `403` is a missing permission, not a bad token: only an HTTP `401` counts, and a
        // fixed token cannot be replaced.
        let Some(token) = used.filter(|token| {
            is_unauthorized && token.expires_at.is_some() && unauthorized.load(Ordering::SeqCst)
        }) else {
            return result;
        };
        self.tokens.reject(&target.credential, &token.value).await;
        self.attempts(target, &op, &unauthorized).await.0
    }

    /// One `with_retries` run; also returns the token of its last attempt.
    async fn attempts<E, R, F>(
        &self,
        target: &RepoTarget,
        op: &F,
        unauthorized: &Arc<AtomicBool>,
    ) -> (Result<R, IntegrationError>, Option<CredentialToken>)
    where
        E: Export,
        F: for<'a> Fn(
                &'a E,
                &'a mut Store<State>,
            ) -> BoxFuture<'a, wasmtime::Result<Result<R, wit::Error>>>
            + Sync,
    {
        let used = std::sync::Mutex::new(None);
        let result = with_retries(self.sleeper.as_ref(), || async {
            unauthorized.store(false, Ordering::SeqCst);
            let token = self
                .tokens
                .token(&target.credential)
                .await
                .map_err(token_error)?;
            let spec = self.instance_spec(target, &token, unauthorized)?;
            *used
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(token);
            self.host
                .run(spec, |plugin, store| op(plugin, store))
                .await
                .map_err(convert::from_error)
        })
        .await;
        let used = used
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (result, used)
    }

    fn instance_spec(
        &self,
        target: &RepoTarget,
        token: &CredentialToken,
        unauthorized: &Arc<AtomicBool>,
    ) -> Result<InstanceSpec, IntegrationError> {
        let mut policy =
            HttpPolicy::for_base_url(&target.base_url, token.value.clone(), auth_scheme(target))
                .map_err(IntegrationError::Config)?
                .with_extra_hosts(&self.extra_hosts)
                .flagging_unauthorized(unauthorized.clone());
        if self.allow_plain_http {
            policy = policy.allow_plain_http();
        }
        Ok(InstanceSpec {
            policy: Some(policy),
            settings: plugin_settings(&self.settings, &target.base_url, token.bot_login.as_deref()),
            webhook: None,
        })
    }
}

/// The settings of a project's plugin instance: the configured ones, plus the `base-url` of the
/// route and, for a GitHub App, `bot-login`. The host decides both: a configured value never
/// reaches the plugin.
fn plugin_settings(
    configured: &BTreeMap<String, String>,
    base_url: &str,
    bot_login: Option<&str>,
) -> HashMap<String, String> {
    let mut settings: HashMap<String, String> = configured
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .chain([("base-url".to_string(), base_url.to_string())])
        .collect();
    settings.remove(BOT_LOGIN);
    if let Some(bot_login) = bot_login {
        settings.insert(BOT_LOGIN.to_string(), bot_login.to_string());
    }
    settings
}

/// The plugin setting the host sets for a GitHub App: the login of its bot.
const BOT_LOGIN: &str = "bot-login";

/// A repository path is relative to the root and `/`-separated: no leading `/`, no backslash and
/// no `..` segment, so a read can't be pointed outside the repository.
fn check_repo_path(path: &str) -> Result<(), IntegrationError> {
    if path.starts_with('/') || path.contains('\\') || path.split('/').any(|s| s == "..") {
        return Err(IntegrationError::InvalidInput(format!(
            "invalid repository path `{path}`: it must be relative to the repository root, use `/` and have no `..` segment"
        )));
    }
    Ok(())
}

/// A branch, tag or commit name goes into the path of a forge URL: no empty or `..` segment, no
/// leading `/` and no backslash (Git refs cannot contain them either).
fn check_revision(rev: &Revision) -> Result<(), IntegrationError> {
    let (Revision::Branch(name) | Revision::Tag(name) | Revision::Commit(name)) = rev;
    if name.contains('\\') || name.split('/').any(|s| s.is_empty() || s == "..") {
        return Err(IntegrationError::InvalidInput(format!(
            "invalid revision `{name}`: it has an empty or `..` segment, a leading `/` or a backslash"
        )));
    }
    Ok(())
}

/// A GitHub App credential needs a route served by the GitHub plugin with the credential's own
/// API URL (design D4); otherwise the App's token or JWT could go to another forge.
fn check_route(target: &RepoTarget) -> Result<(), IntegrationError> {
    if credential_fits(&target.forge, &target.base_url, &target.credential.kind) {
        return Ok(());
    }
    let is = match &target.credential.kind {
        CredentialKind::GitHubApp { api_url, .. } => {
            format!("is a GitHub App for the API `{api_url}`")
        }
        kind @ CredentialKind::OAuth { .. } if kind.is_mcp_server_oauth() => {
            "is an MCP server OAuth credential reference, which acts on no forge".to_owned()
        }
        CredentialKind::OAuth {
            issuer: Some(issuer),
            ..
        } => format!("is a Forgejo OAuth application for `{issuer}`"),
        CredentialKind::OAuth { issuer: None, .. } => "has no OAuth client".to_owned(),
        CredentialKind::Token { .. } => "does not fit the route".to_owned(),
    };
    Err(IntegrationError::Config(format!(
        "credential `{}` {is}, but the project's forge API is `{}` of the {} plugin",
        target.credential.name,
        target.base_url,
        target.forge.label(),
    )))
}

/// `error` of a call whose answers the forge controls, as a fixed text with the HTTP status of the
/// last answer and nothing of the forge's own message. Errors of the host itself stay.
fn refusal_without_text(status: &AtomicU16, error: IntegrationError) -> IntegrationError {
    match (error, status.load(Ordering::SeqCst)) {
        (error @ (IntegrationError::Config(_) | IntegrationError::Internal(_)), _) => error,
        (_, 0) => IntegrationError::Transport("the forge could not be reached".into()),
        (_, status) => IntegrationError::Upstream(df_core::UpstreamError {
            status,
            message: "the forge refused the request".into(),
        }),
    }
}

/// How the credential's token is sent: an OAuth access token is always a `Bearer` token (RFC
/// 6750), whatever the route's `authScheme`.
fn auth_scheme(target: &RepoTarget) -> AuthScheme {
    match target.credential.kind {
        CredentialKind::OAuth { .. } => AuthScheme::Bearer,
        CredentialKind::Token { .. } | CredentialKind::GitHubApp { .. } => target.auth_scheme,
    }
}

/// Maps a token failure to what the retry policy and the callers act on: a failure that may pass
/// is `rate-limited` with the wait the error names, or `transport` without one; the rest is a
/// configuration error.
fn token_error(error: CredentialTokenError) -> IntegrationError {
    let message = error.to_string();
    match error {
        CredentialTokenError::Mint {
            retry: Some(retry), ..
        } => match (retry, retry.retry_after_seconds()) {
            (MintRetry::Unavailable { .. }, None) => IntegrationError::Transport(message),
            (_, retry_after_seconds) => IntegrationError::RateLimited(RateLimit {
                retry_after_seconds,
                message,
            }),
        },
        _ => IntegrationError::Config(message),
    }
}

#[cfg(test)]
mod tests {
    use df_core::{ApiUrl, CredentialRefId, SecretRef};

    use super::*;

    #[test]
    fn revision_names_cannot_climb_out_of_the_url_path() {
        for ok in ["main", "feature/x", "v1.0", "a..b"] {
            assert!(
                check_revision(&Revision::Branch(ok.into())).is_ok(),
                "`{ok}`"
            );
        }
        for bad in ["", "..", "../../x", "a/../b", "/x", "a//b", "a\\b", "a/"] {
            for rev in [
                Revision::Branch(bad.into()),
                Revision::Tag(bad.into()),
                Revision::Commit(bad.into()),
            ] {
                assert!(
                    matches!(check_revision(&rev), Err(IntegrationError::InvalidInput(_))),
                    "{rev:?}"
                );
            }
        }
    }

    #[test]
    fn repository_paths_must_stay_inside_the_repository() {
        for ok in [
            "",
            "README.md",
            ".dark-factory/Containerfile",
            "a..b/..c",
            "dir/",
        ] {
            assert!(check_repo_path(ok).is_ok(), "`{ok}`");
        }
        for bad in ["..", "../x", "a/../b", "a/..", "/abs", "a\\b"] {
            assert!(
                matches!(check_repo_path(bad), Err(IntegrationError::InvalidInput(_))),
                "`{bad}`"
            );
        }
    }

    fn settings(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    // Scenario "GitHub App credential".
    #[test]
    fn github_app_credential_gives_the_plugin_its_bot_login() {
        let got = plugin_settings(&settings(&[]), "https://api.github.com", Some("acme[bot]"));
        assert_eq!(got.get("bot-login").map(String::as_str), Some("acme[bot]"));
        assert_eq!(
            got.get("base-url").map(String::as_str),
            Some("https://api.github.com")
        );
    }

    // Scenario "Token credential".
    #[test]
    fn token_credential_sets_no_bot_login() {
        let got = plugin_settings(&settings(&[]), "https://api.github.com", None);
        assert!(!got.contains_key("bot-login"));
    }

    // Scenario "Configured bot login".
    #[test]
    fn configured_bot_login_never_reaches_the_plugin() {
        let configured = settings(&[("bot-login", "someone"), ("draft-mode", "auto")]);
        let got = plugin_settings(&configured, "https://api.github.com", None);
        assert!(!got.contains_key("bot-login"));
        assert_eq!(got.get("draft-mode").map(String::as_str), Some("auto"));

        let got = plugin_settings(&configured, "https://api.github.com", Some("acme[bot]"));
        assert_eq!(got.get("bot-login").map(String::as_str), Some("acme[bot]"));
    }

    fn target(forge: ForgeKind, base_url: &str) -> RepoTarget {
        RepoTarget {
            forge,
            base_url: base_url.into(),
            auth_scheme: AuthScheme::Bearer,
            repo: RepoRef {
                owner: "o".into(),
                name: "r".into(),
            },
            credential: CredentialRef {
                id: CredentialRefId::new(),
                name: "gh-app".into(),
                kind: CredentialKind::GitHubApp {
                    secret_ref: SecretRef::parse("k8s://gh-app/private-key").unwrap(),
                    app_id: 1,
                    installation_id: 2,
                    api_url: ApiUrl::parse("https://api.github.com").unwrap(),
                },
            },
        }
    }

    #[test]
    fn github_app_credential_is_checked_against_the_route() {
        assert!(check_route(&target(ForgeKind::GitHub, "https://api.github.com")).is_ok());

        let wrong_url = check_route(&target(ForgeKind::GitHub, "https://git.example.org"));
        let wrong_forge = check_route(&target(ForgeKind::Forgejo, "https://api.github.com"));
        for error in [wrong_url, wrong_forge] {
            let text = error.unwrap_err().to_string();
            assert!(
                text.contains("`gh-app`") && text.contains("https://api.github.com"),
                "{text}"
            );
        }
    }

    #[test]
    fn token_failures_that_may_pass_are_retryable_and_the_rest_are_configuration_errors() {
        let mint = |retry| CredentialTokenError::Mint {
            credential: "gh-app".into(),
            reason: "HTTP 503".into(),
            retry,
        };
        let limited = |s| MintRetry::RateLimited {
            retry_after_seconds: s,
        };
        let unavailable = |s| MintRetry::Unavailable {
            retry_after_seconds: s,
        };
        let after_5 = |e| {
            matches!(
                token_error(e),
                IntegrationError::RateLimited(RateLimit {
                    retry_after_seconds: Some(5),
                    ..
                })
            )
        };

        assert!(after_5(mint(Some(limited(Some(5))))));
        assert!(after_5(mint(Some(unavailable(Some(5))))));
        assert!(matches!(
            token_error(mint(Some(limited(None)))),
            IntegrationError::RateLimited(RateLimit {
                retry_after_seconds: None,
                ..
            })
        ));
        assert!(matches!(
            token_error(mint(Some(unavailable(None)))),
            IntegrationError::Transport(_)
        ));
        assert!(matches!(
            token_error(mint(None)),
            IntegrationError::Config(_)
        ));
        let invalid = CredentialTokenError::Invalid {
            credential: "gh-app".into(),
            reason: "bad".into(),
        };
        assert!(matches!(token_error(invalid), IntegrationError::Config(_)));
    }
}
