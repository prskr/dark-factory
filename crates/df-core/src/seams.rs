//! Provider and integration trait seams (`SandboxProvider`, `BuildProvider`, `ForgeClient`,
//! `SecretStore`) per design D3.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;

use async_trait::async_trait;
use futures::stream::BoxStream;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::{CredentialRefId, ImageBuildId, PersonaId, ProjectId, RunId};
use crate::keys::{ProjectKey, TaskKey};
use crate::secret_ref::SecretRef;
use crate::sidecar::{SidecarFile, SidecarSpec};

// ---------------------------------------------------------------------------
// SandboxProvider
// ---------------------------------------------------------------------------

/// Specification for ensuring a task's persistent workspace volume exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskVolumeSpec {
    pub task_key: TaskKey,
    pub volume_name: String,
    pub storage_size: Option<String>,
}

impl TaskVolumeSpec {
    /// Creates a [`TaskVolumeSpec`] with the derived volume name for `task_key`.
    pub fn for_task(task_key: TaskKey) -> Self {
        let volume_name = task_key.volume_name();
        Self {
            task_key,
            volume_name,
            storage_size: None,
        }
    }
}

/// Specification for provisioning a per-run sandbox pod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSandboxSpec {
    pub run_id: RunId,
    pub run_number: u64,
    pub task_key: TaskKey,
    pub project_id: ProjectId,
    pub project_key: ProjectKey,
    pub persona_id: PersonaId,
    pub image: String,
    /// Harness whose image the sandbox mounts read-only at `/opt/harness/<harness>`; `None` when
    /// the project image brings its own adapter.
    pub harness: Option<String>,
    /// What backs `/data`.
    pub data_volume: DataVolume,
    /// The run's snapshot of its project's sidecars, in start order.
    pub sidecars: Vec<SidecarSpec>,
    /// The repository files read for the file entries of `sidecars`.
    pub sidecar_files: Vec<SidecarFile>,
    pub labels: BTreeMap<String, String>,
}

/// State of a sidecar's container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidecarState {
    Running,
    /// Not running yet or between restarts, with the reason (`CrashLoopBackOff`).
    Waiting(String),
    /// Ended, with the reason (`Completed`, `Error`).
    Terminated(String),
}

/// The log of a sidecar of a run's sandbox.
pub struct SidecarLog {
    pub state: SidecarState,
    pub restart_count: u32,
    /// The last lines of the container's output; not followed.
    pub lines: BoxStream<'static, Result<String, ProviderError>>,
}

/// The volume a sandbox pod mounts at `/data`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataVolume {
    /// The task's persistent volume (a writable workspace).
    Pvc { claim_name: String },
    /// Node-local scratch space that ends with the pod (a read-only workspace). A pod above
    /// `size_limit` (a Kubernetes quantity) is evicted.
    EmptyDir { size_limit: String },
}

/// Identity extracted from a sandbox peer's mTLS connection.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PeerIdentity {
    /// SPIFFE URI SAN from the client certificate, e.g.
    /// `spiffe://dark-factory/ns/<ns>/pod/<name>/<uid>`.
    pub uri_san: String,
    /// Source IP address of the TCP connection.
    pub peer_ip: IpAddr,
}

/// Lifecycle events emitted by [`SandboxProvider::events`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxEvent {
    Started { run_id: RunId, pod_ip: IpAddr },
    Gone { run_id: RunId, reason: String },
}

/// Errors returned by [`SandboxProvider`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProviderError {
    #[error("sandbox resource not found: {0}")]
    NotFound(String),
    #[error("invalid sandbox specification: {0}")]
    InvalidSpec(String),
    /// The provider has no room for the resource right now (for example an exceeded quota).
    /// The run is retried later and the attempt does not count as a resume.
    #[error("provider capacity exhausted: {0}")]
    Capacity(String),
    /// The provider can't create the sandbox right now (for example a cluster target is
    /// temporarily unresolvable); retry, the run is fine.
    #[error("sandbox temporarily unavailable: {0}")]
    Unavailable(String),
    #[error("kubernetes / provider failure: {0}")]
    Backend(String),
}

/// Abstracts sandbox and task volume provisioning (one plain Kubernetes Pod per run in production).
#[async_trait]
pub trait SandboxProvider: Send + Sync {
    async fn ensure_task_volume(&self, task: &TaskVolumeSpec) -> Result<(), ProviderError>;
    /// Deletes the task's volume. A volume that doesn't exist counts as deleted.
    async fn delete_task_volume(&self, task: &TaskVolumeSpec) -> Result<(), ProviderError>;
    async fn provision(&self, spec: &RunSandboxSpec) -> Result<(), ProviderError>;
    async fn teardown(&self, run_id: RunId) -> Result<(), ProviderError>;
    /// Whether a sandbox of the run exists. The scheduler provisions a stale run again only when
    /// it does not, so one that an interrupted provisioning left incomplete counts as none.
    async fn sandbox_exists(&self, run_id: RunId) -> Result<bool, ProviderError>;
    /// The log and state of sidecar `name` of the run's sandbox. [`ProviderError::NotFound`] when
    /// the sandbox or the sidecar is gone.
    async fn sidecar_logs(&self, run_id: RunId, name: &str) -> Result<SidecarLog, ProviderError>;
    /// Peer = URI SAN from the client cert + peer IP. `None` = reject.
    async fn resolve_identity(&self, peer: &PeerIdentity) -> Option<RunId>;
    /// Stream of `Started { run_id, pod_ip }` and `Gone { run_id, reason }` transitions.
    fn events(&self) -> BoxStream<'static, SandboxEvent>;
}

