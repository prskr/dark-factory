//! Everything derived from database rows for a run that goes on the wire: `Assign` and the
//! prompts to deliver (design D1, D5, D8). The loaded run context is `df_orchestrator::run_context`.

use std::sync::LazyLock;

use df_core::harness::{
    self, ConfigDelivery, ConfigDocument, ConfigInput, HarnessProfile, INFERENCE_PATH,
    PLACEHOLDER_KEY,
};
use df_core::mcp::MCP_PATH;
use df_core::model_provider::{ProviderKind, ProviderModel};
use df_core::run_transition::RunEnd;
use df_core::sidecar::SidecarSpec;
use df_core::skill::{
    BASICS_SKILL, DARK_FACTORY_VERSION, MAX_RUN_SKILLS_BYTES, SkillScope, always_builtin_skills,
    builtin_skill, split_frontmatter,
};
use df_core::{
    ContinuationSummary, Principal, ProjectId, RewritePolicy, RunOutcome, TaskId, TaskStatus,
};
use df_db::mcp_servers::project_mcp_server_ids;
use df_db::memories::ensure_run_memory_context;
use df_db::model_providers::ModelProviderRecord;
use df_db::push_checks::push_policy;
use df_db::runs::{previous_harness_session_id, run_sidecars};
use df_db::skills::{RunSkill, RunSkills, snapshot_run_skills};
use df_db::task_session_states::for_assign;
use df_db::{TaskMessageRow, claim_held_back_messages, list_undelivered_messages};
use df_orchestrator::OrchestratorError;
use df_orchestrator::run_context::RunContext;
use df_orchestrator::runs::finish_run;
use df_proto::agent::v1::{
    AcpHarness, Assign, Budgets, CommitIdentity, Continuation, Harness, HarnessFile, Prompt,
    RewritePolicy as RewritePolicyProto, SidecarMcpServer, Skill as SkillProto,
    SkillFile as SkillFileProto, TaskRef, ToolAnnotations, ToolDescriptor, Workspace,
    harness as harness_kind,
};
use df_proto::pbjson_types::Duration;
use df_proto::time::to_proto;
use df_proto::transcript::v1 as transcript;
use df_sandbox_contract::LandlockMode;
use df_sandbox_contract::paths::{
    INSTANCE_CA_PATH, SANDBOX_HOME_DIR, SANDBOX_REPO_DIR, SANDBOX_SHARED_DIR,
};
use serde::Deserialize;
use sqlx::PgPool;

use crate::error::ChannelError;
use crate::{ChannelContext, GitProxy};

const FACTORY_TOOLS_JSON: &str = include_str!("../../../contract/mcp/factory-tools.v2.json");

const MIB: usize = 1024 * 1024;

