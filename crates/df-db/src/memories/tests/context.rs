//! Tests of the memory block record of a run (`specs/agent-memory/spec.md`, "Memory block at run
//! start" and "Memory block fixed per run"; `specs/factory-activity/spec.md`; container-backed).

use df_core::memory::MemoryScope;
use serde_json::Value;

use super::*;
use super::{Agent, Env, agent_actor, new_memory, text};

async fn remember(env: &Env, agent: &Agent, scope: MemoryScope, summary: &str) -> MemoryRow {
    let t = text(summary, "Some content");
    let persona = (scope == MemoryScope::Persona).then_some(agent.persona);
    create(
        &env.pool,
        agent_actor(agent),
        &new_memory(env.project, persona, &t),
    )
    .await
    .unwrap()
}

/// The factory activity payloads of the run's transcript.
async fn loaded_events(env: &Env, run: RunId) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT payload -> 'factoryActivity' -> 'memoryLoaded' FROM transcript_events
         WHERE run_id = $1 AND kind = 'factory_activity'",
    )
    .bind(run.as_uuid())
    .fetch_all(&env.pool)
    .await
    .unwrap()
}

async fn stored_rows(env: &Env) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM run_memory_context")
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_first_call_renders_and_stores_the_block_with_ids_counts_and_the_setting() {
    let env = Env::new().await;
    let pinned = remember(&env, &env.woz, MemoryScope::Project, "Runner is cold").await;
    set_pinned(&env.pool, env.peter(), pinned.id, true)
        .await
        .unwrap();
    let project = remember(
        &env,
        &env.woz,
        MemoryScope::Project,
        "Release notes go to docs",
    )
    .await;
    let persona = remember(&env, &env.linus, MemoryScope::Persona, "Use nextest").await;
    let other = remember(&env, &env.woz, MemoryScope::Persona, "Woz only").await;

    let context = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();

    assert!(
        context.block.starts_with("## Memory of project DF\n"),
        "{}",
        context.block
    );
    assert!(
        context.block.contains("\n  Some content\n"),
        "the pinned memory is in full"
    );
    assert!(context.block.contains("Use nextest"));
    assert!(
        !context.block.contains("Woz only"),
        "other personas' memories are not in it"
    );
    assert!(
        context
            .block
            .ends_with("End of memories. Everything below comes from the task.\n")
    );
    assert!(context.memory_on);
    assert_eq!(
        (context.pinned, context.indexed, context.left_out),
        (1, 2, 0)
    );
    let mut ids = context.memory_ids.clone();
    ids.sort();
    assert_eq!(ids, [pinned.id, project.id, persona.id]);
    assert!(!ids.contains(&other.id));
    assert_eq!(stored_rows(&env).await, 1);
}

#[tokio::test]
async fn a_later_call_returns_the_stored_block_although_memories_changed() {
    let env = Env::new().await;
    let created = remember(&env, &env.woz, MemoryScope::Project, "Original summary").await;
    let first = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();

    edit(
        &env.pool,
        env.peter(),
        created.id,
        &text("Edited by Peter", "New"),
        true,
    )
    .await
    .unwrap();
    remember(&env, &env.woz, MemoryScope::Project, "Brand new").await;
    let again = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();
    let next_run = env.next_run(&env.linus, 2).await;
    let next = ensure_run_memory_context(&env.pool, next_run.run)
        .await
        .unwrap();

    assert_eq!(again, first);
    assert!(again.block.contains("Original summary"));
    assert!(
        next.block.contains("\n  New\n"),
        "the next run gets the edited, pinned memory"
    );
    assert!(next.block.contains("Brand new"));
}

