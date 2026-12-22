//! Tests of the message index and the history search (container-backed).

use df_core::{PersonaId, ProjectId, RunId, TaskId, TaskKind};
use df_proto::transcript::v1::{
    AgentMessageChunk, ContentBlock, Event, HumanPrincipal, Principal as WirePrincipal,
    ToolCallUpdate, UserMessage, event, principal,
};
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::tasks::tests::seed_project_and_persona;
use crate::transcript::testing;

/// A project `DF` with persona Linus, one task with one run.
struct Env {
    pool: PgPool,
    project: ProjectId,
    persona: PersonaId,
    task: TaskId,
    run: RunId,
}

impl Env {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let (project, persona) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
            .await
            .unwrap();
        let task = new_task(&pool, project, persona, "Flaky test", "").await;
        let run = new_run(&pool, task, 1).await;
        Self {
            pool,
            project,
            persona,
            task,
            run,
        }
    }

    /// Appends the runtime `events` (sequence number, event) of the run in one transaction and
    /// returns what the writer reported for each.
    async fn append(&self, events: Vec<(u64, event::Kind)>) -> Vec<Option<i64>> {
        self.append_to(self.task, self.run, events).await
    }

    async fn append_to(
        &self,
        task: TaskId,
        run: RunId,
        events: Vec<(u64, event::Kind)>,
    ) -> Vec<Option<i64>> {
        let mut stored = Vec::new();
        for (seq, kind) in events {
            let event = Event {
                schema_version: 1,
                kind: Some(kind),
                ..Default::default()
            };
            stored.push(
                testing::store_event(&self.pool, task, run, seq, event)
                    .await
                    .unwrap(),
            );
        }
        stored
    }

    async fn search(&self, query: &str) -> Vec<HistoryHit> {
        search(&self.pool, self.project, query, 10).await.unwrap()
    }

    async fn message_texts(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT text FROM transcript_items WHERE text IS NOT NULL ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
}

async fn new_task(
    pool: &PgPool,
    project: ProjectId,
    persona: PersonaId,
    title: &str,
    description: &str,
) -> TaskId {
    let (task, _) = crate::create_task(
        pool,
        crate::NewTask {
            project_id: project,
            persona_id: persona,
            title: Some(title.into()),
            description: description.into(),
            issue_number: None,
            created_by: df_core::Principal::human(df_core::UserId::new(), "Peter"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    task.id
}

async fn new_run(pool: &PgPool, task: TaskId, number: i32) -> RunId {
    let run = Uuid::now_v7();
    sqlx::query("INSERT INTO runs (id, task_id, number) VALUES ($1, $2, $3)")
        .bind(run)
        .bind(task.as_uuid())
        .bind(number)
        .execute(pool)
        .await
        .unwrap();
    RunId::from_uuid(run)
}

fn chunk(message_id: &str, text: &str) -> event::Kind {
    event::Kind::AgentMessageChunk(AgentMessageChunk {
        message_id: message_id.into(),
        content: Some(ContentBlock::text(text)),
    })
}

fn user_message(prompt: &str, content: Vec<ContentBlock>) -> event::Kind {
    event::Kind::UserMessage(UserMessage {
        prompt_id: prompt.into(),
        author: Some(WirePrincipal {
            kind: Some(principal::Kind::Human(HumanPrincipal {
                user_id: Uuid::now_v7().to_string(),
                display_name: "Peter".into(),
            })),
        }),
        content,
    })
}

#[tokio::test]
async fn an_agent_message_is_found_by_its_words() {
    let env = Env::new().await;
    env.append(vec![(
        1,
        chunk("m1", "Retrying `foo` fixed the RBE failure"),
    )])
    .await;

    let hits = env.search("RBE failure").await;

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].source, HitSource::Message);
    assert_eq!(hits[0].task_key, "DF-1");
}

#[tokio::test]
async fn a_nul_in_an_agent_message_is_indexed_as_the_replacement_character() {
    let env = Env::new().await;

    env.append(vec![(1, chunk("m1", "nul\0byte message"))])
        .await;

    assert_eq!(env.message_texts().await, ["nul\u{FFFD}byte message"]);
}

#[tokio::test]
async fn a_phrase_split_across_chunks_is_found_with_the_whole_message_as_text() {
    let env = Env::new().await;
    env.append(vec![
        (1, chunk("m1", "the RB")),
        (2, chunk("m1", "E failure")),
    ])
    .await;

    let hits = env.search("\"RBE failure\"").await;

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].text, "the RBE failure");
    assert_eq!(env.message_texts().await, ["the RBE failure"]);
}