#[derive(Deserialize)]
struct ToolsFile {
    tools: Vec<ToolEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolEntry {
    name: String,
    title: String,
    description: String,
    input_schema: serde_json::Value,
    #[serde(default)]
    output_schema: Option<serde_json::Value>,
    #[serde(default)]
    annotations: AnnotationsEntry,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AnnotationsEntry {
    #[serde(default)]
    read_only_hint: bool,
    #[serde(default)]
    destructive_hint: bool,
    #[serde(default)]
    idempotent_hint: bool,
    #[serde(default)]
    open_world_hint: bool,
}

static TOOL_ENTRIES: LazyLock<ToolsFile> = LazyLock::new(|| {
    serde_json::from_str(FACTORY_TOOLS_JSON).expect("embedded factory-tools.v2.json is valid")
});

/// JSON Schema of the arguments of every factory tool, by name.
pub(crate) fn tool_input_schemas()
-> impl Iterator<Item = (&'static str, &'static serde_json::Value)> {
    TOOL_ENTRIES
        .tools
        .iter()
        .map(|t| (t.name.as_str(), &t.input_schema))
}

/// What every chat run is told after the persona's system prompt, up to the sentence about what
/// outlives the chat.
const CHAT_HEAD: &str = "\
## Chat

You are in a chat with a board member, who reads your replies as they come. \
The checkout of the repository is read-only and reset to the base branch at the start of every run: \
anything you change in it is gone with the run, and pushes are rejected. \
Work that needs a branch or a pull request goes into tasks: create them with `create_task` for a persona \
(its handle, from `list_personas`), and follow up with `send_message`.";

/// What outlives the chat; the memory clause only for a run that has the memory tools.
const OUTLIVE: &str = "Results that should outlive the chat belong in artifacts or tasks";
const OUTLIVE_MEMORY_CLAUSE: &str = ", and what later runs need belongs in memory (`remember`)";

/// The rest of the chat instructions, after the sentence about what outlives the chat.
const CHAT_TAIL: &str = "\
Set a short topic for the chat with `set_task_title` in your first reply. \
Ask a choice, or a decision the board member should see in the inbox, with `ask_question`; answer conversation in plain replies. \
A question from a subtask you created arrives as a message: answer it with `answer_question` when the decision is yours, otherwise ask the board member and relay the answer. \
A chat is never completed: there is no `complete_task`, you just answer and wait for the next message. \
These chat instructions take precedence over `dark-factory-basics`: its sections about branches, commits, pushes, \
pull requests and `complete_task` do not apply in a chat.";

/// The chat instructions of a run: without the memory clause when memory was off for the project at
/// the run's first `Assign`, so they never name a tool the run does not have.
pub fn chat_instructions(memory_on: bool) -> String {
    let memory_clause = if memory_on { OUTLIVE_MEMORY_CLAUSE } else { "" };
    format!("{CHAT_HEAD} {OUTLIVE}{memory_clause}. {CHAT_TAIL}")
}

/// The base task of a read-only subtask as its instructions state it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BaseState {
    /// Not Done, failed or cancelled.
    Active,
    /// Done through a merged pull request.
    Merged,
    /// Marked Done, its pull request not merged.
    DoneNotMerged,
    Cancelled,
    Failed,
}

/// What the instructions of a read-only subtask name.
#[derive(Debug, Clone, Copy)]
struct ReadOnlyCheckout<'a> {
    /// The branch the workspace checks out (`Workspace.base_branch`).
    checked_out: &'a str,
    /// The branch the checkout is compared against (`Workspace.diff_base_branch`).
    diff_base: &'a str,
    base_key: &'a df_core::TaskKey,
    base_state: BaseState,
}

impl<'a> ReadOnlyCheckout<'a> {
    /// What `rc` of a read-only subtask checks out; `None` for any other run.
    fn of(rc: &'a RunContext) -> Option<Self> {
        let base = rc
            .base_task
            .as_ref()
            .filter(|_| rc.is_read_only_subtask())?;
        let base_state = match (base.status, base.pr_merged) {
            (TaskStatus::Completed, true) => BaseState::Merged,
            (TaskStatus::Completed, false) => BaseState::DoneNotMerged,
            (TaskStatus::Cancelled, _) => BaseState::Cancelled,
            (TaskStatus::Failed, _) => BaseState::Failed,
            _ => BaseState::Active,
        };
        Some(Self {
            checked_out: rc.base_branch(),
            diff_base: rc.diff_base_branch(),
            base_key: &base.key,
            base_state,
        })
    }
}

/// What a read-only subtask is told after the persona's system prompt: facts about its checkout,
/// not a purpose (`run-orchestration` "Read-only subtask instructions").
fn read_only_subtask_instructions(checkout: &ReadOnlyCheckout<'_>) -> String {
    let ReadOnlyCheckout {
        checked_out,
        diff_base,
        base_key,
        base_state,
    } = *checkout;
    let state = match base_state {
        BaseState::Active => String::new(),
        BaseState::Merged => format!(
            "`{base_key}` is done and its pull request was merged: the checkout is the code it was merged into. "
        ),
        BaseState::DoneNotMerged => format!(
            "`{base_key}` is done and its pull request was not merged: the checkout is its branch. "
        ),
        BaseState::Cancelled => format!("`{base_key}` is cancelled. "),
        BaseState::Failed => format!("`{base_key}` failed. "),
    };
    format!(
        "\
## Read-only subtask

You work on `{base_key}`, the base task of this subtask. Your checkout is a detached, read-only copy of `{checked_out}` at the start of this run: pushes are rejected and anything you change is gone when the run ends. \
The changes of `{base_key}` are `git diff origin/{diff_base}...HEAD`; the history of both branches is local, file contents are fetched on demand. {state}\
A later message in the same run does not refresh the checkout: run `git fetch origin` and `git checkout --detach origin/{checked_out}` first. \
Report your results as comments on the pull request of `{base_key}` (`comment_on_pull_request`), as artifacts (`write_artifact`) and in the summary of `complete_task`. \
Report the changes the base task needs, don't make them: your parent decides who makes them. \
If your prompt asks you to check changes and there are none, say so in the summary and complete. \
For any other work, few or no commits ahead of `{diff_base}` are no reason to stop. \
Report a change of `{base_key}` that your prompt needs and the checkout lacks."
    )
}