// ---------------------------------------------------------------------------
// BuildProvider
// ---------------------------------------------------------------------------

/// A container of a build pod, in the order they run: the builder, then the pusher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildContainer {
    Builder,
    Pusher,
}

impl BuildContainer {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Builder => "builder",
            Self::Pusher => "pusher",
        }
    }
}

/// A file of the build context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildFile {
    /// Relative to the context directory (`.dark-factory/`), `/`-separated, for example
    /// `Containerfile` or `scripts/setup.sh`.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// What a build pod is created from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPodSpec {
    pub build_id: ImageBuildId,
    pub project_key: String,
    pub number: i64,
    /// The tag the pusher pushes: `<registry prefix>/<project key in lower case>:<context hash>-<number>`.
    pub image_ref: String,
    pub files: Vec<BuildFile>,
}

/// How a build pod ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildPodOutcome {
    /// The pusher pushed the image; `digest` is `sha256:<hex>`.
    Succeeded { digest: String },
    /// Any other end: a failed container, a missing digest, the deadline, a missing push Secret
    /// or a deleted pod. The text is shown on the build page after "Failed: ".
    Failed { reason: String },
}

/// The end of the pod of a build, as the cluster reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPodEvent {
    pub build_id: ImageBuildId,
    pub outcome: BuildPodOutcome,
}

/// Runs image builds as pods in the build namespace, one pod per build with the build context as
/// `ConfigMap` (`specs/image-builds`, design D2, D3). Production: Kubernetes; tests:
/// [`crate::testing::FakeBuildProvider`].
#[async_trait]
pub trait BuildProvider: Send + Sync {
    /// Creates the pod of the build and its context `ConfigMap`, which the pod owns. A pod that
    /// exists already (another replica created it) counts as created.
    async fn create(&self, spec: &BuildPodSpec) -> Result<(), ProviderError>;

    /// The `.dockerconfigjson` content of the push Secret in the build namespace, read on every
    /// call so a rotated Secret takes effect at the next read; `Ok(None)` when the Secret does not
    /// exist or has no `.dockerconfigjson` key. Build retention reads it to delete images from
    /// the registry (change `image-build-retention`, design D4); the credential never appears in
    /// a log.
    async fn push_credentials(&self) -> Result<Option<Vec<u8>>, ProviderError>;

    /// Deletes the pod of the build; its `ConfigMap` goes with it. A pod that doesn't exist counts as
    /// deleted.
    async fn delete(&self, build: ImageBuildId) -> Result<(), ProviderError>;

    /// The builds that have a pod of this instance.
    async fn pods(&self) -> Result<Vec<ImageBuildId>, ProviderError>;

    /// The ends of build pods as they are seen from now on, and the state of the pods that exist
    /// when the stream starts.
    fn events(&self) -> BoxStream<'static, BuildPodEvent>;

    /// The output of `container`, from its start until it ends. `Ok` with an empty stream when
    /// the container never started (the builder failed before the pusher).
    async fn logs(
        &self,
        build: ImageBuildId,
        container: BuildContainer,
    ) -> Result<BoxStream<'static, Result<String, ProviderError>>, ProviderError>;
}

// ---------------------------------------------------------------------------
// ForgeClient (mirrors darkfactory:integrations@0.1.0)
// ---------------------------------------------------------------------------

/// Repository owner and name (`darkfactory:integrations/types.repo-ref`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

/// Identifies a pull request (`darkfactory:integrations/types.pull-request-ref`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PullRequestRef {
    pub repo: RepoRef,
    pub number: u64,
}

/// Identifies an issue (`darkfactory:integrations/types.issue-ref`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IssueRef {
    pub repo: RepoRef,
    pub number: u64,
}

/// Rate-limit metadata (`darkfactory:integrations/types.rate-limit`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateLimit {
    pub retry_after_seconds: Option<u32>,
    pub message: String,
}

/// Upstream HTTP error metadata (`darkfactory:integrations/types.upstream-error`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamError {
    pub status: u16,
    pub message: String,
}