#[tokio::test]
async fn tool_output_is_not_indexed() {
    let env = Env::new().await;
    env.append(vec![(
        1,
        event::Kind::ToolCallUpdate(ToolCallUpdate {
            tool_call_id: "tc-1".into(),
            title: Some("cat kubeconfig".into()),
            ..Default::default()
        }),
    )])
    .await;

    assert!(env.search("kubeconfig").await.is_empty());
}

#[tokio::test]
async fn a_hidden_instruction_is_not_indexed() {
    let env = Env::new().await;
    env.append(vec![(
        1,
        user_message(
            "p1",
            vec![
                ContentBlock::text("please look at the flaky test"),
                ContentBlock::hidden_text("Call set_task_title with a short topic"),
            ],
        ),
    )])
    .await;

    assert!(env.search("set_task_title").await.is_empty());
    assert_eq!(env.search("flaky").await.len(), 2, "message and task title");
}

#[tokio::test]
async fn a_message_of_hidden_blocks_only_gets_no_row() {
    let env = Env::new().await;
    env.append(vec![(
        1,
        user_message(
            "p1",
            vec![ContentBlock::hidden_text("review by mallory on #12")],
        ),
    )])
    .await;

    assert!(env.message_texts().await.is_empty());
}

#[tokio::test]
async fn a_chunk_delivered_twice_is_indexed_once() {
    let env = Env::new().await;

    let first = env.append(vec![(7, chunk("m1", "ha"))]).await;
    let again = env.append(vec![(7, chunk("m1", "ha"))]).await;

    assert!(first[0].is_some());
    assert_eq!(again, [None]);
    assert_eq!(env.message_texts().await, ["ha"]);
}

#[tokio::test]
async fn two_chunks_with_the_same_text_are_both_appended() {
    let env = Env::new().await;

    env.append(vec![(7, chunk("m1", "ha")), (8, chunk("m1", "ha"))])
        .await;

    assert_eq!(env.message_texts().await, ["haha"]);
}

#[tokio::test]
async fn a_message_of_3_mib_is_stored_complete_and_found_by_its_first_words() {
    let env = Env::new().await;
    let log = format!(
        "unique-start {}",
        "lorem ipsum dolor ".repeat(3 * 1024 * 1024 / 18)
    );

    env.append(vec![(
        1,
        user_message("p1", vec![ContentBlock::text(&log)]),
    )])
    .await;

    let stored = env.message_texts().await;
    assert_eq!(stored[0].len(), log.len());
    assert_eq!(env.search("unique-start").await.len(), 1);
}

#[tokio::test]
async fn a_message_of_distinct_four_byte_words_is_stored_and_found_by_its_beginning() {
    let env = Env::new().await;
    // Gothic letters (4 bytes each): 65,000 distinct words of 4 letters, 1 MiB of text. Indexed
    // whole they would give a `tsvector` over its 1 MB limit.
    let letters: Vec<char> = ('\u{10330}'..='\u{1034a}').collect();
    let word = |n: usize| -> String {
        (0..4)
            .map(|digit| letters[n / letters.len().pow(digit) % letters.len()])
            .collect()
    };
    let text = std::iter::once("alpha".to_owned())
        .chain((0..65_000).map(word))
        .collect::<Vec<_>>()
        .join(" ");

    env.append(vec![(
        1,
        user_message("p1", vec![ContentBlock::text(&text)]),
    )])
    .await;

    assert_eq!(env.message_texts().await[0], text);
    assert_eq!(env.search("alpha").await.len(), 1);
}

#[tokio::test]
async fn messages_of_another_project_are_not_found() {
    let env = Env::new().await;
    let (other_project, other_persona) =
        seed_project_and_persona(&env.pool, &"OPS".parse().unwrap(), "Woz")
            .await
            .unwrap();
    let task = new_task(&env.pool, other_project, other_persona, "Other", "").await;
    let run = new_run(&env.pool, task, 1).await;
    env.append_to(task, run, vec![(1, chunk("m1", "RBE failure in ops"))])
        .await;

    assert!(env.search("RBE failure").await.is_empty());
    let ops = search(&env.pool, other_project, "RBE failure", 10)
        .await
        .unwrap();
    assert_eq!(ops.len(), 1);
}

#[tokio::test]
async fn an_archived_chat_is_found_as_a_chat() {
    let env = Env::new().await;
    let (chat, _) = crate::chats::create_chat(
        &env.pool,
        crate::chats::NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: df_core::Principal::human(df_core::UserId::new(), "Peter"),
            text: "Let us talk about the release train".into(),
        },
    )
    .await
    .unwrap();
    crate::task_events::set_status_for_test(&env.pool, chat.id, df_core::TaskStatus::Waiting).await;
    crate::chats::archive_chat(
        &env.pool,
        chat.id,
        df_core::Principal::human(df_core::UserId::new(), "Peter"),
    )
    .await
    .unwrap();

    let hits = env.search("release train").await;

    assert!(!hits.is_empty());
    assert!(hits.iter().all(|hit| hit.task_kind == TaskKind::Chat));
}