/// The tools only a run that started with memory on is offered and may call.
pub const MEMORY_TOOLS: &[&str] = &["remember", "recall", "forget"];

/// The tools a chat run is offered. A call to any other tool is rejected.
pub const CHAT_TOOLS: &[&str] = &[
    "set_task_title",
    "report_progress",
    "create_task",
    "list_personas",
    "send_message",
    "cancel_subtask",
    "ask_question",
    "answer_question",
    "request_approval",
    "write_artifact",
    "list_artifacts",
    "read_artifact",
    "list_issues",
    "create_issue",
    "search_history",
    "remember",
    "recall",
    "forget",
    "run_job",
    "cancel_job",
];

/// Tools offered and accepted only in a chat. Removed, with the two checks that read it
/// (`tool_descriptors_for` and `tools::try_execute`), when per-persona tool permissions land.
pub const CHAT_ONLY_TOOLS: &[&str] = &["list_issues", "create_issue"];

/// Tools a read-only subtask is not offered: the pull request belongs to its base task, which a
/// read-only subtask is never the base task of (`factory-tools` "Tools of a read-only subtask").
pub const READ_ONLY_EXCLUDED_TOOLS: &[&str] = &["update_pull_request", "merge_subtask_pr"];

/// Which tools a run is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSet {
    /// [`CHAT_TOOLS`].
    Chat,
    /// The tools of a task run except [`READ_ONLY_EXCLUDED_TOOLS`].
    ReadOnlySubtask,
    /// All tools but [`CHAT_ONLY_TOOLS`].
    Task,
}

impl ToolSet {
    /// The set of a run of a task of `kind` whose workspace is or is not read-only.
    pub const fn of(kind: df_core::TaskKind, read_only_workspace: bool) -> Self {
        if kind.is_read_only_subtask(read_only_workspace) {
            return Self::ReadOnlySubtask;
        }
        match kind {
            df_core::TaskKind::Chat => Self::Chat,
            df_core::TaskKind::Task => Self::Task,
        }
    }

    /// The set of the run `rc`.
    pub fn of_run(rc: &RunContext) -> Self {
        Self::of(rc.kind(), rc.read_only_workspace())
    }

    /// Whether `tool` is offered, not looking at the memory gate.
    pub fn offers(self, tool: &str) -> bool {
        self.refusal(tool).is_none()
    }

    /// Why `tool` is not available in a run of this set; `None` if it is offered. The tool list of
    /// `Assign` and the refusal of a call derive from this one rule.
    pub fn refusal(self, tool: &str) -> Option<String> {
        match self {
            Self::Chat if !CHAT_TOOLS.contains(&tool) => {
                Some(format!("`{tool}` is not available in a chat"))
            }
            Self::Task | Self::ReadOnlySubtask if CHAT_ONLY_TOOLS.contains(&tool) => {
                Some(format!("`{tool}` is only available in a chat"))
            }
            Self::ReadOnlySubtask if READ_ONLY_EXCLUDED_TOOLS.contains(&tool) => {
                Some(format!("`{tool}` is not available in a read-only subtask"))
            }
            Self::Chat | Self::Task | Self::ReadOnlySubtask => None,
        }
    }
}

/// The factory tools v2 as sent in `Assign.tools`.
pub fn tool_descriptors() -> Vec<ToolDescriptor> {
    tool_descriptors_where(|_| true)
}

/// The tools of a run: the tools of its [`ToolSet`]; the [`MEMORY_TOOLS`] only if memory was on
/// for the project at the run's first `Assign`.
fn tool_descriptors_for(set: ToolSet, memory_on: bool) -> Vec<ToolDescriptor> {
    tool_descriptors_where(|name| (memory_on || !MEMORY_TOOLS.contains(&name)) && set.offers(name))
}

fn tool_descriptors_where(offered: impl Fn(&str) -> bool) -> Vec<ToolDescriptor> {
    TOOL_ENTRIES
        .tools
        .iter()
        .filter(|t| offered(&t.name))
        .map(|t| ToolDescriptor {
            name: t.name.clone(),
            title: t.title.clone(),
            description: t.description.clone(),
            input_schema_json: t.input_schema.to_string(),
            output_schema_json: t.output_schema.as_ref().map(ToString::to_string),
            annotations: Some(ToolAnnotations {
                read_only: t.annotations.read_only_hint,
                destructive: t.annotations.destructive_hint,
                idempotent: t.annotations.idempotent_hint,
                open_world: t.annotations.open_world_hint,
            }),
        })
        .collect()
}

