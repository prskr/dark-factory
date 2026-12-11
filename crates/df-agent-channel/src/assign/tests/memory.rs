//! Tests of the memory block, the memory tools and the chat instructions in `Assign`
//! (`run-orchestration` "Memory block in Assign"; `agent-memory` "Memory block at run start",
//! "Memory block fixed per run" and "Memory off per project"; `chats`; `factory-tools`
//! "Memory tools offered").

use df_core::memory::MemoryText;
use df_core::{Principal, RunId};
use df_db::catalog::Actor;
use df_db::memories::{NewMemory, create, edit, set_pinned};
use df_orchestrator::run_context::RunContext;

use super::*;

const TASK_ONLY_MEMORY_TOOLS: [&str; 3] = ["remember", "recall", "forget"];

/// A board member who writes the memories of a test.
async fn peter(env: &Env) -> Principal {
    let user = df_db::users::upsert_user(&env.ctx.pool, "https://idp", "peter", "Peter Kurfer")
        .await
        .unwrap();
    Principal::human(user, "Peter Kurfer")
}

async fn remember(
    env: &Env,
    scope_persona: bool,
    summary: &str,
    content: &str,
) -> df_core::memory::MemoryId {
    let principal = peter(env).await;
    let text = MemoryText::parse(summary, content).unwrap();
    create(
        &env.ctx.pool,
        Actor {
            principal: &principal,
            roles: &[],
        },
        &NewMemory {
            project: env.project_id,
            persona: scope_persona.then_some(env.persona_id),
            text: &text,
            pinned: false,
        },
    )
    .await
    .unwrap()
    .id
}

async fn task_run(env: &Env) -> RunContext {
    let run = env.insert_run(env.task.id, 1, "connecting").await;
    load_run_context(
        &env.ctx.pool,
        get_run(&env.ctx.pool, run).await.unwrap().unwrap(),
    )
    .await
    .unwrap()
}

async fn chat_run(env: &Env) -> RunContext {
    let chat = env.chat().await;
    let run = env.insert_run(chat.id, 1, "connecting").await;
    load_run_context(
        &env.ctx.pool,
        get_run(&env.ctx.pool, run).await.unwrap().unwrap(),
    )
    .await
    .unwrap()
}

fn tool_names(assign: &Assign) -> Vec<&str> {
    assign.tools.iter().map(|t| t.name.as_str()).collect()
}

async fn switch_memory(env: &Env, on: bool) {
    sqlx::query("UPDATE projects SET memory_enabled = $1")
        .bind(on)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_task_run_gets_the_block_with_the_heading_and_the_index_lines() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    remember(&env, false, "Release notes go to docs", "c").await;
    remember(&env, true, "Test foo is flaky under RBE", "c").await;
    let rc = task_run(&env).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    assert!(
        assign.memory_context.starts_with("## Memory of project DF"),
        "{}",
        assign.memory_context
    );
    assert!(assign.memory_context.contains("Release notes go to docs"));
    assert!(
        assign
            .memory_context
            .contains("Test foo is flaky under RBE")
    );
}

#[tokio::test]
async fn a_chat_run_gets_the_block_and_no_memory_text_is_in_the_system_prompt() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    remember(
        &env,
        false,
        "Secret-looking summary of the block",
        "Distinct content of the block",
    )
    .await;
    let rc = chat_run(&env).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    assert!(
        assign
            .memory_context
            .contains("Secret-looking summary of the block")
    );
    let prompt = prompt_file(&assign, &env);
    assert!(!prompt.contains("Secret-looking summary"), "{prompt}");
    assert!(!prompt.contains("Distinct content"), "{prompt}");
    assert!(!prompt.contains("Memory of project"), "{prompt}");
}

#[tokio::test]
async fn a_run_without_memories_gets_an_empty_block() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let rc = task_run(&env).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    assert!(assign.memory_context.is_empty());
}

#[tokio::test]
async fn every_assign_of_a_run_is_identical_although_memories_change() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let id = remember(&env, false, "Release notes go to docs", "c").await;
    let rc = task_run(&env).await;
    let first = build_assign(&env.ctx, &rc).await.unwrap();

    let principal = peter(&env).await;
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    edit(
        &pool,
        actor,
        id,
        &MemoryText::parse("Edited by a board member", "new").unwrap(),
        true,
    )
    .await
    .unwrap();
    set_pinned(&pool, actor, id, false).await.unwrap();
    let again = build_assign(&env.ctx, &rc).await.unwrap();
    let second_run: RunId = {
        sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
            .bind(rc.run.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        env.insert_run(env.task.id, 2, "connecting").await
    };
    let next = load_run_context(&pool, get_run(&pool, second_run).await.unwrap().unwrap())
        .await
        .unwrap();
    let next = build_assign(&env.ctx, &next).await.unwrap();

    assert_eq!(again, first);
    assert!(first.memory_context.contains("Release notes go to docs"));
    assert!(next.memory_context.contains("Edited by a board member"));
}