/// Mirrors `darkfactory:integrations@0.1.0` `types.error` variant one-to-one.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum IntegrationError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("rate limited: {}", .0.message)]
    RateLimited(RateLimit),
    #[error("upstream error (HTTP {}): {}", .0.status, .0.message)]
    Upstream(UpstreamError),
    #[error("plugin configuration error: {0}")]
    Config(String),
    #[error("transport error: {0}")]
    Transport(String),
    /// The forge doesn't offer the operation, e.g. because it is too old, or the plugin has no
    /// `ci` capability. The message names what is missing.
    #[error("not supported: {0}")]
    Unsupported(String),
    /// A repository file is larger than [`MAX_REPO_FILE_BYTES`]; its size in bytes.
    #[error("file too large: {0} bytes")]
    TooLarge(u64),
    #[error("internal plugin error: {0}")]
    Internal(String),
}

/// Pull request state (`darkfactory:integrations/pull-requests.pull-request-state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestState {
    Open,
    Closed,
    Merged,
}

/// Pull request record (`darkfactory:integrations/pull-requests.pull-request`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub id: PullRequestRef,
    pub url: String,
    pub head: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
    pub state: PullRequestState,
    pub head_sha: String,
}

/// Which open pull requests to list (`pull-requests.open-filter` without `head`); all set fields
/// apply together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestFilter {
    /// The head branch starts with this.
    pub head_prefix: Option<String>,
    /// Login of the author.
    pub author: Option<String>,
    /// Name of a label the pull request carries.
    pub label: Option<String>,
    /// Base branch.
    pub base: Option<String>,
}

/// A pull request with its author and labels (`pull-requests.listed-pull-request`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedPullRequest {
    pub pr: PullRequest,
    pub author: String,
    pub labels: Vec<String>,
}

/// State of a check or of a whole ref (`ci.ci-state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiState {
    Success,
    Pending,
    Failure,
    /// Only as the state of a ref without checks.
    None,
}

/// One check of a ref (`ci.check`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiCheck {
    pub name: String,
    pub state: CiState,
    pub url: Option<String>,
    /// Id for [`ForgeClient::read_ci_job_log`]; only checks of the forge's own CI have one.
    pub job_id: Option<u64>,
}

/// The checks of a ref and their combined state (`ci.ci-status`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiStatus {
    pub state: CiState,
    pub checks: Vec<CiCheck>,
}

/// The end of a job log (`ci.job-log`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiJobLog {
    pub text: String,
    /// The log was longer than the plugin keeps; `text` is its end.
    pub head_dropped: bool,
}

/// Largest file `read_repo_file` returns; a larger one fails with `TooLarge`.
pub const MAX_REPO_FILE_BYTES: u64 = 1024 * 1024;

/// Most entries `list_repo_dir` returns; a larger directory is truncated.
pub const MAX_REPO_LISTING_ENTRIES: usize = 1000;

/// A point in the repository history to read at (`contents.revision`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Revision {
    Branch(String),
    Tag(String),
    /// A full commit SHA.
    Commit(String),
}

/// What a directory entry is (`contents.entry-kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoEntryKind {
    File,
    Dir,
    Symlink,
    Submodule,
}

/// One entry of a directory listing (`contents.entry`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoEntry {
    pub name: String,
    /// Relative to the repository root.
    pub path: String,
    pub kind: RepoEntryKind,
    /// Bytes; set for files.
    pub size: Option<u64>,
    /// Git object id: blob for files and symlinks, tree for directories, commit for submodules.
    pub sha: String,
}

/// One directory level at a commit (`contents.listing`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoListing {
    /// Full SHA of the commit that was read.
    pub commit: String,
    /// Sorted by name, at most [`MAX_REPO_LISTING_ENTRIES`].
    pub entries: Vec<RepoEntry>,
    /// The directory has more entries than `entries` holds.
    pub truncated: bool,
}

/// What a path of a repository holds (`contents.blob`).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RepoContent {
    File(Vec<u8>),
    /// The link target, not followed.
    Symlink(String),
    Submodule,
}

impl fmt::Debug for RepoContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(bytes) => write!(f, "File({} bytes)", bytes.len()),
            Self::Symlink(target) => f.debug_tuple("Symlink").field(target).finish(),
            Self::Submodule => f.write_str("Submodule"),
        }
    }
}

/// A file of a repository at a commit (`contents.file`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoFile {
    /// Full SHA of the commit that was read.
    pub commit: String,
    /// Blob SHA.
    pub sha: String,
    pub size: u64,
    pub content: RepoContent,
}

/// Request to open a pull request (`darkfactory:integrations/pull-requests.new-pull-request`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPullRequest {
    pub repo: RepoRef,
    pub head: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

/// Partial update to a pull request (`darkfactory:integrations/pull-requests.pull-request-update`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestUpdate {
    pub title: Option<String>,
    pub body: Option<String>,
    pub draft: Option<bool>,
}

/// Issue state (`darkfactory:integrations/issues.issue-state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueState {
    Open,
    Closed,
}

/// Issue record (`darkfactory:integrations/issues.issue`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub id: IssueRef,
    pub url: String,
    pub title: String,
    pub body: String,
    pub state: IssueState,
    pub labels: Vec<String>,
    /// The number belongs to a pull request (`get` accepts both; `list` and `create` return false).
    pub pull_request: bool,
}