/// Builds `Assign` for the run; identical for every call for the same run.
pub async fn build_assign(ctx: &ChannelContext, rc: &RunContext) -> Result<Assign, ChannelError> {
    let config = &ctx.config;
    let harness_name = rc.persona.harness.as_str();
    let (profile, defaults) = harness::profile(harness_name)
        .zip(config.harness.adapter_command(harness_name))
        .ok_or_else(|| OrchestratorError::InvalidData(format!("unknown harness {harness_name}")))?;
    let (provider, model) = persona_model(ctx, rc).await?;
    harness::check_compatible(harness_name, model.wire_api, provider.input.scheme).map_err(
        |error| {
            OrchestratorError::InvalidData(format!("persona {}: {error}", rc.persona.display_name))
        },
    )?;
    let command = rc.project.adapter_command(defaults);
    let mut env: std::collections::HashMap<String, String> = config
        .harness
        .env(harness_name)
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let hidden_paths = push_policy(&ctx.pool, rc.project.id.as_uuid())
        .await?
        .hidden_globs;
    let base_url = inference_base_url(&ctx.config.git_proxy);
    env.extend(inference_env(profile, &provider, &model, &base_url));
    let has_mcp_servers = !project_mcp_server_ids(&ctx.pool, rc.project.id.as_uuid())
        .await?
        .is_empty();
    let skills = run_skills(ctx, rc).await?;
    let memory = ensure_run_memory_context(&ctx.pool, rc.run.id).await?;
    let read_only = rc.read_only_workspace();
    // The snapshot the run's pod was built from, not the project's current list.
    let sidecars = run_sidecars(&ctx.pool, rc.run.id).await?.sidecars;
    if rc.project.mounts_harness() {
        // Paths into the harness image: absent with the project's own adapter.
        env.extend(
            profile
                .mounted_vars
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string())),
        );
    }
    Ok(Assign {
        run_id: rc.run.id.to_string(),
        task: Some(TaskRef {
            task_id: rc.task.id.to_string(),
            task_key: rc.task.key.to_string(),
            project_key: rc.project.key.clone(),
            title: rc.task.title.clone(),
        }),
        workspace: Some(workspace_of(ctx, rc, hidden_paths.clone())),
        harness: Some(Harness {
            kind: Some(harness_kind::Kind::Acp(AcpHarness {
                command,
                env,
                model: Some(rc.persona.model.clone()),
                files: harness_files(
                    ctx,
                    rc,
                    profile,
                    &hidden_paths,
                    &skills,
                    memory.memory_on,
                    config_file(profile, &base_url, &model, provider.input.kind),
                    &sidecars,
                ),
                mcp_endpoint: if has_mcp_servers {
                    mcp_endpoint_url(&config.git_proxy)
                } else {
                    String::new()
                },
                skills_dir: profile.skills_dir.unwrap_or_default().to_string(),
                repository_skill_dirs: strings(profile.repository_skill_dirs),
                skills: proto_skills(profile, &skills),
                other_home_skill_dirs: strings(profile.other_home_skill_dirs),
                // A writable workspace keeps the files on its volume.
                session_state_dirs: if read_only {
                    strings(profile.session_state)
                } else {
                    Vec::new()
                },
                sidecar_mcp_servers: sidecar_mcp_servers(&sidecars),
            })),
        }),
        tools: tool_descriptors_for(ToolSet::of_run(rc), memory.memory_on),
        budgets: Some(Budgets {
            max_wall_clock: Some(Duration {
                seconds: i64::try_from(ctx.orch.config.runs.max_wall_clock_seconds)
                    .unwrap_or(i64::MAX),
                nanos: 0,
            }),
            max_turns: None,
        }),
        continuation: continuation(ctx, rc).await?,
        memory_context: memory.block,
    })
}

