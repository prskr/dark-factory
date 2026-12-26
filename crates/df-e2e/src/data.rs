//! The well-known test data written by the seed program; tests refer to the same names.

/// Project of the demo flow; tasks are `DF-<n>`.
pub const PROJECT_KEY: &str = "DF";
pub const PROJECT_NAME: &str = "Demo Factory";

/// Project whose fake agent hits a rate limit; tasks are `RL-<n>`.
pub const RATE_LIMIT_PROJECT_KEY: &str = "RL";
pub const RATE_LIMIT_PROJECT_NAME: &str = "Rate Limit";

/// Project whose fake agent hits a rate limit with a retry time of a few seconds, for the test
/// that waits for the automatic resume; tasks are `RT-<n>`.
pub const RATE_LIMIT_SHORT_PROJECT_KEY: &str = "RT";
pub const RATE_LIMIT_SHORT_PROJECT_NAME: &str = "Rate Limit Short";

/// Project whose fake agent needs `pypi.org` (demo step 4 of iteration 2); tasks are `NA-<n>`.
pub const NETWORK_PROJECT_KEY: &str = "NA";
pub const NETWORK_PROJECT_NAME: &str = "Network Access";

/// The host the fake agent of project `NA` fetches from, and the port of its `CONNECT`.
pub const NETWORK_HOST: &str = "pypi.org";
pub const NETWORK_PORT: u16 = 443;
/// What the first turn of the `NA` script says before its fetch; the proxy then denies the
/// fetch, retried once a second for up to 240 s, until the request is decided.
pub const NETWORK_NEED: &str = "I need the package index from pypi.org.";

/// Project whose fake agent commits a test token (demo step 2 of iteration 2); tasks are `SC-<n>`.
pub const SECRET_PROJECT_KEY: &str = "SC";
pub const SECRET_PROJECT_NAME: &str = "Secret Scan";

/// Project whose fake agent edits the CI workflow (demo step 3 of iteration 2); tasks are `PP-<n>`.
pub const PROTECTED_PROJECT_KEY: &str = "PP";
pub const PROTECTED_PROJECT_NAME: &str = "Protected Path";

/// Project whose fake agent commits with signing switched off (`df:signature` scenario of
/// `persona-commit-signing`); tasks are `NS-<n>`.
pub const UNSIGNED_PROJECT_KEY: &str = "NS";
pub const UNSIGNED_PROJECT_NAME: &str = "No Signature";

/// Project that hides `secret/**` and whose fake agent tries to delete `secret/value.txt` (demo
/// step 6 of iteration 3); tasks are `HP-<n>`.
pub const HIDDEN_PROJECT_KEY: &str = "HP";
pub const HIDDEN_PROJECT_NAME: &str = "Hidden Path";

/// The hidden glob of project `HP` and the file of the repository below it
/// (`setup forgejo` commits it to `main`).
pub const HIDDEN_GLOB: &str = "secret/**";
pub const HIDDEN_PATH: &str = "secret/value.txt";

/// Project whose fake agent probes the Landlock domain of its sandbox (`landlock.yaml`); tasks are
/// `LL-<n>`.
pub const LANDLOCK_PROJECT_KEY: &str = "LL";
pub const LANDLOCK_PROJECT_NAME: &str = "Landlock";

/// Project whose fake agent calls tools of MCP servers through the `ext` relay (`mcp.yaml`); tasks
/// are `MC-<n>`. The test registers its servers under unique names itself.
pub const MCP_PROJECT_KEY: &str = "MC";
pub const MCP_PROJECT_NAME: &str = "MCP tools";
/// The credential reference of the MCP servers the test registers: Secret `fake-mcp-key` of the
/// release namespace, whose value the fake MCP server expects as bearer token.
pub const MCP_CREDENTIAL_NAME: &str = "fake-mcp";
pub const MCP_CREDENTIAL_SECRET: &str = "fake-mcp-key";
pub const MCP_CREDENTIAL_KEY: &str = "key";
pub const MCP_TOKEN: &str = "e2e-mcp-token";
pub const FAKE_MCP_PORT: u16 = 8081;
/// The client of the fake MCP server's `client_credentials` grant (`mcp_upstream/oauth.rs` of
/// `fake-acp-agent` has the same values) and the Secret of the release namespace that holds its
/// secret (key `secret`).
pub const MCP_OAUTH_CLIENT_ID: &str = "dark-factory-e2e";
pub const MCP_OAUTH_CLIENT_SECRET: &str = "e2e-oauth-client-secret";
pub const MCP_OAUTH_SECRET_NAME: &str = "fake-mcp-oauth";

