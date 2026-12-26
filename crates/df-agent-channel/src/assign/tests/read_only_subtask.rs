//! `Assign` of a run of a read-only subtask (`run-orchestration` "Assign for read-only subtask
//! runs" and "Read-only subtask instructions"; `factory-tools` "Tools of a read-only subtask").

use df_db::TaskRow;

use super::*;

/// `DF-2`, a read-only subtask of `DF-1` (the seeded task, project base `main`).
async fn subtask(env: &Env) -> TaskRow {
    env.read_only_subtask(&env.task, &env.task).await
}

/// The context of a new run of `task`, loaded now.
async fn context_of(env: &Env, task: &TaskRow) -> RunContext {
    let run_id = env.insert_run(task.id, 1, "connecting").await;
    let run = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    load_run_context(&env.ctx.pool, run).await.unwrap()
}

/// Sets the status of the base task `DF-1` and whether its pull request was merged.
async fn base_is(env: &Env, status: &str, merged: bool) {
    sqlx::query(
        "UPDATE tasks SET status = $2, pr_merged_at = CASE WHEN $3 THEN now() END WHERE id = $1",
    )
    .bind(env.task.id.as_uuid())
    .bind(status)
    .bind(merged)
    .execute(&env.ctx.pool)
    .await
    .unwrap();
}

/// `Assign` and system prompt of the first run of a new read-only subtask of `DF-1`.
async fn assign_of_subtask(env: &Env) -> (Assign, String) {
    let task = subtask(env).await;
    let rc = context_of(env, &task).await;
    let assign = build_assign(&env.ctx, &rc).await.unwrap();
    let prompt = prompt_file(&assign, env);
    (assign, prompt)
}

fn tool_names(assign: &Assign) -> Vec<&str> {
    assign.tools.iter().map(|t| t.name.as_str()).collect()
}

// Scenario "Assign for DF-21".
#[tokio::test]
async fn assign_for_a_read_only_subtask_is_read_only_on_the_base_tasks_branch_and_names_both_branches()
 {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;

    let (assign, prompt) = assign_of_subtask(&env).await;

    let workspace = assign.workspace.clone().unwrap();
    assert!(workspace.read_only);
    assert_eq!(workspace.base_branch, "factory/task/DF-1");
    assert_eq!(workspace.diff_base_branch, "main");
    assert_eq!(workspace.task_branch, "");
    assert_eq!(workspace.wip_branch, "");
    assert!(prompt.starts_with("You are Linus"), "{prompt}");
    assert!(
        prompt.contains(&read_only_subtask_instructions(&ReadOnlyCheckout {
            checked_out: "factory/task/DF-1",
            diff_base: "main",
            base_key: &"DF-1".parse().unwrap(),
            base_state: BaseState::Active,
        })),
        "{prompt}"
    );
}

// Scenario "Base task merged".
#[tokio::test]
async fn for_a_merged_base_task_both_branches_are_main_and_the_instructions_say_so() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let task = subtask(&env).await;
    base_is(&env, "completed", true).await;
    let rc = context_of(&env, &task).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    let workspace = assign.workspace.clone().unwrap();
    assert_eq!(workspace.base_branch, "main");
    assert_eq!(workspace.diff_base_branch, "main");
    let prompt = prompt_file(&assign, &env);
    assert!(
        prompt.contains("`DF-1` is done and its pull request was merged"),
        "{prompt}"
    );
}

// Scenario "Base task marked Done without a merge": the Git route names the same base branch.
#[tokio::test]
async fn for_a_base_task_marked_done_without_a_merge_the_branch_is_kept_and_the_route_agrees() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask(&env).await;
    base_is(&env, "completed", false).await;
    let rc = context_of(&env, &task).await;
    sqlx::query("UPDATE runs SET state = 'running' WHERE id = $1")
        .bind(rc.run.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    let workspace = assign.workspace.clone().unwrap();
    assert_eq!(workspace.base_branch, "factory/task/DF-1");
    assert_eq!(workspace.diff_base_branch, "main");
    let routes = df_db::egress::active_runs(&pool).await.unwrap();
    let route = routes.iter().find(|r| r.task_key == "DF-2").unwrap();
    assert_eq!(route.base_branch, workspace.base_branch);
    let prompt = prompt_file(&assign, &env);
    assert!(
        prompt.contains("`DF-1` is done and its pull request was not merged"),
        "{prompt}"
    );
}

// Scenario "Instructions of DF-21".
#[tokio::test]
async fn the_instructions_state_the_facts_without_assuming_a_purpose() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;

    let (_assign, prompt) = assign_of_subtask(&env).await;

    let instructions = &prompt[prompt.find("## Read-only subtask").expect("a section")..];
    for part in [
        "`factory/task/DF-1`",
        "`main`",
        "pushes are rejected",
        "git diff origin/main...HEAD",
        "git fetch origin",
        "git checkout --detach origin/factory/task/DF-1",
        "`comment_on_pull_request`",
        "`write_artifact`",
        "`complete_task`",
    ] {
        assert!(instructions.contains(part), "{part}: {instructions}");
    }
    assert!(
        !instructions.to_lowercase().contains("review"),
        "{instructions}"
    );
}