/// The workspace of the run. A read-only workspace has no task branch and no WIP branch (a chat has
/// no branch either): nothing is pushed.
fn workspace_of(ctx: &ChannelContext, rc: &RunContext, hidden_paths: Vec<String>) -> Workspace {
    let read_only = rc.read_only_workspace();
    Workspace {
        repo_url: proxy_repo_url(&ctx.config.git_proxy, &rc.task.key.to_string()),
        base_branch: rc.base_branch().to_owned(),
        task_branch: if read_only {
            String::new()
        } else {
            rc.task_branch().to_owned()
        },
        wip_branch: rc.wip_branch().filter(|_| !read_only).unwrap_or_default(),
        read_only,
        commit_identity: Some(CommitIdentity {
            name: rc.run.commit_identity.name.clone(),
            email: rc.run.commit_identity.email.clone(),
        }),
        git_hooks: Vec::new(),
        git_config: Vec::new(),
        hidden_paths,
        rewrite_policy: match rc.project.rewrite_policy {
            RewritePolicy::Never => RewritePolicyProto::Never,
            RewritePolicy::WithLease => RewritePolicyProto::WithLease,
        }
        .into(),
        existing_branch: rc.task.on_existing_branch(),
        signing_public_key: rc.persona.signing_public_key.clone().unwrap_or_default(),
        diff_base_branch: rc.diff_base_branch().to_owned(),
    }
}

/// The skills of the run: the snapshot of its first `Assign`, or, for the first one, the built-in
/// skills that apply to every run plus the instance skills of the persona and the project, stored
/// as the snapshot (design D2). Skills over [`MAX_RUN_SKILLS_BYTES`] end the run (design D1).
async fn run_skills(ctx: &ChannelContext, rc: &RunContext) -> Result<Vec<RunSkill>, ChannelError> {
    let builtins = always_builtin_skills()
        .map(|builtin| RunSkill::of(&builtin.skill, DARK_FACTORY_VERSION))
        .collect();
    let outcome = snapshot_run_skills(
        &ctx.pool,
        rc.run.id,
        rc.persona.id.as_uuid(),
        rc.project.id.as_uuid(),
        builtins,
        MAX_RUN_SKILLS_BYTES,
    )
    .await?;
    match outcome {
        RunSkills::Snapshot(skills) => Ok(skills),
        RunSkills::OverLimit { bytes } => {
            let reason = format!(
                "The skills of this run need {} MiB, over the limit of {} MiB. Remove skills \
                 from the persona or the project.",
                bytes.div_ceil(MIB),
                MAX_RUN_SKILLS_BYTES / MIB
            );
            Err(fail_run(ctx, rc, reason).await)
        }
    }
}

/// Ends the run `FAILED` with `reason` and returns the error that closes the stream. The runtime
/// would reconnect forever on an internal error, so the run ends here.
async fn fail_run(ctx: &ChannelContext, rc: &RunContext, reason: String) -> ChannelError {
    let end = RunEnd::failure(rc.run.id, RunOutcome::Failed, reason.clone());
    match finish_run(&ctx.orch, &end).await {
        Ok(_) => ChannelError::RunFailed(reason),
        Err(error) => error.into(),
    }
}

fn strings(paths: &[&str]) -> Vec<String> {
    paths.iter().map(ToString::to_string).collect()
}

/// The skills as `Assign` carries them. A harness without a skill directory gets them without
/// files: the runtime only names them in a notice.
fn proto_skills(profile: &HarnessProfile, skills: &[RunSkill]) -> Vec<SkillProto> {
    skills
        .iter()
        .map(|skill| SkillProto {
            name: skill.name.clone(),
            version: skill.version.clone(),
            files: if profile.skills_dir.is_some() {
                skill
                    .files
                    .iter()
                    .map(|file| SkillFileProto {
                        path: file.path.clone(),
                        content: file.content.clone(),
                        executable: file.executable,
                    })
                    .collect()
            } else {
                Vec::new()
            },
        })
        .collect()
}