/// The authorization server of the fake MCP server as the control plane and the in-cluster browser
/// address it.
pub fn fake_mcp_origin() -> String {
    format!("http://fake-mcp.{FAKE_UPSTREAM_NAMESPACE}.svc:{FAKE_MCP_PORT}")
}

/// URL of the fake MCP server for the registered server `name`, as the gateway addresses it (the
/// path names the server, the fake answers with it).
pub fn fake_mcp_url(name: &str) -> String {
    format!("http://fake-mcp.{FAKE_UPSTREAM_NAMESPACE}.svc:{FAKE_MCP_PORT}/mcp/{name}")
}

/// What the script says about the private key and about `/opt/probe-writable` under Landlock, and
/// the question its factory tool call asks.
pub const LANDLOCK_KEY_DENIED: &str = "tls.key: EACCES";
pub const LANDLOCK_WRITE_DENIED: &str = "probe-writable: EACCES";
pub const LANDLOCK_QUESTION: &str = "Landlock probe finished?";

/// Project whose fake agent completes the task in its first run and only reads feedback in the
/// next (forge webhooks); tasks are `WH-<n>`.
pub const WEBHOOK_PROJECT_KEY: &str = "WH";
pub const WEBHOOK_PROJECT_NAME: &str = "Webhooks";

/// The webhook secret of the `forgejo` plugin and of the repository webhook (`webhook_secret` of
/// `deploy/e2e/e2e-local.sh`, which keeps a copy for the Secret `forge-webhooks`).
pub const WEBHOOK_SECRET: &str = "e2e-webhook-secret";

/// Project whose fake agent delegates (`create_task`, `send_message`) without any webhook; tasks
/// are `DG-<n>`.
pub const DELEGATION_PROJECT_KEY: &str = "DG";
pub const DELEGATION_PROJECT_NAME: &str = "Delegation";

/// Project of the chat scenario (`iter3-chats`): a chat that delegates, is archived while a task
/// runs and is unarchived; its chats are `CH-<n>-CHAT`, its tasks `CH-<n>`.
pub const CHAT_PROJECT_KEY: &str = "CH";
pub const CHAT_PROJECT_NAME: &str = "Chats";

/// What `chat.yaml` marks its chat and tasks with, the topic its chat sets, and what the chat says
/// when the implementation completed.
pub const CHAT_MARKER: &str = "[chat]";
pub const CHAT_IMPLEMENTATION: &str = "[chat-impl]";
pub const CHAT_REVIEW: &str = "[chat-review]";
pub const CHAT_FINISH: &str = "[chat-finish]";
pub const CHAT_TOPIC: &str = "Helm chart plan";
/// The title of the issue the chat asks for with `create_issue`.
pub const CHAT_ISSUE_TITLE: &str = "E2E chat issue";
/// The body of that issue, as `chat.yaml` stores it.
pub const CHAT_ISSUE_BODY: &str =
    "Filed from the e2e chat.\n\nSee [the docs](https://example.org/docs).";
pub const CHAT_IMPLEMENTATION_DONE: &str = "The implementation is in.";

/// Project whose fake agents build on each other's branches (`iter3-task-tree`, demo steps 1 and
/// 4); its `subtask_merge` is `parent-agent`; tasks are `TT-<n>`.
pub const TASK_TREE_PROJECT_KEY: &str = "TT";
pub const TASK_TREE_PROJECT_NAME: &str = "Task Tree";