/// Which issues to list (`issues.state-filter`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueStateFilter {
    #[default]
    Open,
    Closed,
    All,
}

/// Criteria of an issue listing (`issues.issue-filter`); all set fields apply together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueFilter {
    pub state: IssueStateFilter,
    /// An issue must have all of them.
    pub labels: Vec<String>,
    /// Literal free text.
    pub query: Option<String>,
}

/// One page of an issue listing (`issues.issue-page`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuePage {
    /// Issues only, newest first.
    pub issues: Vec<Issue>,
    /// Opaque; pass it to the next call. `None` when no further page can be read.
    pub next_cursor: Option<String>,
    /// More matching issues exist than were returned.
    pub truncated: bool,
}

/// An issue to create (`issues.new-issue`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewIssue {
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
}

/// Comment record (`darkfactory:integrations/issues.comment`); also the reply posted in a review
/// thread (`pull-requests.posted-comment`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub url: String,
}

/// The author's relationship to the repository (`pull-requests.author-role`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorRole {
    /// The account that owns the project's forge credential.
    Bot,
    /// A user with write access, or the forge's equivalent.
    Member,
    /// Anyone else; their text is untrusted input.
    Outside,
}

/// Author of feedback (`pull-requests.author`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub login: String,
    pub role: AuthorRole,
}

/// Verdict of a submitted review (`pull-requests.review-verdict`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewVerdict {
    Approved,
    ChangesRequested,
    Commented,
}

/// Top-level comment on a pull request (`pull-requests.pr-comment`). Timestamps are RFC 3339.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrComment {
    pub id: String,
    pub author: Author,
    pub body: String,
    pub url: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Submitted review (`pull-requests.review`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub author: Author,
    pub verdict: ReviewVerdict,
    pub body: String,
    pub url: String,
    pub submitted_at: String,
    pub updated_at: String,
}

/// Comment in a review thread (`pull-requests.review-comment`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: String,
    pub author: Author,
    pub body: String,
    pub url: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Review comments on one place in the diff (`pull-requests.review-thread`). `id` is opaque.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    pub id: String,
    pub path: String,
    /// `None` for a comment on the whole file.
    pub line: Option<u32>,
    pub resolved: bool,
    pub comments: Vec<ReviewComment>,
}

/// Feedback on a pull request (`pull-requests.feedback`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feedback {
    pub comments: Vec<PrComment>,
    pub reviews: Vec<Review>,
    pub threads: Vec<ReviewThread>,
    /// The plugin stopped at a forge listing limit.
    pub truncated: bool,
}

/// Host-side interface to code forge and issue tracker capability plugins.
#[async_trait]
pub trait ForgeClient: Send + Sync {
    async fn create_pull_request(
        &self,
        p: &ProjectId,
        req: NewPullRequest,
    ) -> Result<PullRequest, IntegrationError>;

    async fn find_open_pull_request(
        &self,
        p: &ProjectId,
        head: &str,
        base: &str,
    ) -> Result<Option<PullRequest>, IntegrationError>;

    /// The open pull requests of the project's repository whose head branch is `head` (in the
    /// repository itself, never a fork), whatever their base.
    async fn list_open_pull_requests(
        &self,
        p: &ProjectId,
        head: &str,
    ) -> Result<Vec<PullRequest>, IntegrationError>;

    /// The open pull requests of the project's repository that match `filter`, with author and
    /// labels, in the forge's order.
    async fn list_pull_requests(
        &self,
        p: &ProjectId,
        filter: &PullRequestFilter,
    ) -> Result<Vec<ListedPullRequest>, IntegrationError>;

    /// Pull request `number` of the project's repository, whatever its state.
    async fn get_pull_request(
        &self,
        p: &ProjectId,
        number: u64,
    ) -> Result<PullRequest, IntegrationError>;

    /// The checks of `git_ref` (branch, tag or commit SHA) of the project's repository.
    /// `Unsupported` if the project's plugin has no `ci` capability.
    async fn read_ci_status(
        &self,
        p: &ProjectId,
        git_ref: &str,
    ) -> Result<CiStatus, IntegrationError>;

    /// The end (at most 4 MiB) of the log of CI job `job_id` of the project's repository.
    /// `Unsupported` if the plugin or the forge can't serve logs.
    async fn read_ci_job_log(
        &self,
        p: &ProjectId,
        job_id: u64,
    ) -> Result<CiJobLog, IntegrationError>;