#[tokio::test]
async fn a_task_without_runs_is_a_task_hit_with_creation_time_creator_and_description() {
    let env = Env::new().await;
    let task = new_task(
        &env.pool,
        env.project,
        env.persona,
        "Plan the next step",
        "Decide about the release train",
    )
    .await;

    let hits = env.search("release train").await;

    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.source, HitSource::Task);
    assert_eq!(hit.run_number, None);
    assert_eq!(hit.author, "Peter");
    assert_eq!(
        hit.text,
        "Plan the next step\nDecide about the release train"
    );
    assert_eq!(hit.task_kind, TaskKind::Task);
    let created: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT created_at FROM tasks WHERE id = $1")
            .bind(task.as_uuid())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(hit.at, created.to_jiff());
}

#[tokio::test]
async fn a_message_hit_carries_the_run_number_the_persona_and_the_whole_message() {
    let env = Env::new().await;
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(env.run.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    let run2 = new_run(&env.pool, env.task, 2).await;
    env.append_to(
        env.task,
        run2,
        vec![(1, chunk("m1", "The cache key was stale"))],
    )
    .await;

    let hits = env.search("cache key").await;

    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.source, HitSource::Message);
    assert_eq!(hit.run_number, Some(2));
    assert_eq!(hit.author, "Linus");
    assert_eq!(hit.text, "The cache key was stale");
}

#[tokio::test]
async fn the_excerpt_marks_the_matched_words_and_is_cut_at_2_kib() {
    let env = Env::new().await;
    let text = format!("{} needle {}", "filler ".repeat(600), "filler ".repeat(600));

    let marked = excerpt(&env.pool, "needle", &text).await.unwrap();

    assert!(marked.contains("[[needle]]"), "{marked}");
    assert!(marked.len() <= EXCERPT_BYTES);
}

/// A database at the schema before the history search migration with one task and run.
async fn before_the_migration() -> (PgPool, ProjectId, TaskId, RunId) {
    let pool = df_test_postgres::empty_pool().await;
    let versions: Vec<_> = crate::MIGRATOR.iter().collect();
    let at = versions
        .iter()
        .position(|m| m.description.contains("history search"))
        .unwrap();
    crate::MIGRATOR
        .run_to(versions[at - 1].version, &pool)
        .await
        .unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
        .await
        .unwrap();
    let (task, run) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id, created_by)
         VALUES ($1, $2, 1, 'DF-1', 'Flaky test', 'user', $3, '{\"kind\":\"system\",\"reason\":\"test\"}')",
    )
    .bind(task)
    .bind(project.as_uuid())
    .bind(persona.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO runs (id, task_id, number) VALUES ($1, $2, 1)")
        .bind(run)
        .bind(task)
        .execute(&pool)
        .await
        .unwrap();
    (
        pool,
        project,
        TaskId::from_uuid(task),
        RunId::from_uuid(run),
    )
}