/// What `task-tree.yaml` marks its tasks with, and the file and commit message of the
/// implementation the reviewer finds in its workspace.
pub const TASK_TREE_IMPLEMENTATION: &str = "[tt-impl]";
pub const TASK_TREE_REVIEW: &str = "[tt-review]";
pub const TASK_TREE_ITERATION_ONE: &str = "[tt-one]";
pub const TASK_TREE_ITERATION_TWO: &str = "[tt-two]";
pub const TASK_TREE_COMMIT: &str = "Add the implementation file";
pub const TASK_TREE_FILE: &str = "tt-implementation.txt";

/// What `task-tree.yaml` marks the tasks of the "Mark done" confirmation scenarios with: the
/// coordinator that waits with an open subtask, the subtask that waits, and the message that
/// completes the subtask.
pub const TASK_TREE_MARK_DONE_COORDINATOR: &str = "[tt-md-coord]";
pub const TASK_TREE_MARK_DONE_SUBTASK: &str = "[tt-md-sub]";
pub const TASK_TREE_MARK_DONE_SUBTASK_DONE: &str = "[tt-md-sub-done]";

/// Project of the read-only subtask scenarios (`read-only-subtasks`); tasks are `RO-<n>`.
pub const READ_ONLY_PROJECT_KEY: &str = "RO";
/// Not "Read-only": the name must not hold the text of the task page's marker.
pub const READ_ONLY_PROJECT_NAME: &str = "Inspection";

/// What `read-only.yaml` marks its tasks with, what the subtask's runs complete with, and the
/// comment it posts on the pull request of its base task.
pub const READ_ONLY_COORDINATOR: &str = "[ro-coord]";
pub const READ_ONLY_IMPLEMENTATION: &str = "[ro-impl]";
pub const READ_ONLY_SUBTASK: &str = "[ro-look]";
pub const READ_ONLY_FIRST_SUMMARY: &str = "First look done.";
pub const READ_ONLY_SECOND_SUMMARY: &str = "Second look done.";
pub const READ_ONLY_COMMENT: &str = "Two findings from the first look.";
/// The agent that reviews its own work (`[ro-owner]` in `read-only.yaml`): it creates the read-only
/// review with its own key as `base_task`, commits after that in the same turn and ends the turn;
/// woken by the review's end it commits a fix and asks for the next round in the same turn.
pub const READ_ONLY_OWNER: &str = "[ro-owner]";
/// The review of the own work, a read-only subtask based on the owner's own branch.
pub const READ_ONLY_OWN_REVIEW: &str = "[ro-own-review]";
/// The commit the owner makes after creating the review, and the fix of the second round; each
/// round's `git log --oneline -1` shows exactly one of them, so the transcript of the review
/// names the commit of the first round and the fix of the second once each.
pub const READ_ONLY_OWN_COMMIT: &str = "Add the own work file";
pub const READ_ONLY_OWN_FIX: &str = "Fix the own work";

/// Project whose fake agent works on existing branches (attached pull requests, rebase with
/// lease); tasks are `EB-<n>`. The prompt markers tell the two scenarios apart.
pub const EXISTING_BRANCH_PROJECT_KEY: &str = "EB";
pub const EXISTING_BRANCH_PROJECT_NAME: &str = "Existing Branch";
pub const EXISTING_BRANCH_ATTACHED_MARKER: &str = "[attached]";
pub const EXISTING_BRANCH_REBASE_MARKER: &str = "[rebase]";
/// Prompt marker of the CI reads scenario of `existing-branch.yaml`; the script lists the open
/// pull requests whose head starts with [`CI_READS_BRANCH_PREFIX`].
pub const EXISTING_BRANCH_CI_MARKER: &str = "[ci]";
pub const CI_READS_BRANCH_PREFIX: &str = "renovate/e2e-ci-";
/// The summary the script completes the attached task with.
pub const EXISTING_BRANCH_SUMMARY: &str = "Bumped the dependency on the bot branch.";

/// Project of the lifecycle event test, which subscribes on it: a subscription on `DF` would hear
/// the tasks of every other test. Runs the demo script; tasks are `LC-<n>`.
pub const LIFECYCLE_PROJECT_KEY: &str = "LC";
pub const LIFECYCLE_PROJECT_NAME: &str = "Lifecycle";