/// The "Skills" section of the system prompt (design D9). With a skill directory it points to
/// `dark-factory-basics`, which the harness loads on demand. Without one, the harness cannot load
/// skills: the text of every skill that applies to every run goes into the prompt instead.
fn skills_section(profile: &HarnessProfile, skills: &[RunSkill]) -> Option<String> {
    if let Some(dir) = profile.skills_dir {
        return skills
            .iter()
            .any(|skill| skill.name == BASICS_SKILL)
            .then(|| {
                format!(
                    "## Skills\n\nLoad the skill `{BASICS_SKILL}` before your first action and \
                     follow it. The skill directory `~/{dir}` is managed by Dark Factory; changes \
                     to it are discarded."
                )
            });
    }
    let sections: Vec<String> = skills
        .iter()
        .filter(|skill| builtin_skill(&skill.name).is_some_and(|b| b.scope == SkillScope::Always))
        .filter_map(|skill| {
            let rendered = &skill.files.first()?.content;
            let body = split_frontmatter(rendered).map_or(rendered.as_str(), |(_, b)| b);
            Some(format!("## Skill: {}\n\n{}", skill.name, body.trim()))
        })
        .collect();
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

/// The files below `HOME` of the harness: the system prompt at the profile's path (persona
/// prompt, skills section, chat instructions), for Claude Code the configured `settings.json`,
/// the configuration document when a file carries it, and the profile's fixed files.
#[expect(
    clippy::too_many_arguments,
    reason = "each input is one part of the run's harness files, resolved by `assign`"
)]
fn harness_files(
    ctx: &ChannelContext,
    rc: &RunContext,
    profile: &HarnessProfile,
    hidden_paths: &[String],
    skills: &[RunSkill],
    memory_on: bool,
    document: Option<(&'static str, String)>,
    sidecars: &[SidecarSpec],
) -> Vec<HarnessFile> {
    let mut files = Vec::new();
    let persona_prompt = [
        Some(rc.persona.system_prompt.clone()),
        skills_section(profile, skills),
        rc.is_chat().then(|| chat_instructions(memory_on)),
        ReadOnlyCheckout::of(rc).map(|checkout| read_only_subtask_instructions(&checkout)),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");
    let prompt = system_prompt(&persona_prompt, hidden_paths, ctx.config.landlock, sidecars);
    if !prompt.is_empty() {
        files.push(HarnessFile {
            path: profile.system_prompt_path.to_string(),
            content: prompt,
        });
    }
    let settings = ctx.config.harness.settings_json(profile.name);
    if let (Some(path), Some(content)) = (profile.settings_path, settings)
        && !content.is_empty()
    {
        files.push(HarnessFile {
            path: path.to_string(),
            content: content.to_string(),
        });
    }
    if let Some((path, content)) = document {
        files.push(HarnessFile {
            path: path.to_string(),
            content,
        });
    }
    for (path, content) in profile.fixed_files {
        files.push(HarnessFile {
            path: (*path).to_string(),
            content: (*content).to_string(),
        });
    }
    files
}

/// The persona's `prompt`, followed by the sandbox section: the hidden paths (hidden-paths design
/// D8), with Landlock enforced the writable directories (Landlock design D6), and the run's
/// sidecars. The sandbox pods always have the default layout, so the paths are fixed.
fn system_prompt(
    prompt: &str,
    hidden_paths: &[String],
    landlock: LandlockMode,
    sidecars: &[SidecarSpec],
) -> String {
    let mut section = Vec::new();
    if !hidden_paths.is_empty() {
        section.push(format!(
            "These repository paths are hidden from your workspace on purpose: {}. Do not \
             restore, check out or read them through Git (`git show`, `git checkout`, \
             `git sparse-checkout`); pushes changing them are rejected.",
            hidden_paths.join(", ")
        ));
    }
    if landlock == LandlockMode::Enforce {
        let shared = if sidecars.iter().any(|sidecar| sidecar.shared_dir) {
            format!(", {SANDBOX_SHARED_DIR} (shared with the sidecars)")
        } else {
            String::new()
        };
        section.push(format!(
            "Writable: {SANDBOX_REPO_DIR} (workspace), {SANDBOX_HOME_DIR} (your home), \
             /tmp{shared}. Everything else is read-only or inaccessible on purpose; don't try \
             to change permissions."
        ));
    }
    if !sidecars.is_empty() {
        section.push(sidecars_part(sidecars));
    }
    if section.is_empty() {
        return prompt.to_owned();
    }
    let separator = if prompt.is_empty() { "" } else { "\n\n" };
    format!(
        "{prompt}{separator}## Sandbox\n\n{}\n",
        section.join("\n\n")
    )
}

/// The MCP servers of the sidecars, in the order of the snapshot.
fn sidecar_mcp_servers(sidecars: &[SidecarSpec]) -> Vec<SidecarMcpServer> {
    sidecars
        .iter()
        .filter_map(|sidecar| {
            sidecar.mcp.as_ref().map(|mcp| SidecarMcpServer {
                name: sidecar.name.clone(),
                url: format!("http://localhost:{}{}", mcp.port, mcp.path),
            })
        })
        .collect()
}

/// The "Sidecars" part of the sandbox section (design D12): one entry per sidecar.
fn sidecars_part(sidecars: &[SidecarSpec]) -> String {
    let mut part = "Sidecar services run next to you in this pod. Reach them at localhost; their \
                    ports are taken."
        .to_string();
    for sidecar in sidecars {
        let mut facts = Vec::new();
        if !sidecar.ports.is_empty() {
            let ports: Vec<String> = sidecar.ports.iter().map(ToString::to_string).collect();
            facts.push(format!("ports {}.", ports.join(", ")));
        }
        // On one line, so the purpose can't break the list.
        let mut purpose = sidecar
            .purpose
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if sidecar.mcp.is_some() && !purpose.is_empty() && !purpose.ends_with(['.', '!', '?']) {
            purpose.push('.');
        }
        if !purpose.is_empty() {
            facts.push(purpose);
        }
        if sidecar.mcp.is_some() {
            facts.push(format!("MCP server \"{}\".", sidecar.name));
        }
        let colon = if facts.is_empty() { "" } else { ": " };
        part += &["\n- ", &sidecar.name, colon, &facts.join(" ")].concat();
        if sidecar.shared_dir {
            part += &["\n  Shared directory: ", SANDBOX_SHARED_DIR, "."].concat();
        }
    }
    part
}

/// The persona's model provider and the model it selects.
async fn persona_model(
    ctx: &ChannelContext,
    rc: &RunContext,
) -> Result<(ModelProviderRecord, ProviderModel), ChannelError> {
    let Some(provider) =
        df_db::model_providers::get_model_provider(&ctx.pool, rc.persona.model_provider_id).await?
    else {
        let reason = format!(
            "The model provider of persona {} is missing. Select another model for the persona.",
            rc.persona.display_name
        );
        return Err(fail_run(ctx, rc, reason).await);
    };
    let Some(model) = provider.model(&rc.persona.model).cloned() else {
        let reason = format!(
            "The model {} of persona {} is not a model of provider {}. Select another model for \
             the persona.",
            rc.persona.model, rc.persona.display_name, provider.input.name
        );
        return Err(fail_run(ctx, rc, reason).await);
    };
    Ok((provider, model))
}

/// The environment that points the persona's harness at the gateway's inference endpoint: the
/// base URL, the model and the placeholder API key when the harness reads them from variables,
/// the instance CA, the harness's fixed variables and a configuration document delivered as an
/// environment variable (design D1, D3). A document delivered as a file becomes a harness file
/// instead, see [`config_file`]. The wire API is the model's. No model credential is among it:
/// the gateway adds it.
fn inference_env(
    profile: &HarnessProfile,
    provider: &ModelProviderRecord,
    model: &ProviderModel,
    base_url: &str,
) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(var) = profile.base_url_var {
        env.push((var.to_string(), base_url.to_string()));
    }
    if let Some(var) = profile.model_var {
        env.push((var.to_string(), model.model_id.clone()));
    }
    if let Some(var) = profile.key_var_for(provider.input.scheme) {
        env.push((var.to_string(), PLACEHOLDER_KEY.to_string()));
    }
    env.extend(
        profile
            .ca_vars
            .iter()
            .map(|var| ((*var).to_string(), INSTANCE_CA_PATH.to_string())),
    );
    env.extend(
        profile
            .fixed_vars
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string())),
    );
    if let Some(document) = &profile.config
        && let ConfigDelivery::Env(var) = document.delivery
    {
        env.push((
            var.to_string(),
            render_config_document(document, base_url, model, provider.input.kind),
        ));
    }
    env
}