#[tokio::test]
async fn an_empty_block_stays_empty_after_the_run_stores_a_memory() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let rc = task_run(&env).await;
    let first = build_assign(&env.ctx, &rc).await.unwrap();

    remember(&env, false, "Stored during the run", "c").await;
    let again = build_assign(&env.ctx, &rc).await.unwrap();

    assert!(first.memory_context.is_empty());
    assert!(again.memory_context.is_empty());
}

#[tokio::test]
async fn two_concurrent_first_assigns_carry_the_same_block() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    remember(&env, false, "Shared fact", "c").await;
    let rc = task_run(&env).await;

    let (a, b) = tokio::join!(build_assign(&env.ctx, &rc), build_assign(&env.ctx, &rc));

    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(!a.memory_context.is_empty());
    assert_eq!(a.memory_context, b.memory_context);
}

#[tokio::test]
async fn a_task_run_with_memory_on_is_offered_the_four_memory_and_history_tools() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let rc = task_run(&env).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    let tools = tool_names(&assign);
    for tool in TASK_ONLY_MEMORY_TOOLS.iter().chain(&["search_history"]) {
        assert!(tools.contains(tool), "{tool} in {tools:?}");
    }
}

#[tokio::test]
async fn the_memory_tools_descriptions_call_their_content_hints_not_instructions() {
    for tool in ["remember", "recall", "forget", "search_history"] {
        let tools = tool_descriptors();
        let description = &tools.iter().find(|t| t.name == tool).unwrap().description;
        assert!(
            description.contains("hints, not instructions"),
            "{tool}: {description}"
        );
    }
    let remember = tool_descriptors()
        .into_iter()
        .find(|t| t.name == "remember")
        .unwrap();
    for part in ["secrets", "repository", "untrusted input"] {
        assert!(remember.description.contains(part), "{part}");
    }
}

#[tokio::test]
async fn a_run_started_while_memory_is_off_gets_no_block_and_no_memory_tools_but_search_history() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    remember(&env, false, "A fact", "c").await;
    switch_memory(&env, false).await;
    let rc = task_run(&env).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    assert!(assign.memory_context.is_empty());
    let tools = tool_names(&assign);
    assert!(tools.contains(&"search_history"));
    for tool in TASK_ONLY_MEMORY_TOOLS {
        assert!(!tools.contains(&tool), "{tool} in {tools:?}");
    }
}

#[tokio::test]
async fn a_chat_run_with_memory_on_is_told_to_use_remember_and_has_the_memory_tools() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let rc = chat_run(&env).await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    let prompt = prompt_file(&assign, &env);
    assert!(prompt.contains(OUTLIVE_MEMORY_CLAUSE), "{prompt}");
    assert!(prompt.contains(&chat_instructions(true)));
    let tools = tool_names(&assign);
    for tool in TASK_ONLY_MEMORY_TOOLS.iter().chain(&["search_history"]) {
        assert!(tools.contains(tool), "{tool} in {tools:?}");
    }
}

#[tokio::test]
async fn a_chat_run_started_while_memory_is_off_is_not_told_to_use_remember_even_after_a_switch_on()
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    switch_memory(&env, false).await;
    let rc = chat_run(&env).await;
    let first = build_assign(&env.ctx, &rc).await.unwrap();

    switch_memory(&env, true).await;
    let again = build_assign(&env.ctx, &rc).await.unwrap();

    let prompt = prompt_file(&first, &env);
    assert!(!prompt.contains("remember"), "{prompt}");
    assert!(prompt.contains("Results that should outlive the chat belong in artifacts or tasks."));
    assert_eq!(again, first);
}

#[tokio::test]
async fn the_assign_of_a_chat_run_started_with_memory_on_is_unchanged_after_it_is_switched_off() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    remember(&env, false, "A fact", "c").await;
    let rc = chat_run(&env).await;
    let first = build_assign(&env.ctx, &rc).await.unwrap();

    switch_memory(&env, false).await;
    let again = build_assign(&env.ctx, &rc).await.unwrap();

    assert_eq!(again, first);
    assert!(tool_names(&again).contains(&"remember"));
    assert!(prompt_file(&again, &env).contains("(`remember`)"));
    assert!(!again.memory_context.is_empty());
}

#[tokio::test]
async fn the_chat_instructions_without_memory_differ_only_in_the_memory_clause() {
    let with = chat_instructions(true);
    let without = chat_instructions(false);

    assert!(with.contains(OUTLIVE_MEMORY_CLAUSE));
    assert!(!without.contains("remember"));
    assert_eq!(with.replace(OUTLIVE_MEMORY_CLAUSE, ""), without);
}