/// Two projects for the egress rule editing tests, which put rules on them (the tests of the rules
/// page and the Egress tab) and run no task; keys `EG` and `EO`.
pub const EGRESS_PROJECT_KEY: &str = "EG";
pub const EGRESS_PROJECT_NAME: &str = "Egress Rules";
pub const EGRESS_OTHER_PROJECT_KEY: &str = "EO";
pub const EGRESS_OTHER_PROJECT_NAME: &str = "Egress Other";

/// Project of the Forgejo OAuth credential test, which gives it the credential it connected;
/// runs the demo script. Tasks are `OA-<n>`.
pub const OAUTH_PROJECT_KEY: &str = "OA";
pub const OAUTH_PROJECT_NAME: &str = "OAuth";

/// Project whose fake agents hand a result over as an artifact (demo step 5 of iteration 3);
/// tasks are `RS-<n>`.
pub const RESEARCH_PROJECT_KEY: &str = "RS";
pub const RESEARCH_PROJECT_NAME: &str = "Research";

/// Project of the agent memory scenario (`memory.yaml`); tasks are `ME-<n>`. It has a pinned
/// memory of a board member and two memories of an agent (project and persona scope), written by
/// the seed.
pub const MEMORY_PROJECT_KEY: &str = "ME";
pub const MEMORY_PROJECT_NAME: &str = "Memory";
/// The marker that makes the fake agent of project `ME` save the memory with the summary named by `[summary=<value>]`.
pub const MEMORY_MARKER: &str = "[memory]";
/// The heading the memory block of project `ME` starts with, which the fake agent looks for.
pub const MEMORY_BLOCK_HEADING: &str = "Memory of project ME";
/// What the fake agent says when its first prompt holds the memory block.
pub const MEMORY_BLOCK_SEEN: &str = "The memory block is in my first prompt.";
/// The seeded memories of project `ME`: summary and content of the pinned memory of a board
/// member, of the agent's project memory and of its persona memory.
pub const MEMORY_PINNED_SUMMARY: &str = "The Forgejo runner caches nothing between jobs";
pub const MEMORY_PINNED_CONTENT: &str = "A cold cargo build takes about 25 minutes.";
pub const MEMORY_PROJECT_SUMMARY: &str = "Release notes go to docs/content/releases";
pub const MEMORY_PERSONA_SUMMARY: &str = "Test foo is flaky under RBE, retry once";

/// Project whose fake agent keeps its first turn open until it is interrupted (`interrupt-turn`);
/// tasks are `IN-<n>`.
pub const INTERRUPT_PROJECT_KEY: &str = "IN";
pub const INTERRUPT_PROJECT_NAME: &str = "Interrupt";

/// What the first turn of the `IN` script says before it waits, and what the turn after the
/// interrupt says about its input.
pub const INTERRUPT_STARTED: &str = "Starting a long task.";
pub const INTERRUPT_NOTED: &str = "Noted the interruption.";
pub const INTERRUPT_SWITCHED: &str = "Switched to the other API.";

/// The prompt that starts the coordinator of project `RS`, and the marker of the prompt it creates
/// the researcher with (`research.yaml`).
pub const RESEARCH_COORDINATOR_PROMPT: &str = "[coordinator] Find out why the login loops.";
pub const RESEARCH_MARKER: &str = "[research]";

/// The artifact the researcher of project `RS` writes, and a line of it.
pub const RESEARCH_ARTIFACT: &str = "findings.md";
pub const RESEARCH_FINDING: &str = "The session cookie is dropped on the redirect.";

/// The file of `push-secret.yaml` with the token, and the line the token is on.
pub const SECRET_PATH: &str = "config.py";
pub const SECRET_LINE: u32 = 2;

/// The workflow `push-protected.yaml` adds.
pub const PROTECTED_PATH: &str = ".forgejo/workflows/ci.yml";

/// Display name of the persona that works on all projects.
pub const PERSONA_NAME: &str = "e2e";

/// Its handle.
pub const PERSONA_HANDLE: &str = "e2e";