    /// The direct entries of directory `path` (empty: the root) of the project's repository at
    /// `rev`. `Unsupported` if the project's plugin has no `contents` capability,
    /// `InvalidInput` for a file path or a path outside the repository.
    async fn list_repo_dir(
        &self,
        p: &ProjectId,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoListing, IntegrationError>;

    /// The file at `path` of the project's repository at `rev`; at most
    /// [`MAX_REPO_FILE_BYTES`], else `TooLarge`. `Unsupported` if the project's plugin has no
    /// `contents` capability, `InvalidInput` for a directory path or a path outside the
    /// repository.
    async fn read_repo_file(
        &self,
        p: &ProjectId,
        rev: &Revision,
        path: &str,
    ) -> Result<RepoFile, IntegrationError>;

    async fn update_pull_request(
        &self,
        p: &ProjectId,
        number: u64,
        ch: PullRequestUpdate,
    ) -> Result<PullRequest, IntegrationError>;

    /// Merges pull request `number` if its head is still `head_sha`, with the repository's merge
    /// style. A moved head, a conflict or a failed check is `Conflict` or `InvalidInput`; a pull
    /// request already merged with that head counts as success.
    async fn merge_pull_request(
        &self,
        p: &ProjectId,
        number: u64,
        head_sha: &str,
    ) -> Result<(), IntegrationError>;

    /// Creates the branch `name` at the tip of the branch `from`; `Conflict` if `name` exists.
    async fn create_branch(
        &self,
        p: &ProjectId,
        name: &str,
        from: &str,
    ) -> Result<(), IntegrationError>;

    /// Takes pull request `number` out of draft (ready for review).
    async fn mark_pull_request_ready(
        &self,
        p: &ProjectId,
        number: u64,
    ) -> Result<PullRequest, IntegrationError> {
        let ready = PullRequestUpdate {
            draft: Some(false),
            ..PullRequestUpdate::default()
        };
        self.update_pull_request(p, number, ready).await
    }

    /// PR comments, reviews and review threads of pull request `number`; `since` (RFC 3339) keeps
    /// only newer items and whole threads with a newer review comment.
    async fn list_pull_request_feedback(
        &self,
        p: &ProjectId,
        number: u64,
        since: Option<&str>,
    ) -> Result<Feedback, IntegrationError>;

    /// Replies in review thread `thread`, an id from [`Self::list_pull_request_feedback`] for the
    /// same pull request.
    async fn reply_to_review_thread(
        &self,
        p: &ProjectId,
        number: u64,
        thread: &str,
        body: &str,
    ) -> Result<Comment, IntegrationError>;

    async fn get_issue(&self, p: &ProjectId, number: u64) -> Result<Issue, IntegrationError>;

    /// Issues (never pull requests) of the project's repository, at most `limit`, newest first;
    /// `cursor` is a `next_cursor` of an earlier page.
    async fn list_issues(
        &self,
        p: &ProjectId,
        filter: &IssueFilter,
        limit: u32,
        cursor: Option<&str>,
    ) -> Result<IssuePage, IntegrationError>;

    /// Creates an issue in the project's repository. Not idempotent.
    async fn create_issue(
        &self,
        p: &ProjectId,
        issue: &NewIssue,
    ) -> Result<Issue, IntegrationError>;

    async fn add_issue_comment(
        &self,
        p: &ProjectId,
        number: u64,
        body: &str,
    ) -> Result<Comment, IntegrationError>;

    /// Login of the account that owns the project's forge credential.
    async fn whoami(&self, p: &ProjectId) -> Result<String, IntegrationError>;

    /// `login`'s relationship to the project's repository.
    async fn author_role(&self, p: &ProjectId, login: &str)
    -> Result<AuthorRole, IntegrationError>;
}

// ---------------------------------------------------------------------------
// SecretStore
// ---------------------------------------------------------------------------

/// A named, database-backed credential. Its [`CredentialKind`] says what it holds; it never holds
/// a secret value itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialRef {
    pub id: CredentialRefId,
    pub name: String,
    #[serde(flatten)]
    pub kind: CredentialKind,
}

/// What a credential reference stands for, and so how it yields its token.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum CredentialKind {
    /// A fixed token; `secret_ref` names it.
    Token { secret_ref: SecretRef },
    /// A GitHub App installation; `secret_ref` names the App's private key (PEM).
    #[serde(rename = "github-app")]
    GitHubApp {
        secret_ref: SecretRef,
        app_id: u64,
        installation_id: u64,
        api_url: ApiUrl,
    },
    /// An OAuth grant Dark Factory obtained and refreshes itself. It has no secret reference: the
    /// OAuth client and its grants are in their own tables, the client secret on the client.
    /// `issuer` is the authorization server of the client (for a forge: the route's API URL);
    /// `None` while the reference has no client. The issuer is kept as the authorization server
    /// wrote it (a trailing `/` stays); `resource` is the client's RFC 8707 resource, set for an
    /// MCP server OAuth credential.
    #[serde(rename = "oauth")]
    OAuth {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issuer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resource: Option<String>,
    },
}

/// Why an `oauth` credential reference lost its grant without a person asking for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthorizationNeededReason {
    /// The authorization server answered `invalid_grant` to a refresh.
    RefreshRejected,
    /// The data key of the grant was discarded at start-up.
    KeyDiscarded,
    /// The access token expired and there is no refresh token.
    Expired,
    /// The authorization server refused the client credentials (a client credentials client).
    ClientRejected,
}