// Scenario "Nothing to check".
#[tokio::test]
async fn the_instructions_say_to_report_and_complete_when_there_are_no_changes_to_check() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;

    let (_assign, prompt) = assign_of_subtask(&env).await;

    let instructions = &prompt[prompt.find("## Read-only subtask").expect("a section")..];
    assert!(
        instructions.contains(
            "If your prompt asks you to check changes and there are none, say so in the summary and complete."
        ),
        "{instructions}"
    );
    assert!(
        instructions.contains(
            "For any other work, few or no commits ahead of `main` are no reason to stop."
        ),
        "{instructions}"
    );
}

// Scenario "Cancelled base task".
#[tokio::test]
async fn a_cancelled_base_task_is_named_with_what_to_report() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let task = subtask(&env).await;
    base_is(&env, "cancelled", false).await;
    let rc = context_of(&env, &task).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    let prompt = prompt_file(&assign, &env);
    assert!(prompt.contains("`DF-1` is cancelled"), "{prompt}");
    assert!(
        prompt.contains("a change of `DF-1` that your prompt needs and the checkout lacks"),
        "{prompt}"
    );
}

// Scenario "Tools listed".
#[tokio::test]
async fn a_read_only_subtask_is_offered_the_task_tools_without_the_pull_request_owner_tools() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;

    let (assign, _prompt) = assign_of_subtask(&env).await;

    let tools = tool_names(&assign);
    for offered in [
        "complete_task",
        "comment_on_pull_request",
        "read_pull_request_feedback",
        "read_ci_status",
        "create_task",
        "write_artifact",
    ] {
        assert!(tools.contains(&offered), "{offered} in {tools:?}");
    }
    for excluded in [
        "update_pull_request",
        "merge_subtask_pr",
        "list_issues",
        "create_issue",
    ] {
        assert!(!tools.contains(&excluded), "{excluded} in {tools:?}");
    }
}

// Scenario "Memory off" and the task and chat sets, unchanged.
#[test]
fn the_tool_sets_follow_kind_and_property_and_keep_the_memory_gate() {
    let names = |set: ToolSet, memory_on: bool| -> Vec<String> {
        tool_descriptors_for(set, memory_on)
            .into_iter()
            .map(|t| t.name)
            .collect()
    };

    let read_only = names(ToolSet::ReadOnlySubtask, true);
    for tool in READ_ONLY_EXCLUDED_TOOLS.iter().chain(CHAT_ONLY_TOOLS) {
        assert!(!read_only.iter().any(|n| n == tool), "{tool}");
    }
    assert!(
        MEMORY_TOOLS
            .iter()
            .all(|m| read_only.iter().any(|n| n == m))
    );
    assert!(
        names(ToolSet::ReadOnlySubtask, false)
            .iter()
            .all(|n| !MEMORY_TOOLS.contains(&n.as_str()))
    );

    let task = names(ToolSet::Task, true);
    for tool in READ_ONLY_EXCLUDED_TOOLS {
        assert!(task.iter().any(|n| n == tool), "{tool}");
    }
    assert!(CHAT_ONLY_TOOLS.iter().all(|t| !task.iter().any(|n| n == t)));
    let mut chat = names(ToolSet::Chat, true);
    let mut expected: Vec<String> = CHAT_TOOLS.iter().map(ToString::to_string).collect();
    chat.sort();
    expected.sort();
    assert_eq!(chat, expected);

    assert_eq!(ToolSet::of(df_core::TaskKind::Chat, true), ToolSet::Chat);
    assert_eq!(
        ToolSet::of(df_core::TaskKind::Task, true),
        ToolSet::ReadOnlySubtask
    );
    assert_eq!(ToolSet::of(df_core::TaskKind::Task, false), ToolSet::Task);
}

// Scenario "Assign for DF-21": a chat has no diff base branch.
#[tokio::test]
async fn a_chat_and_a_writable_task_send_an_empty_diff_base_branch() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let chat = env.chat().await;
    let writable = env.task_based_on(&env.task).await;

    for task in [chat.id, writable.id, env.task.id] {
        let run_id = env.insert_run(task, 1, "connecting").await;
        let run = get_run(&pool, run_id).await.unwrap().unwrap();
        let rc = load_run_context(&pool, run).await.unwrap();

        let assign = build_assign(&env.ctx, &rc).await.unwrap();

        assert_eq!(assign.workspace.clone().unwrap().diff_base_branch, "");
        assert!(!prompt_file(&assign, &env).contains("## Read-only subtask"));
    }
}