/// The profile's configuration document, rendered for the run's model, base URL and provider
/// kind. Both deliveries (the environment variable of [`inference_env`] and the harness file of
/// [`config_file`]) render the same document.
fn render_config_document(
    document: &ConfigDocument,
    base_url: &str,
    model: &ProviderModel,
    kind: ProviderKind,
) -> String {
    (document.render)(&ConfigInput {
        base_url,
        model_id: &model.model_id,
        wire_api: model.wire_api,
        limits: model.limits,
        provider_kind: kind,
    })
}

/// The configuration document of the profile as a harness file, when a file below `HOME` carries
/// it (Vibe's `.vibe/config.toml`); an environment document stays in [`inference_env`].
fn config_file(
    profile: &HarnessProfile,
    base_url: &str,
    model: &ProviderModel,
    kind: ProviderKind,
) -> Option<(&'static str, String)> {
    let document = profile.config?;
    let path = document.file_path()?;
    Some((
        path,
        render_config_document(&document, base_url, model, kind),
    ))
}

/// `https://<host>[:<port>]<path>` on the gateway's Git port; the default port 443 is left out.
fn gateway_url(proxy: &GitProxy, path: &str) -> String {
    if proxy.port == 443 {
        format!("https://{}{path}", proxy.host)
    } else {
        format!("https://{}:{}{path}", proxy.host, proxy.port)
    }
}

