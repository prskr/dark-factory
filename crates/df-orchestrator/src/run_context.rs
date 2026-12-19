//! A run with its task, project and persona, loaded from the database. The scheduler provisions
//! the sandbox from it; the agent port builds `Assign` from it.

use df_core::{PersonaId, ProjectId, ProjectImage, RewritePolicy};
use df_db::TaskRow;
use df_db::catalog;
use df_db::get_task;
use df_db::runs::RunRow;
use df_db::tasks::BaseTask;
use sqlx::PgPool;

use crate::error::OrchestratorError;

/// Project columns a run needs.
#[derive(Debug, Clone)]
pub struct ProjectInfo {
    pub id: ProjectId,
    pub key: String,
    pub repo_url: String,
    /// Where the project image comes from; see [`crate::run_image::resolve_run_image`].
    pub image: ProjectImage,
    pub base_branch: String,
    /// Command that starts the adapter in the project image; empty means the harness image.
    pub adapter_command: Vec<String>,
    pub rewrite_policy: RewritePolicy,
    /// Globs of the existing branches an agent may start tasks on.
    pub agent_branch_globs: Vec<String>,
}

impl ProjectInfo {
    /// The command that starts the adapter: the project's own, otherwise the harness default.
    pub fn adapter_command(&self, harness_default: &[String]) -> Vec<String> {
        if self.adapter_command.is_empty() {
            harness_default.to_vec()
        } else {
            self.adapter_command.clone()
        }
    }

    /// Whether the sandbox mounts the harness image; not when the project image brings its own
    /// adapter.
    pub fn mounts_harness(&self) -> bool {
        self.adapter_command.is_empty()
    }
}

/// Persona columns a run needs.
#[derive(Debug, Clone)]
pub struct PersonaInfo {
    pub id: PersonaId,
    pub handle: String,
    pub display_name: String,
    pub system_prompt: String,
    pub harness: String,
    pub model: String,
    pub model_provider_id: uuid::Uuid,
    /// The public signing key (OpenSSH format) when the context was loaded.
    pub signing_public_key: Option<String>,
}

/// A run with its task, project and persona, loaded once per stream.
#[derive(Debug, Clone)]
pub struct RunContext {
    pub run: RunRow,
    pub task: TaskRow,
    pub project: ProjectInfo,
    pub persona: PersonaInfo,
    /// The task's effective base branch when the context was loaded (`df_db::base_branch`).
    pub base_branch: String,
    /// The base task of a read-only subtask when the context was loaded; `None` for every other
    /// task.
    pub base_task: Option<BaseTask>,
    /// The effective base branch of that base task, the branch a read-only subtask compares
    /// `base_branch` against; empty for every other task.
    diff_base_branch: String,
}

impl RunContext {
    /// The task's stored branch.
    pub fn task_branch(&self) -> &str {
        &self.task.branch
    }

    /// The task's effective base branch: its base task's branch, the base of its attached PR or
    /// the project's.
    pub fn base_branch(&self) -> &str {
        &self.base_branch
    }

    /// The branch a read-only subtask compares its checkout against (`Workspace.diff_base_branch`):
    /// the effective base branch of its base task. Empty for a chat and a writable task.
    pub fn diff_base_branch(&self) -> &str {
        &self.diff_base_branch
    }

    /// The WIP snapshot branch; `None` for a chat, which has none.
    pub fn wip_branch(&self) -> Option<String> {
        self.task.key.wip_branch()
    }

    /// Whether the run is a chat's: chat tools and instructions, chat slots, the chat keep-alive.
    pub fn is_chat(&self) -> bool {
        self.task.key.is_chat()
    }

    /// Whether the workspace is a read-only checkout of the base branch: no volume, no push, no
    /// WIP branch, and the harness session travels as a session state.
    pub fn read_only_workspace(&self) -> bool {
        self.task.read_only_workspace
    }