impl AuthorizationNeededReason {
    const ALL: [Self; 4] = [
        Self::RefreshRejected,
        Self::KeyDiscarded,
        Self::Expired,
        Self::ClientRejected,
    ];

    /// The name as stored (`credential_refs.authorization_needed_reason`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RefreshRejected => "refresh-rejected",
            Self::KeyDiscarded => "key-discarded",
            Self::Expired => "expired",
            Self::ClientRejected => "client-rejected",
        }
    }

    /// The reason as shown after "needs authorization:" or "Authorization needed since …:".
    pub fn label(self) -> &'static str {
        match self {
            Self::RefreshRejected => "the refresh token was rejected",
            Self::KeyDiscarded => "the data key was discarded",
            Self::Expired => "the token expired",
            Self::ClientRejected => "the authorization server refused the client credentials",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.as_str() == name)
    }
}

/// The kind of a credential without its values: how it is stored, submitted and labelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CredentialKindName {
    Token,
    GitHubApp,
    OAuth,
}

impl CredentialKindName {
    pub const ALL: [Self; 3] = [Self::Token, Self::GitHubApp, Self::OAuth];

    /// The name as stored and submitted (`token`, `github-app`, `oauth`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::GitHubApp => "github-app",
            Self::OAuth => "oauth",
        }
    }

    /// Whether credentials of this kind are connected by a flow, not created or edited in the
    /// credential form.
    pub fn is_connected_by_flow(self) -> bool {
        self == Self::OAuth
    }

    /// The name as shown (`Token`, `GitHub App`, `OAuth`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Token => "Token",
            Self::GitHubApp => "GitHub App",
            Self::OAuth => "OAuth",
        }
    }

    /// The kind named `name` (as [`Self::as_str`] writes it).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

impl CredentialKind {
    pub fn kind_name(&self) -> CredentialKindName {
        match self {
            Self::Token { .. } => CredentialKindName::Token,
            Self::GitHubApp { .. } => CredentialKindName::GitHubApp,
            Self::OAuth { .. } => CredentialKindName::OAuth,
        }
    }

    /// Whether this credential is connected by a flow, not created or edited in the credential
    /// form ([`CredentialKindName::is_connected_by_flow`]).
    pub fn is_connected_by_flow(&self) -> bool {
        self.kind_name().is_connected_by_flow()
    }

    /// Whether this is a fixed token: model providers and MCP servers accept only these.
    pub fn is_token(&self) -> bool {
        self.kind_name() == CredentialKindName::Token
    }

    /// Whether this is an MCP server OAuth credential reference: an `oauth` reference whose
    /// client has the resource of its server (a Forgejo application has none).
    pub fn is_mcp_server_oauth(&self) -> bool {
        matches!(
            self,
            Self::OAuth {
                resource: Some(_),
                ..
            }
        )
    }

    /// The secret the kind reads: the token, or the App's private key. `None` for `OAuth`.
    pub fn secret_ref(&self) -> Option<&SecretRef> {
        match self {
            Self::Token { secret_ref } | Self::GitHubApp { secret_ref, .. } => Some(secret_ref),
            Self::OAuth { .. } => None,
        }
    }
}

impl CredentialRef {
    /// The secret this credential reads: the token, or the App's private key. `None` for an
    /// `oauth` credential.
    pub fn secret_ref(&self) -> Option<&SecretRef> {
        self.kind.secret_ref()
    }
}

/// The base URL of a forge API, normalized as the routing table normalizes a route's `apiUrl`
/// (lower-case host, default port and trailing `/` removed), so two URLs of one API compare as
/// equal strings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ApiUrl(String);

/// A string that is not a usable API URL. Not echoed: the value may carry credentials.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid API URL")]
pub struct ApiUrlError;