/// Its commit email: the author and committer of every commit the agent makes. Commits the suite
/// creates on the forge for an agent to rebase use it too, or the Git proxy rejects the rewrite.
pub const PERSONA_EMAIL: &str = "e2e@example.org";

/// The model of the fake provider that the persona selects.
pub const PERSONA_MODEL: &str = "claude-sonnet-5-5";

/// The Mistral provider of the seed: a `bearer` provider of kind `mistral` at
/// `https://api.mistral.ai` with the persona model on Chat Completions. No test calls it: the
/// cluster has no route to api.mistral.ai, like the settings provider.
pub const MISTRAL_PROVIDER_NAME: &str = "Mistral";
pub const MISTRAL_PROVIDER_URL: &str = "https://api.mistral.ai";
/// The model of the Mistral provider that the mistral-vibe persona selects.
pub const MISTRAL_PERSONA_MODEL: &str = "mistral-large-4";

/// Display name of the mistral-vibe persona of the seed; its card in the persona list shows the
/// harness as "Mistral Vibe".
pub const MISTRAL_PERSONA_NAME: &str = "e2e-vibe";
/// Its handle; it sorts after `PERSONA_HANDLE`, so `list_personas` keeps the e2e persona first.
pub const MISTRAL_PERSONA_HANDLE: &str = "e2e-vibe";
/// Its commit email.
pub const MISTRAL_PERSONA_EMAIL: &str = "e2e-vibe@example.org";

/// The instance skill of the seed (`seed::ensure_skill`).
pub const SKILL_NAME: &str = "release-notes";

/// Forgejo owner and repository the projects are linked to.
pub const FORGE_OWNER: &str = "factory";
pub const FORGE_REPO: &str = "demo";

/// Second repository of the owner, only for project `EB`: its tests move `main` and merge, which
/// the other tests of `factory/demo` must not see (created by `just e2e-local`).
pub const FORGE_EXISTING_BRANCH_REPO: &str = "existing-branch";

/// A project of the image build tests with its own repository: a test commits the Containerfile
/// of its build to `main` and owns the builds of the project, so the tests share nothing. Each
/// starts on an explicit image, the test switches it to "Build from repository"; it runs the demo
/// script and its tasks are `<key>-<n>`.
#[derive(Debug, Clone, Copy)]
pub struct ImageBuildProject {
    pub key: &'static str,
    pub name: &'static str,
    /// The repository of the owner (created by `just e2e-local`).
    pub repository: &'static str,
}

/// The build succeeds and the project runs a task on the built image.
pub const IMAGE_BUILD_RUN_PROJECT: ImageBuildProject = ImageBuildProject {
    key: "IB",
    name: "Image Build",
    repository: "image-build",
};

/// The build fails, then a fixed Containerfile releases the waiting task.
pub const IMAGE_BUILD_FAILED_PROJECT: ImageBuildProject = ImageBuildProject {
    key: "IF",
    name: "Image Build Failed",
    repository: "image-build-failed",
};

/// The build is cancelled while it runs.
pub const IMAGE_BUILD_CANCEL_PROJECT: ImageBuildProject = ImageBuildProject {
    key: "IC",
    name: "Image Build Cancel",
    repository: "image-build-cancel",
};

/// The pages of the project and of its builds are checked at the width of a phone.
pub const IMAGE_BUILD_PHONE_PROJECT: ImageBuildProject = ImageBuildProject {
    key: "IW",
    name: "Image Build Phone",
    repository: "image-build-phone",
};

/// A finished build is seeded with a deleted log and image; its page shows the retention notes.
pub const IMAGE_BUILD_RETENTION_PROJECT: ImageBuildProject = ImageBuildProject {
    key: "IR",
    name: "Image Build Retention",
    repository: "image-build-retention",
};

/// The projects of the image build tests.
pub const IMAGE_BUILD_PROJECTS: [ImageBuildProject; 5] = [
    IMAGE_BUILD_RUN_PROJECT,
    IMAGE_BUILD_FAILED_PROJECT,
    IMAGE_BUILD_CANCEL_PROJECT,
    IMAGE_BUILD_PHONE_PROJECT,
    IMAGE_BUILD_RETENTION_PROJECT,
];