/// Stores `kind` as event `seq` the way the runtime's events were stored before the migration:
/// plain rows, nothing indexed.
async fn store_old_event(pool: &PgPool, task: TaskId, run: RunId, seq: i64, kind: event::Kind) {
    let event = Event {
        schema_version: 1,
        kind: Some(kind),
        ..Default::default()
    };
    let name = match event.kind {
        Some(event::Kind::UserMessage(_)) => "user_message",
        _ => "agent_message_chunk",
    };
    sqlx::query(
        "INSERT INTO transcript_events (task_id, run_id, seq, occurred_at, kind, payload)
         VALUES ($1, $2, $3, now(), $4, $5)",
    )
    .bind(task.as_uuid())
    .bind(run.as_uuid())
    .bind(seq)
    .bind(name)
    .bind(serde_json::to_value(&event).unwrap())
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn messages_stored_before_the_migration_are_found_as_whole_messages() {
    let (pool, project, task, run) = before_the_migration().await;
    store_old_event(
        &pool,
        task,
        run,
        1,
        user_message("p1", vec![ContentBlock::text("why is the RBE build flaky")]),
    )
    .await;
    store_old_event(
        &pool,
        task,
        run,
        2,
        user_message("p2", vec![ContentBlock::hidden_text("wake-up by mallory")]),
    )
    .await;
    store_old_event(&pool, task, run, 3, chunk("m1", "the RB")).await;
    store_old_event(&pool, task, run, 4, chunk("m1", "E failure")).await;
    store_old_event(&pool, task, run, 5, chunk("m2", "second message")).await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let phrase = search(&pool, project, "\"RBE failure\"", 10).await.unwrap();
    assert_eq!(phrase.len(), 1);
    assert_eq!(phrase[0].text, "the RBE failure");
    assert_eq!(phrase[0].author, "Linus");
    assert_eq!(phrase[0].run_number, Some(1));
    let asked = search(&pool, project, "RBE build", 10).await.unwrap();
    assert_eq!(asked[0].text, "why is the RBE build flaky");
    assert_eq!(asked[0].author, "Peter");
    assert!(
        search(&pool, project, "mallory", 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_thought_is_not_indexed() {
    let env = Env::new().await;

    env.append(vec![(
        1,
        event::Kind::AgentThoughtChunk(df_proto::transcript::v1::AgentThoughtChunk {
            message_id: "t1".into(),
            content: Some(ContentBlock::text("flaky runner")),
        }),
    )])
    .await;

    assert!(env.search("runner").await.is_empty());
}

#[tokio::test]
async fn an_interrupted_message_is_found() {
    let env = Env::new().await;
    env.append(vec![(1, chunk("m1", "the release train left"))])
        .await;
    let mut tx = env.pool.begin().await.unwrap();
    let lock = crate::transcript::lock_run_and_task(&mut tx, env.run, env.task)
        .await
        .unwrap();
    crate::transcript::interrupt_at_run_end(&mut tx, &lock, df_core::RunOutcome::SandboxLost, "")
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let hits = env.search("release train").await;

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].text, "the release train left");
}

#[tokio::test]
async fn an_oversized_message_stored_before_the_migration_does_not_fail_it() {
    let (pool, project, task, run) = before_the_migration().await;
    let log = format!(
        "unique-start {}",
        "lorem ipsum dolor ".repeat(3 * 1024 * 1024 / 18)
    );
    store_old_event(&pool, task, run, 1, chunk("m1", &log)).await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    assert_eq!(
        search(&pool, project, "unique-start", 10)
            .await
            .unwrap()
            .len(),
        1
    );
}

/// Task 5.2, spec `history-search` "Deleted task": a deleted task or chat is excluded from the
/// search, also before its content is purged (the tombstone keeps the title and the transcript
/// items stay stored until the purge).
#[tokio::test]
async fn a_deleted_task_and_chat_are_not_found() {
    let env = Env::new().await;
    let human = || df_core::Principal::human(df_core::UserId::new(), "Peter");
    // The task holds the phrase in its title and in a message.
    sqlx::query("UPDATE tasks SET title = 'RBE failure investigation' WHERE id = $1")
        .bind(env.task.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    env.append(vec![(1, chunk("m1", "Retrying fixed the RBE failure"))])
        .await;
    assert_eq!(
        env.search("RBE failure").await.len(),
        2,
        "the message and the task title"
    );

    // An archived chat that holds the phrase in its topic and its first message.
    let (chat, _) = crate::chats::create_chat(
        &env.pool,
        crate::chats::NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: human(),
            text: "Tell me about the RBE failure".into(),
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE tasks SET title = 'RBE failure chat' WHERE id = $1")
        .bind(chat.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    crate::task_events::set_status_for_test(&env.pool, chat.id, df_core::TaskStatus::Waiting).await;
    crate::chats::archive_chat(&env.pool, chat.id, human())
        .await
        .unwrap();
    assert!(
        env.search("RBE failure")
            .await
            .iter()
            .any(|hit| hit.task_kind == TaskKind::Chat),
        "the live chat is found"
    );

    // Make the task deletable (closed, no non-terminal run) and delete both.
    sqlx::query("UPDATE runs SET state = 'succeeded', ended_at = now() WHERE id = $1")
        .bind(env.run.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(env.task.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    let task_key: df_core::TaskKey =
        sqlx::query_scalar::<_, String>("SELECT key FROM tasks WHERE id = $1")
            .bind(env.task.as_uuid())
            .fetch_one(&env.pool)
            .await
            .unwrap()
            .parse()
            .unwrap();
    let mut tx = env.pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &task_key,
        &human(),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &chat.key,
        &human(),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // The content is still stored (the purge has not run), but the search excludes both.
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM transcript_items WHERE task_id = $1")
            .bind(env.task.as_uuid())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert!(stored > 0, "the transcript items are not purged yet");
    assert!(
        env.search("RBE failure").await.is_empty(),
        "no hit from the deleted task or chat, also before the purge"
    );
}