/// `https://<host>:<port>/inference` on the gateway's Git port.
pub fn inference_base_url(proxy: &GitProxy) -> String {
    gateway_url(proxy, INFERENCE_PATH)
}

/// `https://<host>:<port>/mcp` on the gateway's Git port.
pub fn mcp_endpoint_url(proxy: &GitProxy) -> String {
    gateway_url(proxy, MCP_PATH)
}

/// The task's repository URL on the Git proxy, `https://<host>:<port>/git/<KEY>.git`; the
/// project's real repository URL never reaches the sandbox.
pub fn proxy_repo_url(proxy: &GitProxy, task_key: &str) -> String {
    gateway_url(proxy, &format!("/git/{task_key}.git"))
}

/// The strategy that builds the summary of a run of `project`: `minion` only if the project
/// chose it and the instance has a factory minion model, else `mechanical` (design D5).
async fn effective_continuation_summary(
    pool: &PgPool,
    project: ProjectId,
) -> Result<ContinuationSummary, ChannelError> {
    let id = project.as_uuid();
    let (project, minion) = tokio::try_join!(
        df_db::catalog::get_project(pool, id),
        df_db::minion::get_minion(pool),
    )?;
    let project = project.ok_or_else(|| df_db::DbError::NotFound(format!("project `{id}`")))?;
    Ok(project.continuation_summary.effective(minion.is_some()))
}

async fn continuation(
    ctx: &ChannelContext,
    rc: &RunContext,
) -> Result<Option<Continuation>, ChannelError> {
    let pool = &ctx.pool;
    if rc.run.number <= 1 {
        return Ok(None);
    }
    let (harness_session_id, session_state) = if rc.read_only_workspace() {
        // Its files live only in the stored state: without one there is no session to load, and
        // no id to fail on (design D7).
        for_assign(pool, rc.task.id, rc.run.number)
            .await?
            .map_or_default(|state| (state.harness_session_id, state.data))
    } else {
        let previous = previous_harness_session_id(pool, rc.task.id, rc.run.number).await?;
        (
            previous.unwrap_or_else(|| rc.task.harness_session_id.clone()),
            Vec::new(),
        )
    };
    let strategy = effective_continuation_summary(pool, rc.project.id).await?;
    let built = crate::summary::continuation_summary(pool, rc, strategy).await?;
    let source = built.source;
    tracing::debug!(%strategy, source = source.as_str(), run = %rc.run.id, "built the continuation summary");
    ctx.metrics
        .record_continuation(strategy, source, built.text.len(), built.dropped);
    Ok(Some(Continuation {
        harness_session_id,
        summary: built.text,
        session_state: session_state.into(),
    }))
}

/// The prompts of the task that were forwarded to the runtime and are not yet confirmed as
/// delivered, oldest first. Unless the runtime is `busy` in a turn, the held-back prompts are
/// forwarded first (marked in the database), so they are part of the result.
pub async fn pending_prompts(
    pool: &PgPool,
    task_id: TaskId,
    busy: bool,
) -> Result<Vec<Prompt>, ChannelError> {
    if !busy {
        claim_held_back_messages(pool, task_id).await?;
    }
    Ok(list_undelivered_messages(pool, task_id)
        .await?
        .into_iter()
        .filter(|row| row.forwarded_at.is_some())
        .map(prompt_from_row)
        .collect())
}

fn prompt_from_row(row: TaskMessageRow) -> Prompt {
    Prompt {
        prompt_id: row.id.to_string(),
        author: Some(principal(&row.author)),
        author_name: row.author.display_name().to_string(),
        content: row.content,
        queued_at: Some(to_proto(row.queued_at)),
    }
}

fn principal(p: &Principal) -> transcript::Principal {
    use transcript::principal::Kind;
    transcript::Principal {
        kind: Some(match p {
            Principal::Human {
                user_id,
                display_name,
            } => Kind::Human(transcript::HumanPrincipal {
                user_id: user_id.to_string(),
                display_name: display_name.clone(),
            }),
            Principal::Agent {
                persona_id,
                display_name,
                task_id,
                ..
            } => Kind::Agent(transcript::AgentPrincipal {
                persona_id: persona_id.to_string(),
                display_name: display_name.clone(),
                task_id: task_id.to_string(),
            }),
            Principal::System { reason } => Kind::System(transcript::SystemPrincipal {
                reason: reason.clone(),
            }),
            Principal::Routine { .. } => Kind::System(transcript::SystemPrincipal {
                reason: "routine".to_string(),
            }),
        }),
    }
}

#[cfg(test)]
mod tests;