/// Third repository of the owner, only for the sidecar projects with file entries: its base
/// branch holds [`SIDECAR_CONFIG_PATH`], and a test changes it on a task branch.
pub const FORGE_SIDECAR_REPO: &str = "sidecar-files";
pub const SIDECAR_CONFIG_PATH: &str = "dev/sidecar.yaml";
pub const SIDECAR_CONFIG_BASE: &str = "version: base-branch\n";
/// Where the file entry of project `SF` mounts [`SIDECAR_CONFIG_PATH`].
pub const SIDECAR_CONFIG_MOUNT: &str = "/etc/sidecar/sidecar.yaml";

/// Projects of the sidecar tests; each has one sidecar, `tools`, seeded by `seed::sidecars`.
/// `SV`: the test sidecar with its MCP server and the shared directory.
pub const SIDECAR_PROJECT_KEY: &str = "SV";
/// `SI`: an image that does not exist.
pub const SIDECAR_WRONG_IMAGE_PROJECT_KEY: &str = "SI";
/// `SP`: the start probe asks a port nothing listens on.
pub const SIDECAR_WRONG_PORT_PROJECT_KEY: &str = "SP";
/// `SL`: the sidecar listens on loopback only.
pub const SIDECAR_LOOPBACK_PROJECT_KEY: &str = "SL";
/// `SX`: the entrypoint exits with code 1.
pub const SIDECAR_EXIT_PROJECT_KEY: &str = "SX";
/// `SF`: the sidecar mounts a file of the repository.
pub const SIDECAR_FILES_PROJECT_KEY: &str = "SF";
/// `SM`: the file entry names a path the base branch does not have.
pub const SIDECAR_MISSING_FILE_PROJECT_KEY: &str = "SM";
pub const SIDECAR_MISSING_PATH: &str = "dev/missing.yaml";
pub const SIDECAR_NAME: &str = "tools";
/// The image of the "Wrong image" project: no registry has it.
pub const SIDECAR_WRONG_IMAGE: &str = "ghcr.io/prskr/dark-factory/no-such-image:e2e";
pub const SIDECAR_MCP_PORT: u16 = 8931;
pub const SIDECAR_TCP_PORT: u16 = 5432;
pub const SIDECAR_SCRATCH_PATH: &str = "/var/factory/scratch";
pub const SIDECAR_SCRIPT: &str = "/opt/harness/scripts/sidecar.yaml";
/// Public host a test allows project `SV`, and one no rule allows.
pub const SIDECAR_ALLOWED_HOST: &str = "pypi.org";
pub const SIDECAR_DENIED_HOST: &str = "sidecar-denied.example.org";
/// The host the agent of project `SV` asks for through the proxy, so that the egress log of its
/// run holds an entry next to which a `localhost` one would show.
pub const SIDECAR_LOGGED_HOST: &str = "agent-denied.example.org";

/// The repositories of the suite, created by `setup forgejo`.
pub const FORGE_REPOSITORIES: [&str; 8] = [
    FORGE_REPO,
    FORGE_EXISTING_BRANCH_REPO,
    FORGE_SIDECAR_REPO,
    IMAGE_BUILD_RUN_PROJECT.repository,
    IMAGE_BUILD_FAILED_PROJECT.repository,
    IMAGE_BUILD_CANCEL_PROJECT.repository,
    IMAGE_BUILD_PHONE_PROJECT.repository,
    IMAGE_BUILD_RETENTION_PROJECT.repository,
];

/// The build namespace of the cluster (`deploy/e2e/build-namespace.yaml`), the push Secret in it
/// (`setup secrets`), and the registry prefix of the instance (`deploy/values-e2e.yaml`). No
/// registry answers there: the fake pusher of `deploy/e2e/fake-build.sh` pushes nothing, and
/// `just e2e-local` names the preloaded test project image by digest under the prefix.
pub const IMAGE_BUILD_NAMESPACE: &str = "dark-factory-builds";
pub const IMAGE_BUILD_PUSH_SECRET: &str = "df-push";
pub const IMAGE_BUILD_REGISTRY_PREFIX: &str = "registry.e2e.test/df";

