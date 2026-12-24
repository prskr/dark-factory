//! Core domain types, instance configuration, and provider trait seams for Dark Factory.

pub mod artifacts;
pub mod branch;
pub mod config;
pub mod continuation_summary;
pub mod domain;
pub mod forge;
pub mod harness;
pub mod header_template;
pub mod host;
pub mod ids;
pub mod image_build;
pub mod keys;
pub mod lifecycle;
pub mod mcp;
pub mod memory;
pub mod model_provider;
pub mod oauth_connect;
pub mod persona;
pub mod public_address;
pub mod question;
pub mod renewal;
pub mod routing;
pub mod run_transition;
pub mod schedule;
pub mod sealed;
pub mod seams;
pub mod secret_cache;
pub mod secret_ref;
pub mod secret_router;
pub mod secret_stores;
pub mod secrets;
pub mod sidecar;
pub mod signing_key;
pub mod skill;
pub mod stop;
pub mod task_retention;
pub mod task_transition;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;
pub mod title;
pub mod webhooks;

pub use branch::{
    BranchError, ExistingBranch, RewritePolicy, SubtaskMerge, default_agent_branch_globs,
    matches_agent_branch,
};
pub use config::{
    ArtifactsConfig, AuthConfig, AuthScheme, CLAUDE_CODE_HARNESS, ClusterTargetsConfig,
    ConfigError, DatabaseConfig, ImageBuildConfig, InstanceConfig, MAX_PLUGIN_CALL_TIMEOUT_SECONDS,
    NetworkConfig, PluginConfig, ReceiverTls, SandboxEndpointsConfig, SandboxProvisioningConfig,
    SandboxSectionConfig, SigningKeyReference, WebhookReceiverConfig, WebhookSecretConfig,
};
pub use continuation_summary::ContinuationSummary;
pub use domain::{
    CAPACITY_DETAIL, DependencyKind, PERSONA_DESCRIPTION_MAX_CHARS, ParseEnumError, Principal,
    RunOutcome, RunState, StatusGroup, StatusSet, TaskKind, TaskSort, TaskStatus, is_satisfied,
    system_reason,
};
pub use forge::ForgeKind;
pub use ids::{
    CredentialRefId, EgressEntryId, ImageBuildId, PersonaId, ProjectId, PromptId, RequestId,
    RoutineId, RunId, TaskId, ToolCallId, UserId,
};
pub use image_build::{ImageBuildState, ImageProblem, ImageSources, ImageStatus, ProjectImage};
pub use keys::{KeyError, ProjectKey, TaskKey, is_chat_key};
pub use lifecycle::{EventType, InstanceSubscription, LifecycleEventsConfig};
pub use persona::{CommitIdentity, IdentityError, PersonaIdentity};
pub use question::{
    AnswerError, AnswerField, QuestionAnswer, QuestionKind, QuestionOption, QuestionSpec,
    RawOption, RawQuestion, SpecError,
};
pub use seams::{
    ApiUrl, ApiUrlError, Author, AuthorRole, AuthorizationNeededReason, BuildContainer, BuildFile,
    BuildPodEvent, BuildPodOutcome, BuildPodSpec, BuildProvider, CiCheck, CiJobLog, CiState,
    CiStatus, Comment, CredentialKind, CredentialKindName, CredentialRef, CredentialToken,
    CredentialTokenError, CredentialTokens, DataVolume, Feedback, ForgeClient, IntegrationError,
    Issue, IssueFilter, IssuePage, IssueRef, IssueState, IssueStateFilter, ListedPullRequest,
    MAX_REPO_FILE_BYTES, MAX_REPO_LISTING_ENTRIES, MintRetry, NewIssue, NewPullRequest,
    PeerIdentity, PrComment, ProviderError, PullRequest, PullRequestFilter, PullRequestRef,
    PullRequestState, PullRequestUpdate, RateLimit, RepoContent, RepoEntry, RepoEntryKind,
    RepoFile, RepoListing, RepoRef, Review, ReviewComment, ReviewThread, ReviewVerdict, Revision,
    RunSandboxSpec, SandboxEvent, SandboxProvider, SecretError, SecretStore, SidecarLog,
    SidecarState, TaskVolumeSpec, UpstreamError, random_hex_secret,
};
pub use secret_ref::{SecretRef, SecretRefError};
pub use secret_router::SecretStoreRouter;
pub use secret_stores::{DefaultSecretStore, GeneratedSecrets, SecretStores};
pub use title::{
    FALLBACK_TITLE, TITLE_MAX_CHARS, TitleSource, placeholder_title, sanitize_single_line,
    sanitize_single_line_at_boundary, sanitize_title, title_too_long,
};