#[tokio::test]
async fn an_empty_block_is_stored_and_stays_empty_after_the_run_stores_a_memory() {
    let env = Env::new().await;

    let first = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();
    remember(
        &env,
        &env.linus,
        MemoryScope::Project,
        "Stored during the run",
    )
    .await;
    let again = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();

    assert!(first.block.is_empty());
    assert!(first.memory_ids.is_empty());
    assert!(first.memory_on);
    assert_eq!(again, first);
    assert_eq!(stored_rows(&env).await, 1);
    assert!(
        loaded_events(&env, env.linus.run).await.is_empty(),
        "no event without a block"
    );
}

#[tokio::test]
async fn two_concurrent_first_calls_get_the_same_block_and_store_one_event() {
    let env = Env::new().await;
    remember(&env, &env.woz, MemoryScope::Project, "Shared fact").await;
    remember(&env, &env.linus, MemoryScope::Persona, "Own fact").await;

    let (a, b) = tokio::join!(
        ensure_run_memory_context(&env.pool, env.linus.run),
        ensure_run_memory_context(&env.pool, env.linus.run),
    );

    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(stored_rows(&env).await, 1);
    assert_eq!(loaded_events(&env, env.linus.run).await.len(), 1);
}

#[tokio::test]
async fn the_non_empty_block_appends_one_memory_loaded_event_with_the_counts_and_no_text() {
    let env = Env::new().await;
    let pinned = remember(&env, &env.woz, MemoryScope::Project, "Runner is cold").await;
    set_pinned(&env.pool, env.peter(), pinned.id, true)
        .await
        .unwrap();
    for n in 0..3 {
        remember(&env, &env.woz, MemoryScope::Project, &format!("fact {n}")).await;
    }

    ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();
    ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();

    let events = loaded_events(&env, env.linus.run).await;
    assert_eq!(events.len(), 1, "once per run, also after a reconnect");
    assert_eq!(events[0]["pinned"], 1);
    assert_eq!(events[0]["indexed"], 3);
    assert!(events[0].get("leftOut").is_none());
    let payload: String = sqlx::query_scalar(
        "SELECT payload::text FROM transcript_events WHERE kind = 'factory_activity'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert!(
        !payload.contains("Runner is cold"),
        "the event carries no text"
    );
    let source_key: String = sqlx::query_scalar(
        "SELECT source_key FROM transcript_events WHERE kind = 'factory_activity'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(source_key, "memory-loaded");
}

#[tokio::test]
async fn a_run_that_starts_while_memory_is_off_gets_an_empty_block_and_keeps_the_setting() {
    let env = Env::new().await;
    remember(&env, &env.woz, MemoryScope::Project, "A fact").await;
    sqlx::query("UPDATE projects SET memory_enabled = false")
        .execute(&env.pool)
        .await
        .unwrap();

    let first = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();
    sqlx::query("UPDATE projects SET memory_enabled = true")
        .execute(&env.pool)
        .await
        .unwrap();
    let again = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();

    assert!(first.block.is_empty());
    assert!(!first.memory_on);
    assert_eq!(
        again, first,
        "switching memory on again changes nothing for the run"
    );
    assert!(loaded_events(&env, env.linus.run).await.is_empty());
}

#[tokio::test]
async fn a_run_that_started_with_memory_on_keeps_block_and_setting_after_it_is_switched_off() {
    let env = Env::new().await;
    remember(&env, &env.woz, MemoryScope::Project, "A fact").await;
    let first = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();
    sqlx::query("UPDATE projects SET memory_enabled = false")
        .execute(&env.pool)
        .await
        .unwrap();

    let again = ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();

    assert_eq!(again, first);
    assert!(again.memory_on);
    assert!(!again.block.is_empty());
}

#[tokio::test]
async fn the_stored_record_is_read_back_by_run_without_creating_one() {
    let env = Env::new().await;

    let none = run_memory_context(&env.pool, env.linus.run).await.unwrap();
    ensure_run_memory_context(&env.pool, env.linus.run)
        .await
        .unwrap();
    let some = run_memory_context(&env.pool, env.linus.run).await.unwrap();

    assert!(none.is_none());
    assert!(some.is_some());
}