/// What the build context of the test holds: the Containerfile, and the word that makes the fake
/// builder fail.
pub const IMAGE_BUILD_CONTAINERFILE: &str = ".dark-factory/Containerfile";
pub const IMAGE_BUILD_FAIL_WORD: &str = "FAIL";

/// Passwords of the bot (the owner of the repositories) and the reviewer; `setup forgejo` creates
/// the users with them and authenticates with them to create their tokens (throwaway cluster).
pub const FORGE_OWNER_PASSWORD: &str = "e2e-factory-password";
pub const FORGE_REVIEWER_PASSWORD: &str = "e2e-reviewer-password";

/// Name of the access token `setup forgejo` creates for each user (and replaces on every run).
pub const FORGE_TOKEN_NAME: &str = "e2e";

/// The name of the OAuth applications of the bot that the Forgejo OAuth tests register (with
/// [`World::unique`](crate::fixture::World::unique)); the client secret of each is a Secret named
/// from [`OAUTH_SECRET_NAME`], key `secret`, in the release namespace.
pub const OAUTH_APP_NAME: &str = "dark-factory-e2e";
pub const OAUTH_SECRET_NAME: &str = "forgejo-oauth";

/// The issue of `factory/demo` that the demo tasks link to (number [`FORGE_ISSUE_NUMBER`]).
pub const FORGE_ISSUE_TITLE: &str = "Add a greeting";
pub const FORGE_ISSUE_BODY: &str = "Linked from the demo tasks.";

/// Content of the file [`HIDDEN_PATH`] in `factory/demo`.
pub const HIDDEN_CONTENT: &str = "secret\n";

/// Second Forgejo user with write access to the repository (created by `just e2e-local`).
pub const FORGE_REVIEWER: &str = "reviewer";

/// Issue of the repository that tasks link to (created by `just e2e-local`).
pub const FORGE_ISSUE_NUMBER: u64 = 1;

/// Forgejo as sandboxes and the control plane address it: the Service in the `forgejo` namespace.
pub const FORGE_NAMESPACE: &str = "forgejo";
pub const FORGE_SERVICE: &str = "forgejo-http";
pub const FORGE_PORT: u16 = 3000;

pub const BASE_BRANCH: &str = "main";

/// Credential reference for the Forgejo bot token (Secret `forgejo-token`, key `token`).
pub const CREDENTIAL_NAME: &str = "forgejo-bot";
pub const CREDENTIAL_SECRET: &str = "forgejo-token";
pub const CREDENTIAL_KEY: &str = "token";

/// The model provider of the persona: the fake Anthropic upstream in the `fake-upstream`
/// namespace (plain HTTP, the cluster allows it like for Forgejo), and the credential reference
/// the gateway sends to it (Secret `fake-llm-key`, key `key`).
pub const MODEL_PROVIDER_NAME: &str = "Fake Anthropic";
/// A second provider no persona uses, for the tests of the settings page: the provider form
/// requires HTTPS upstream URLs, so a save works only on a provider that has one. Never called.
pub const SETTINGS_PROVIDER_NAME: &str = "Settings Anthropic";
pub const SETTINGS_PROVIDER_URL: &str = "https://anthropic.example.org";
pub const MODEL_CREDENTIAL_NAME: &str = "fake-llm";
pub const MODEL_CREDENTIAL_SECRET: &str = "fake-llm-key";
pub const MODEL_CREDENTIAL_KEY: &str = "key";
pub const FAKE_UPSTREAM_NAMESPACE: &str = "fake-upstream";
pub const FAKE_UPSTREAM_SERVICE: &str = "fake-anthropic";
pub const FAKE_UPSTREAM_PORT: u16 = 8080;
/// The key the fake upstream expects, and the placeholder the sandbox must never get.
pub const MODEL_API_KEY: &str = "e2e-model-api-key";

/// The fake upstream holds a request for a model with this prefix until the next such request
/// arrives (`fake-acp-agent`, `upstream.rs`, `SLOW_MODEL_PREFIX`: a binary crate, so the constant
/// is repeated here).
pub const SLOW_MODEL_PREFIX: &str = "slow-";