impl ApiUrl {
    /// Normalizes `raw`. Accepts `http://`: whether plain HTTP may be used is decided where the
    /// URL is used (`network.allowPlainHttp`).
    pub fn parse(raw: &str) -> Result<Self, ApiUrlError> {
        crate::routing::normalize_api_url("", raw, true)
            .map(Self)
            .map_err(|_routing_error| ApiUrlError)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ApiUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for ApiUrl {
    type Error = ApiUrlError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

impl From<ApiUrl> for String {
    fn from(url: ApiUrl) -> Self {
        url.0
    }
}

// ---------------------------------------------------------------------------
// CredentialTokens
// ---------------------------------------------------------------------------

/// The token a credential acts with right now.
#[derive(Debug, Clone)]
pub struct CredentialToken {
    pub value: SecretString,
    /// When the token stops working; `None` for a fixed token.
    pub expires_at: Option<jiff::Timestamp>,
    /// The Git user name this token needs (`x-access-token` for a GitHub App); `None`: the
    /// instance's `agent.gitUsername`.
    pub git_username: Option<&'static str>,
    /// The login of the account the token acts as, when the kind knows it (`<slug>[bot]` for a
    /// GitHub App); `None` for a fixed token.
    pub bot_login: Option<String>,
}

/// The token of a credential, whatever its kind. The plugin host and the gateway's policy
/// snapshot get forge tokens only through it.
#[async_trait]
pub trait CredentialTokens: Send + Sync {
    /// The token of `credential`, valid for at least the renewal margin
    /// ([`crate::renewal`]).
    async fn token(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError>;

    /// The upstream rejected `rejected`. The next [`Self::token`] call returns a new token, unless
    /// another caller already replaced `rejected`; then it returns that one.
    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString);
}

/// Why a credential has no token. Never carries a secret, a JWT or a forge response body.
#[derive(Debug, Clone, Error)]
pub enum CredentialTokenError {
    #[error("credential `{credential}`: {source}")]
    Secret {
        credential: String,
        source: SecretError,
    },
    #[error("credential `{credential}`: {reason}")]
    Invalid { credential: String, reason: String },
    /// An `oauth` credential without an OAuth client or without a grant: a person connects it.
    /// `reason` is set when the grant was lost without a person asking for it.
    #[error("credential `{credential}` {}", not_connected_text(*.reason))]
    NotConnected {
        credential: String,
        reason: Option<AuthorizationNeededReason>,
    },
    /// `retry`: why a later attempt may succeed; `None` for a failure that needs a person.
    #[error("credential `{credential}`: obtaining a token failed: {reason}")]
    Mint {
        credential: String,
        reason: String,
        retry: Option<MintRetry>,
    },
}

fn not_connected_text(reason: Option<AuthorizationNeededReason>) -> String {
    reason.map_or_else(
        || "is not connected".to_owned(),
        |reason| format!("needs authorization: {}", reason.label()),
    )
}

/// A mint failure that may pass on its own, and how long to wait before the next attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintRetry {
    /// The forge limits the requests: `429`, or a `403` that is a rate limit.
    RateLimited { retry_after_seconds: Option<u32> },
    /// `5xx`, a timeout or a connection error.
    Unavailable { retry_after_seconds: Option<u32> },
}

impl MintRetry {
    /// The wait before a new mint is possible, when known.
    pub fn retry_after_seconds(self) -> Option<u32> {
        match self {
            Self::RateLimited {
                retry_after_seconds,
            }
            | Self::Unavailable {
                retry_after_seconds,
            } => retry_after_seconds,
        }
    }
}

/// Errors returned by [`SecretStore`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecretError {
    #[error("secret `{0}` not found")]
    NotFound(SecretRef),
    /// The store does not serve the scheme, or rejects the path or field. `reason` is a fixed
    /// text of the store, never the backend's raw message.
    #[error("secret reference `{reference}` is not valid for this secret store: {reason}")]
    InvalidReference {
        reference: SecretRef,
        reason: String,
    },
    #[error("secret store failed: {0}")]
    Backend(String),
}

/// Reads and writes secret values by [`SecretRef`]. A store never generates values and takes no
/// store-specific arguments (labels, owner).
#[async_trait]
pub trait SecretStore: Send + Sync {
    /// Checks `r` without contacting the backend: [`SecretError::InvalidReference`] when this
    /// store can never serve it. Passing does not mean the value exists.
    fn check(&self, r: &SecretRef) -> Result<(), SecretError>;

    /// The value `r` names. [`SecretError::NotFound`] when the store has no such value.
    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError>;

    /// Stores `value` under `r` when `r` names nothing yet, and returns the stored value: `value`,
    /// or the value another writer stored first (a lost create race reads again). Never changes
    /// an existing value. A store that cannot add `r` without changing other existing data (a
    /// Kubernetes Secret that exists without the key) returns [`SecretError::NotFound`].
    async fn create_if_absent(
        &self,
        r: &SecretRef,
        value: &SecretString,
    ) -> Result<SecretString, SecretError>;

    /// Replaces the value of an existing `r`. [`SecretError::NotFound`] when it does not exist; a
    /// concurrent change is [`SecretError::Backend`].
    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError>;