    /// Whether the run is a read-only subtask's: a task with a read-only workspace.
    pub fn is_read_only_subtask(&self) -> bool {
        self.task.is_read_only_subtask()
    }

    /// What the run's task is.
    pub fn kind(&self) -> df_core::TaskKind {
        if self.is_chat() {
            df_core::TaskKind::Chat
        } else {
            df_core::TaskKind::Task
        }
    }
}

/// Loads task, project and persona of `run`.
pub async fn load_run_context(pool: &PgPool, run: RunRow) -> Result<RunContext, OrchestratorError> {
    let task = get_task(pool, run.task_id).await?.ok_or_else(|| {
        OrchestratorError::InvalidData(format!("task of run {} is missing", run.id))
    })?;

    let project = catalog::get_project(pool, task.project_id.as_uuid())
        .await?
        .ok_or_else(|| {
            OrchestratorError::InvalidData(format!("project of task {} is missing", task.id))
        })?;
    let project = ProjectInfo {
        id: task.project_id,
        key: project.key,
        repo_url: project.repo_url,
        image: project.image,
        base_branch: project.base_branch,
        adapter_command: project.adapter_command,
        rewrite_policy: project.branch_rewrite_policy,
        agent_branch_globs: project.agent_branch_globs,
    };

    let persona = catalog::get_persona(pool, task.persona_id.as_uuid())
        .await?
        .ok_or_else(|| {
            OrchestratorError::InvalidData(format!("persona of task {} is missing", task.id))
        })?;
    let persona = PersonaInfo {
        id: task.persona_id,
        handle: persona.handle,
        display_name: persona.display_name,
        system_prompt: persona.system_prompt,
        harness: persona.harness,
        model: persona.model,
        model_provider_id: persona.model_provider_id,
        signing_public_key: persona.signing_key.map(|key| key.public_key),
    };

    let base_branch = df_db::base_branch(pool, task.id).await?;
    // A chat has no base task; a writable task's base task is no concern of its instructions.
    let (base_task, diff_base_branch) =
        match task.base_task_id.filter(|_| task.is_read_only_subtask()) {
            Some(base) => (
                df_db::tasks::base_task(pool, task.id).await?,
                df_db::base_branch(pool, base).await?,
            ),
            None => (None, String::new()),
        };

    Ok(RunContext {
        run,
        task,
        project,
        persona,
        base_branch,
        base_task,
        diff_base_branch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default adapter command of `claude-code`: Node.js running the adapter, no shell.
    const CLAUDE_ADAPTER: [&str; 2] = [
        "/opt/harness/claude-code/bin/node",
        "/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js",
    ];

    fn project(command: &[&str]) -> ProjectInfo {
        ProjectInfo {
            id: ProjectId::new(),
            key: "DF".into(),
            repo_url: "https://git.example.org/o/r.git".into(),
            image: "img".into(),
            base_branch: "main".into(),
            adapter_command: command.iter().map(ToString::to_string).collect(),
            rewrite_policy: RewritePolicy::WithLease,
            agent_branch_globs: Vec::new(),
        }
    }

    #[tokio::test]
    async fn the_read_only_workspace_comes_from_the_task_row_not_from_the_key() {
        use crate::testing::Env;
        use df_db::runs::get_run;

        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;
        let chat = env.chat().await;
        let mut contexts = Vec::new();
        for (task, read_only) in [(&env.task, false), (&chat, true)] {
            let run_id = env.insert_run(task.id, 1, "running").await;
            let run = get_run(&pool, run_id).await.unwrap().unwrap();
            let rc = load_run_context(&pool, run).await.unwrap();
            assert_eq!(rc.read_only_workspace(), read_only, "{}", task.key);
            contexts.push(rc);
        }

        // The key no longer decides: the flag of the loaded row does.
        let mut rc = contexts.remove(0);
        rc.task.read_only_workspace = true;
        assert!(rc.read_only_workspace());
        assert!(!rc.is_chat());
    }

    /// The context of a new run of `task`, the `number`th.
    async fn context_of(env: &crate::testing::Env, task: &TaskRow, number: i64) -> RunContext {
        let run_id = env.insert_run(task.id, number, "succeeded").await;
        let run = df_db::runs::get_run(&env.ctx.pool, run_id)
            .await
            .unwrap()
            .unwrap();
        load_run_context(&env.ctx.pool, run).await.unwrap()
    }

    // Scenarios "Assign for DF-21", "Base task merged" and "Base task marked Done without a
    // merge" of `run-orchestration`: the branch to compare against is the base task's own base.
    #[tokio::test]
    async fn a_read_only_subtask_diffs_against_the_effective_base_branch_of_its_base_task() {
        use crate::testing::Env;

        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;
        let implementation = env.task_based_on(&env.task).await;
        let subtask = env.read_only_subtask(&env.task, &implementation).await;

        let rc = context_of(&env, &subtask, 1).await;
        assert_eq!(rc.base_branch(), "factory/task/DF-2");
        assert_eq!(rc.diff_base_branch(), "factory/task/DF-1");
        let base = rc.base_task.clone().expect("the base task");
        assert_eq!(
            (base.key.to_string(), base.status),
            ("DF-2".into(), df_core::TaskStatus::Queued)
        );

        // Done through a merge: both branches are the one the base task was merged into.
        sqlx::query("UPDATE tasks SET status = 'completed', pr_merged_at = now() WHERE id = $1")
            .bind(implementation.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        let rc = context_of(&env, &subtask, 2).await;
        assert_eq!(rc.base_branch(), "factory/task/DF-1");
        assert_eq!(rc.diff_base_branch(), "factory/task/DF-1");
        assert!(rc.base_task.as_ref().is_some_and(|b| b.pr_merged));

        // Done without a merge: the work stays on the base task's branch.
        sqlx::query("UPDATE tasks SET pr_merged_at = NULL WHERE id = $1")
            .bind(implementation.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        let rc = context_of(&env, &subtask, 3).await;
        assert_eq!(rc.base_branch(), "factory/task/DF-2");
        assert_eq!(rc.diff_base_branch(), "factory/task/DF-1");
        assert!(rc.base_task.as_ref().is_some_and(|b| !b.pr_merged));
    }

    #[tokio::test]
    async fn a_chat_and_a_writable_task_have_no_diff_base_branch() {
        use crate::testing::Env;

        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;
        let chat = env.chat().await;
        let writable = env.task_based_on(&env.task).await;

        for task in [&chat, &writable] {
            let rc = context_of(&env, task, 1).await;
            assert_eq!(rc.diff_base_branch(), "", "{}", task.key);
            assert!(rc.base_task.is_none(), "{}", task.key);
        }
    }

    #[tokio::test]
    async fn the_persona_handle_is_loaded_from_the_catalog() {
        use crate::testing::Env;

        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;

        let rc = context_of(&env, &env.task, 1).await;
        assert_eq!(rc.persona.handle, "linus");
        assert_eq!(rc.persona.display_name, "Linus");
    }

    #[test]
    fn default_adapter_command_comes_from_the_harness_and_the_image_is_mounted() {
        let project = project(&[]);
        let harness = df_core::config::ClaudeCodeConfig::default();
        assert_eq!(
            project.adapter_command(&harness.adapter_command),
            harness.adapter_command
        );
        assert!(project.mounts_harness());
    }

    #[test]
    fn project_adapter_command_replaces_the_default_and_skips_the_mount() {
        let project = project(&["/opt/harness/bin/fake-acp-agent"]);
        assert_eq!(
            project.adapter_command(&CLAUDE_ADAPTER.map(String::from)),
            ["/opt/harness/bin/fake-acp-agent"]
        );
        assert!(!project.mounts_harness());
    }
}