/// Base URL of the fake upstream as the gateway addresses it.
pub fn fake_upstream_url() -> String {
    format!("http://{FAKE_UPSTREAM_SERVICE}.{FAKE_UPSTREAM_NAMESPACE}.svc:{FAKE_UPSTREAM_PORT}")
}

/// Test project image (`//deploy:test_project_image`, loaded into the kind node).
pub const PROJECT_IMAGE: &str = "ghcr.io/prskr/dark-factory/test-project:e2e";

/// Fake agent in the project image and the scripts it plays.
pub const FAKE_AGENT: &str = "/opt/harness/bin/fake-acp-agent";
pub const DEMO_SCRIPT: &str = "/opt/harness/scripts/demo.yaml";
pub const RATE_LIMIT_SCRIPT: &str = "/opt/harness/scripts/rate-limit.yaml";
pub const RATE_LIMIT_SHORT_SCRIPT: &str = "/opt/harness/scripts/rate-limit-short.yaml";
pub const NETWORK_SCRIPT: &str = "/opt/harness/scripts/network-access.yaml";
pub const SECRET_SCRIPT: &str = "/opt/harness/scripts/push-secret.yaml";
pub const PROTECTED_SCRIPT: &str = "/opt/harness/scripts/push-protected.yaml";
pub const UNSIGNED_SCRIPT: &str = "/opt/harness/scripts/push-unsigned.yaml";
pub const HIDDEN_SCRIPT: &str = "/opt/harness/scripts/push-hidden.yaml";
pub const WEBHOOK_SCRIPT: &str = "/opt/harness/scripts/webhook.yaml";
pub const EXISTING_BRANCH_SCRIPT: &str = "/opt/harness/scripts/existing-branch.yaml";
pub const CHAT_SCRIPT: &str = "/opt/harness/scripts/chat.yaml";
pub const DELEGATION_SCRIPT: &str = "/opt/harness/scripts/delegation.yaml";
pub const RESEARCH_SCRIPT: &str = "/opt/harness/scripts/research.yaml";
pub const READ_ONLY_SCRIPT: &str = "/opt/harness/scripts/read-only.yaml";
pub const TASK_TREE_SCRIPT: &str = "/opt/harness/scripts/task-tree.yaml";
pub const INTERRUPT_SCRIPT: &str = "/opt/harness/scripts/interrupt.yaml";
pub const LANDLOCK_SCRIPT: &str = "/opt/harness/scripts/landlock.yaml";
pub const MCP_SCRIPT: &str = "/opt/harness/scripts/mcp.yaml";
pub const MEMORY_SCRIPT: &str = "/opt/harness/scripts/memory.yaml";

/// The domain of the suite's Forgejo (its `DOMAIN` setting): the namespace of a key verification.
pub fn forgejo_domain() -> String {
    format!("{FORGE_SERVICE}.{FORGE_NAMESPACE}.svc")
}

/// Forgejo's web UI as the browser in the cluster addresses it.
pub fn forgejo_web_url() -> String {
    format!("http://{}:{FORGE_PORT}", forgejo_domain())
}

/// Repository URL of the projects: `factory/demo`.
pub fn repo_url() -> String {
    repo_url_of(FORGE_REPO)
}

/// URL of repository `repository` of the owner, as the control plane addresses it.
pub fn repo_url_of(repository: &str) -> String {
    format!("http://{FORGE_SERVICE}.{FORGE_NAMESPACE}.svc:{FORGE_PORT}/{FORGE_OWNER}/{repository}")
}

/// The GitHub token `push-secret.yaml` commits (rule `betterleaks.github-pat`). Assembled from
/// parts like the script does, so no source file holds a string that secret scanners match.
pub fn test_token() -> String {
    format!("{}_{}", "ghp", "E2eTestOnlyNotARealToken000000000000")
}

/// Command that starts the fake agent with `script`.
pub fn adapter_command(script: &str) -> Vec<String> {
    [FAKE_AGENT, "--script", script].map(str::to_owned).to_vec()
}