    /// Removes the value `r` names. Removing a value that does not exist succeeds.
    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError>;
}

/// 32 random bytes from the operating system, hex-encoded (64 characters). A [`SecretStore`] does
/// not generate values: the control plane does, and hands them to `create_if_absent`.
pub fn random_hex_secret() -> Result<SecretString, SecretError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_unspecified| SecretError::Backend("random generator failed".into()))?;
    Ok(SecretString::from(hex::encode(bytes)))
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;

    #[test]
    fn every_authorization_needed_reason_round_trips_through_its_name() {
        for reason in AuthorizationNeededReason::ALL {
            assert_eq!(
                AuthorizationNeededReason::from_name(reason.as_str()),
                Some(reason)
            );
        }
        assert_eq!(AuthorizationNeededReason::Expired.as_str(), "expired");
        assert_eq!(
            AuthorizationNeededReason::ClientRejected.as_str(),
            "client-rejected"
        );
    }

    #[test]
    fn random_hex_secret_is_64_hex_characters_and_differs() {
        let a = random_hex_secret().unwrap();
        let b = random_hex_secret().unwrap();
        assert_eq!(a.expose_secret().len(), 64);
        assert!(a.expose_secret().chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a.expose_secret(), b.expose_secret());
    }

    #[test]
    fn token_credential_serializes_flat_without_github_app_fields() {
        let id = CredentialRefId::new();
        let r = CredentialRef {
            id,
            name: "claude".into(),
            kind: CredentialKind::Token {
                secret_ref: SecretRef::parse("k8s://claude-sub/token").unwrap(),
            },
        };
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({
                "id": id,
                "name": "claude",
                "kind": "token",
                "secret_ref": "k8s://claude-sub/token"
            })
        );
    }

    #[test]
    fn github_app_credential_serializes_flat_and_reads_back() {
        let id = CredentialRefId::new();
        let r = CredentialRef {
            id,
            name: "gh-app".into(),
            kind: CredentialKind::GitHubApp {
                secret_ref: SecretRef::parse("k8s://gh-app/private-key").unwrap(),
                app_id: 12345,
                installation_id: 678,
                api_url: ApiUrl::parse("https://api.github.com").unwrap(),
            },
        };
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "id": id,
                "name": "gh-app",
                "kind": "github-app",
                "secret_ref": "k8s://gh-app/private-key",
                "app_id": 12345,
                "installation_id": 678,
                "api_url": "https://api.github.com"
            })
        );
        assert_eq!(serde_json::from_value::<CredentialRef>(json).unwrap(), r);
    }

    #[test]
    fn oauth_credential_serializes_flat_as_oauth_with_its_issuer() {
        let id = CredentialRefId::new();
        let r = CredentialRef {
            id,
            name: "forgejo-app".into(),
            kind: CredentialKind::OAuth {
                issuer: Some("https://git.example.org".to_owned()),
                resource: None,
            },
        };
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "id": id,
                "name": "forgejo-app",
                "kind": "oauth",
                "issuer": "https://git.example.org"
            })
        );
        assert_eq!(serde_json::from_value::<CredentialRef>(json).unwrap(), r);
    }

    #[test]
    fn not_connected_names_the_credential_and_the_reason_for_authorization() {
        let lost = CredentialTokenError::NotConnected {
            credential: "forgejo-app".into(),
            reason: Some(AuthorizationNeededReason::RefreshRejected),
        };
        assert_eq!(
            lost.to_string(),
            "credential `forgejo-app` needs authorization: the refresh token was rejected"
        );
        let fresh = CredentialTokenError::NotConnected {
            credential: "forgejo-app".into(),
            reason: None,
        };
        assert_eq!(
            fresh.to_string(),
            "credential `forgejo-app` is not connected"
        );
    }

    #[test]
    fn credential_kind_names_parse_back_and_have_labels() {
        for kind in CredentialKindName::ALL {
            assert_eq!(CredentialKindName::from_name(kind.as_str()), Some(kind));
        }
        assert_eq!(CredentialKindName::from_name("basic"), None);
        assert_eq!(CredentialKindName::GitHubApp.label(), "GitHub App");
        assert_eq!(CredentialKindName::OAuth.label(), "OAuth");
        assert_eq!(CredentialKindName::Token.as_str(), "token");
    }

    #[test]
    fn api_url_normalizes_like_a_route_and_keeps_the_path() {
        let plain = ApiUrl::parse("https://api.github.com").unwrap();
        assert_eq!(ApiUrl::parse("https://API.github.com:443/").unwrap(), plain);
        assert_eq!(plain.as_str(), "https://api.github.com");
        assert_eq!(
            ApiUrl::parse("https://ghe.example.org/api/v3")
                .unwrap()
                .as_str(),
            "https://ghe.example.org/api/v3"
        );
    }

    #[test]
    fn api_url_rejects_what_the_route_parser_rejects() {
        for raw in [
            "not a url",
            "https://user:pw@api.github.com", // kingfisher:ignore
            "https://api.github.com?x=1",
            "https://api.github.com#frag",
            "ftp://api.github.com",
            "",
        ] {
            assert_eq!(ApiUrl::parse(raw), Err(ApiUrlError), "{raw}");
        }
    }

    #[test]
    fn credential_token_error_names_the_credential_and_the_reason() {
        let mint = CredentialTokenError::Mint {
            credential: "gh-app".into(),
            reason: "HTTP 404: the App is not installed for installation 678".into(),
            retry: None,
        };
        let invalid = CredentialTokenError::Invalid {
            credential: "gh-app".into(),
            reason: "key is not an RSA key".into(),
        };
        for (error, reason) in [(mint, "HTTP 404"), (invalid, "not an RSA key")] {
            let text = error.to_string();
            assert!(text.contains("`gh-app`") && text.contains(reason), "{text}");
        }
    }
}
