//! The task list, task details, runs and the transcript.

use super::*;

#[tokio::test]
async fn lists_tasks_details_runs_usage_and_transcript() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = seed(&pool).await;

    let list = list_task_items(&pool, &TaskFilter::default())
        .await
        .unwrap();
    assert_eq!(
        (list[0].key.to_string().as_str(), list[0].status.as_str()),
        ("DF-1", "queued")
    );
    let detail = get_task_detail_by_key(&pool, "DF-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (detail.project_key.as_str(), detail.issue_number),
        ("DF", Some(7))
    );
    assert_eq!(
        get_task_detail(&pool, task).await.unwrap().unwrap().id,
        detail.id
    );
    assert!(
        get_task_detail_by_key(&pool, "DF-9")
            .await
            .unwrap()
            .is_none()
    );

    let ended = || serde_json::json!({"turnEnded": {}});
    // `insert_event` stores the payload of an item.
    let first = insert_event(&pool, task, run, 1, "turn_ended", ended()).await;
    insert_event(&pool, task, run, 2, "turn_ended", ended()).await;
    insert_event(&pool, task, run, 3, "turn_ended", ended()).await;
    for (input, model) in [(10, "opus"), (20, "opus"), (1, "haiku")] {
        insert_usage(&pool, run, Some(model), input, 5, 2).await;
    }
    insert_usage(&pool, run, None, 0, 0, 0).await;
    insert_usage(&pool, run, None, 0, 0, 0).await;
    let last = insert_event(
        &pool,
        task,
        run,
        4,
        "notice",
        serde_json::json!({"nope": 1}),
    )
    .await;

    let runs = list_runs(&pool, task).await.unwrap();
    assert_eq!(runs.len(), 1);
    let opus = runs[0].usage.iter().find(|u| u.model_id == "opus").unwrap();
    assert_eq!(
        (
            opus.input_tokens,
            opus.output_tokens,
            opus.cache_read_tokens,
            opus.cache_write_tokens
        ),
        (30, 10, 4, 0)
    );
    assert_eq!(runs[0].usage.len(), 2);
    assert_eq!(runs[0].unknown_usage_requests, 2);

    let all = transcript_items_after_id(&pool, task, 0, 100, ToolCallContent::LeftOutUpTo(0))
        .await
        .unwrap();
    assert_eq!(all.len(), 4);
    assert!(all[0].item.is_some());
    assert!(all[3].item.is_none());
    let tail = transcript_items_after_id(&pool, task, first, 100, ToolCallContent::LeftOutUpTo(0))
        .await
        .unwrap();
    assert_eq!(tail.first().map(|e| e.id), Some(first + 1));
    assert_eq!(tail.last().map(|e| e.id), Some(last));
    assert_eq!(
        transcript_items_after_id(&pool, task, 0, 2, ToolCallContent::LeftOutUpTo(0))
            .await
            .unwrap()
            .len(),
        2
    );
    let newest = transcript_revision(&pool, task).await.unwrap();
    let after_second = transcript_items_after_revision(&pool, task, all[1].revision, 100)
        .await
        .unwrap();
    assert_eq!(newest, all[3].revision);
    assert_eq!(after_second.len(), 2);
}

#[tokio::test]
async fn lists_runs_newest_first() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, _) = seed(&pool).await;
    sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, 2, 'succeeded')")
        .bind(Uuid::now_v7())
        .bind(task.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let numbers: Vec<i64> = list_runs(&pool, task)
        .await
        .unwrap()
        .iter()
        .map(|r| r.number)
        .collect();
    assert_eq!(numbers, [2, 1]);
}

/// A memory change of `run`, with the summary in `after` (a delete: in `before`).
async fn insert_change(
    pool: &PgPool,
    project: Uuid,
    run: Uuid,
    memory_id: i64,
    action: &str,
    summary: &str,
) {
    let snapshot = serde_json::json!({"summary": summary});
    // As the writer stores them: the side that does not apply is NULL, not a JSON null.
    let (before, after) = if action == "delete" {
        (Some(snapshot), None)
    } else {
        (None, Some(snapshot))
    };
    sqlx::query(
        "INSERT INTO memory_changes (project_id, memory_id, action, actor_kind, run_id, before, after)
         VALUES ($1, $2, $3, 'agent', $4, $5, $6)",
    )
    .bind(project)
    .bind(memory_id)
    .bind(action)
    .bind(run)
    .bind(before)
    .bind(after)
    .execute(pool)
    .await
    .unwrap();
}

/// The stored memory record of `run`; an empty block is one the run got none with.
async fn insert_context(
    pool: &PgPool,
    run: Uuid,
    block: &str,
    pinned: i32,
    indexed: i32,
    left_out: i32,
) {
    sqlx::query(
        "INSERT INTO run_memory_context (run_id, block, memory_on, pinned, indexed, left_out)
         VALUES ($1, $2, true, $3, $4, $5)",
    )
    .bind(run)
    .bind(block)
    .bind(pinned)
    .bind(indexed)
    .bind(left_out)
    .execute(pool)
    .await
    .unwrap();
}

// The run list loads the memory section of every run in one batch: each run gets only its own
// record and changes, a run with neither shows no section, and one memory changed by two runs is
// grouped per run.
#[tokio::test]
async fn list_runs_loads_the_memory_of_every_run_in_one_batch() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run1) = seed(&pool).await;
    let project: Uuid = sqlx::query_scalar("SELECT project_id FROM tasks WHERE id = $1")
        .bind(task.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut extra = Vec::new();
    for number in 2..=4 {
        let run = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, $3, 'succeeded')",
        )
        .bind(run)
        .bind(task.as_uuid())
        .bind(number)
        .execute(&pool)
        .await
        .unwrap();
        extra.push(run);
    }
    let run2 = extra[0];
    let run3 = extra[1];
    // Run 1: a record with a block and two changes. Run 2: changes only, among them memory 101,
    // which run 1 created. Run 3: a record with an empty block, no changes. Run 4 (extra[2]):
    // neither.
    insert_context(&pool, run1, "the block", 1, 2, 3).await;
    insert_change(&pool, project, run1, 101, "create", "Alpha").await;
    insert_change(&pool, project, run1, 102, "update", "Beta").await;
    insert_change(&pool, project, run2, 101, "update", "Alpha v2").await;
    insert_change(&pool, project, run2, 103, "delete", "Gamma").await;
    insert_context(&pool, run3, "", 0, 1, 0).await;

    let views = list_runs(&pool, task).await.unwrap();
    assert_eq!(views.len(), 4);
    let view = |number: i64| {
        views
            .iter()
            .find(|v| v.number == number)
            .unwrap_or_else(|| panic!("run {number} is missing"))
    };
    let changes = |number: i64| {
        view(number).memory.as_ref().map_or_default(|m| {
            m.changes
                .iter()
                .map(|c| (c.memory.get(), c.label, c.summary.as_str()))
                .collect::<Vec<_>>()
        })
    };

    assert!(
        view(4).memory.is_none(),
        "run 4 got no record and changed nothing"
    );
    let m3 = view(3).memory.as_ref().unwrap();
    assert!(!m3.has_block, "an empty block shows no block dialog");
    assert_eq!((m3.pinned, m3.indexed, m3.left_out), (0, 1, 0));
    assert!(m3.changes.is_empty());
    let m2 = view(2).memory.as_ref().unwrap();
    assert!(!m2.has_block);
    assert_eq!((m2.pinned, m2.indexed, m2.left_out), (0, 0, 0));
    assert_eq!(
        changes(2),
        [
            (101, crate::memories::ChangeLabel::Replaced, "Alpha v2"),
            (103, crate::memories::ChangeLabel::Deleted, "Gamma"),
        ],
        "run 2 gets only its own changes, in the order of its first change"
    );
    let m1 = view(1).memory.as_ref().unwrap();
    assert!(m1.has_block);
    assert_eq!((m1.pinned, m1.indexed, m1.left_out), (1, 2, 3));
    assert_eq!(
        changes(1),
        [
            (101, crate::memories::ChangeLabel::Created, "Alpha"),
            (102, crate::memories::ChangeLabel::Replaced, "Beta"),
        ],
        "memory 101 is grouped per run: run 1 created it, run 2 replaced it"
    );
}

/// Three tasks with chosen times: DF-1 updated last, DF-2 and DF-3 with the same update time,
/// and a creation order (DF-3, DF-1, DF-2) unlike the order of the IDs, so that the sorts
/// and the tie breaker (ID) can be told apart.
async fn seed_sorted_tasks(pool: &PgPool) {
    seed(pool).await;
    let (project, persona): (Uuid, Uuid) =
        sqlx::query_as("SELECT project_id, persona_id FROM tasks")
            .fetch_one(pool)
            .await
            .unwrap();
    for title in ["Second", "Third"] {
        crate::create_task(
            pool,
            crate::NewTask {
                project_id: df_core::ProjectId::from_uuid(project),
                persona_id: df_core::PersonaId::from_uuid(persona),
                title: Some(title.into()),
                description: String::new(),
                issue_number: None,
                created_by: Principal::system("test"),
                parent_id: None,
                depends_on: Vec::new(),
            },
        )
        .await
        .unwrap();
    }
    for (key, created, updated) in [("DF-1", 10, 50), ("DF-2", 20, 20), ("DF-3", 0, 20)] {
        sqlx::query(
            "UPDATE tasks SET created_at = '2026-11-01T00:00:00Z'::timestamptz + make_interval(mins => $2::int),
                              updated_at = '2026-11-01T00:00:00Z'::timestamptz + make_interval(mins => $3::int)
             WHERE key = $1",
        )
        .bind(key)
        .bind(created)
        .bind(updated)
        .execute(pool)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn lists_tasks_in_each_sort_with_a_stable_tie_order() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    seed_sorted_tasks(&pool).await;
    let keys = |sort| {
        let pool = pool.clone();
        async move {
            list_task_items(
                &pool,
                &TaskFilter {
                    sort,
                    ..TaskFilter::default()
                },
            )
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.key.to_string())
            .collect::<Vec<_>>()
        }
    };

    // The default is the last update, newest first.
    assert_eq!(TaskFilter::default().sort, TaskSort::Updated);
    // Every variant, so a sort whose key the query does not know cannot pass: it would fall
    // through to the tie breaker alone (newest ID first).
    for sort in TaskSort::ALL {
        let expected = match sort {
            // DF-2 and DF-3 tie on the update time; the tie breaks by ID, newest first.
            TaskSort::Updated => ["DF-1", "DF-3", "DF-2"],
            TaskSort::UpdatedAsc => ["DF-2", "DF-3", "DF-1"],
            TaskSort::Created => ["DF-2", "DF-1", "DF-3"],
        };
        assert_eq!(keys(sort).await, expected, "{sort:?}");
    }
}

#[tokio::test]
async fn the_sort_keeps_the_status_and_project_filters() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    seed_sorted_tasks(&pool).await;
    let filter = TaskFilter {
        group: Some(StatusSet::Active),
        project_key: Some("DF".into()),
        scope: None,
        sort: TaskSort::UpdatedAsc,
        only_deleted: false,
    };
    let keys: Vec<_> = list_task_items(&pool, &filter)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.key.to_string())
        .collect();
    assert_eq!(keys, ["DF-2", "DF-3", "DF-1"]);
}

#[tokio::test]
async fn filters_tasks_by_status_group_and_project_and_counts_per_project() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, _) = seed(&pool).await;
    sqlx::query("INSERT INTO projects (id, key, name, repo_url, image) VALUES ($1, 'WEB', 'Website', 'https://g/o/w.git', 'img')")
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await
        .unwrap();
    let by = |group, project: Option<&str>| TaskFilter {
        group,
        project_key: project.map(str::to_string),
        ..TaskFilter::default()
    };

    let active = list_task_items(&pool, &by(Some(StatusSet::Active), None))
        .await
        .unwrap();
    let done = list_task_items(&pool, &by(Some(StatusSet::Done), None))
        .await
        .unwrap();
    let web = list_task_items(&pool, &by(None, Some("WEB")))
        .await
        .unwrap();
    let df = list_task_items(&pool, &by(None, Some("DF"))).await.unwrap();
    assert_eq!(
        (active.len(), done.len(), web.len(), df.len()),
        (1, 0, 0, 1)
    );

    crate::task_events::set_status_for_test(&pool, task, TaskStatus::Completed).await;
    let active = list_task_items(&pool, &by(Some(StatusSet::Active), None))
        .await
        .unwrap();
    let done = list_task_items(&pool, &by(Some(StatusSet::Done), None))
        .await
        .unwrap();
    assert_eq!((active.len(), done.len()), (0, 1));

    let counts = list_project_filter_items(&pool, Some(StatusSet::Done))
        .await
        .unwrap();
    let counts: Vec<_> = counts
        .iter()
        .map(|p| (p.key.as_str(), p.task_count))
        .collect();
    assert_eq!(counts, [("DF", 1), ("WEB", 0)]);
    let all = list_project_filter_items(&pool, None).await.unwrap();
    assert_eq!(all[0].task_count, 1);
}

#[tokio::test]
async fn narrower_sets_and_counts_per_project_and_status() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, _) = seed(&pool).await;
    let by = |set| TaskFilter {
        group: Some(set),
        project_key: None,
        ..TaskFilter::default()
    };
    crate::task_events::set_status_for_test(&pool, task, TaskStatus::RateLimited).await;
    let running = list_task_items(&pool, &by(StatusSet::Running))
        .await
        .unwrap();
    let queued = list_task_items(&pool, &by(StatusSet::Queued))
        .await
        .unwrap();
    assert_eq!((running.len(), queued.len()), (1, 0));

    let counts = project_status_counts(&pool).await.unwrap();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].status, TaskStatus::RateLimited);
    assert_eq!(counts[0].count, 1);
}

// --- Section 7.2: deleted tasks are listed only under the Deleted filter ---

/// A project with a persona and one completed task with a terminal run, deleted with
/// `delete_task` as the board member Peter.
async fn deleted_task(pool: &PgPool) -> crate::tasks::TaskRow {
    let key: df_core::ProjectKey = "DF".parse().unwrap();
    let (project, persona) = crate::tasks::tests::seed_project_and_persona(pool, &key, "Linus")
        .await
        .unwrap();
    let task = crate::create_task(
        pool,
        crate::tasks::tests::new_task(project, persona, Some("T")),
    )
    .await
    .unwrap()
    .0;
    crate::task_events::set_status_for_test(pool, task.id, TaskStatus::Completed).await;
    sqlx::query("INSERT INTO runs (id, task_id, number, state, ended_at) VALUES ($1, $2, 1, 'succeeded', now())")
        .bind(Uuid::now_v7())
        .bind(task.id.as_uuid())
        .execute(pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &task.key,
        &Principal::human(df_core::UserId::new(), "Peter"),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    task
}

// Scenario "All filter" and "Deleted filter" (`task-ui`): a deleted task is not listed by the
// default filters; the Deleted filter lists it with its deletion date.
#[tokio::test]
async fn a_deleted_task_is_listed_only_under_the_deleted_filter() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = deleted_task(&pool).await;

    let default = list_task_items(&pool, &TaskFilter::default())
        .await
        .unwrap();
    assert!(default.is_empty(), "{default:?}");
    let done = list_task_items(
        &pool,
        &TaskFilter {
            group: Some(StatusSet::Done),
            ..TaskFilter::default()
        },
    )
    .await
    .unwrap();
    assert!(done.is_empty(), "{done:?}");

    let deleted = list_task_items(
        &pool,
        &TaskFilter {
            only_deleted: true,
            ..TaskFilter::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].key, task.key);
    assert!(
        deleted[0].deleted_at.is_some(),
        "the row shows the deletion date"
    );
}

// Scenario "Deleted subtask in the Deleted filter" and "Deleted subtasks in open rows"
// (`task-ui`): the Deleted filter lists a deleted subtask as its own flat row; the subtasks of
// an open row leave it out.
#[tokio::test]
async fn a_deleted_subtask_is_a_flat_row_only_under_the_deleted_filter() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: df_core::ProjectKey = "DF".parse().unwrap();
    let (project, persona) = crate::tasks::tests::seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let parent = crate::create_task(
        &pool,
        crate::tasks::tests::new_task(project, persona, Some("P")),
    )
    .await
    .unwrap()
    .0;
    let mut input = crate::tasks::tests::new_task(project, persona, Some("S"));
    input.parent_id = Some(parent.id);
    let subtask = crate::create_task(&pool, input).await.unwrap().0;
    for task in [&parent, &subtask] {
        crate::task_events::set_status_for_test(&pool, task.id, TaskStatus::Completed).await;
        sqlx::query("INSERT INTO runs (id, task_id, number, state, ended_at) VALUES ($1, $2, 1, 'succeeded', now())")
            .bind(Uuid::now_v7())
            .bind(task.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
    }
    // The subtask is deleted alone (design D7): its parent stays.
    let mut tx = pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &subtask.key,
        &crate::tasks::tests::human(),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let open_row = list_task_items(
        &pool,
        &TaskFilter {
            scope: Some(ListScope::SubtasksOf(parent.id)),
            ..TaskFilter::default()
        },
    )
    .await
    .unwrap();
    assert!(open_row.is_empty(), "{open_row:?}");
    let parent_row = list_task_items(&pool, &TaskFilter::default())
        .await
        .unwrap();
    assert_eq!(parent_row.len(), 1);
    assert!(
        !parent_row[0].has_subtasks,
        "no disclosure control for a deleted subtask: {parent_row:?}"
    );

    let deleted = list_task_items(
        &pool,
        &TaskFilter {
            only_deleted: true,
            ..TaskFilter::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        deleted.iter().map(|t| t.key.clone()).collect::<Vec<_>>(),
        vec![subtask.key.clone()]
    );
}

// Scenario "Done counter after a deletion" (`task-ui`): the project counters leave out deleted
// tasks.
#[tokio::test]
async fn the_project_counters_exclude_deleted_tasks() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = deleted_task(&pool).await;
    let _ = task;

    let counts = list_project_filter_items(&pool, None).await.unwrap();
    assert_eq!(counts[0].task_count, 0, "{counts:?}");
    let status_counts = project_status_counts(&pool).await.unwrap();
    assert!(status_counts.is_empty(), "{status_counts:?}");
}

// --- `lazy-tool-call-content`: the list reads leave the content of tool calls out ---

/// A finished tool call with input, output, content and a location, as the runtime stores it.
/// `truncated` and a factory `origin` are set so the stripping test can assert they survive.
fn finished_call(title: &str) -> serde_json::Value {
    serde_json::json!({"toolCall": {"toolCallId": "c1", "title": title,
        "kind": "TOOL_KIND_EXECUTE", "status": "TOOL_CALL_STATUS_COMPLETED",
        "rawInputJson": "{\"command\":\"cargo test\"}",
        "content": [{"content": {"text": {"text": "41 passed"}}}],
        "rawOutputJson": "{\"exit\":0}",
        "locations": [{"path": "src/lib.rs", "line": 7}],
        "truncated": true, "origin": "TOOL_ORIGIN_FACTORY"}})
}

/// The decoded tool call of `item`; panics if the item is none or not a tool call.
fn tool_call_of(item: &TranscriptItem) -> &df_proto::transcript::v1::ToolCall {
    let Some(df_proto::transcript::v1::item::Kind::ToolCall(call)) =
        item.item.as_ref().and_then(|item| item.kind.as_ref())
    else {
        panic!("not a decodable tool call: {item:?}");
    };
    call
}

/// The decoded agent message of `item`; panics if the item is none or not one.
fn agent_message_of(item: &TranscriptItem) -> &df_proto::transcript::v1::AgentMessage {
    let Some(df_proto::transcript::v1::item::Kind::AgentMessage(message)) =
        item.item.as_ref().and_then(|item| item.kind.as_ref())
    else {
        panic!("not a decodable agent message: {item:?}");
    };
    message
}

/// Writes `event` with `store_event` from inside a read callback, so a call changes while the
/// transcript is read, with the production write semantics (the update merges into the call by
/// its toolCallId and gets a new revision from the writer). Blocks, so the test runs on a
/// multi-thread runtime.
fn store_event_during_read(
    pool: &PgPool,
    task: TaskId,
    run: Uuid,
    seq: u64,
    event: df_proto::transcript::v1::Event,
) {
    tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(async {
            crate::transcript::testing::store_event(
                pool,
                task,
                df_core::RunId::from_uuid(run),
                seq,
                event,
            )
            .await
            .unwrap();
        });
    });
}

// A tool call with a revision up to the content limit is read without its content: the page and
// a stream that folds the items the client has do not read what they do not show. Title, kind,
// status, locations, `truncated` and `origin` stay, and the item still decodes.
#[tokio::test]
async fn a_tool_call_up_to_the_revision_is_read_without_its_content() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = seed(&pool).await;
    insert_event(&pool, task, run, 1, "tool_call", finished_call("Run tests")).await;
    let stored = transcript_items_after_id(&pool, task, 0, 100, ToolCallContent::LeftOutUpTo(0))
        .await
        .unwrap();
    let revision = stored[0].revision;

    let items =
        transcript_items_after_id(&pool, task, 0, 100, ToolCallContent::LeftOutUpTo(revision))
            .await
            .unwrap();

    let call = tool_call_of(&items[0]);
    assert!(call.content.is_empty(), "content left out: {call:?}");
    assert!(
        call.raw_input_json.is_empty(),
        "raw input left out: {call:?}"
    );
    assert!(
        call.raw_output_json.is_empty(),
        "raw output left out: {call:?}"
    );
    assert_eq!(call.title, "Run tests");
    assert_eq!(
        call.kind,
        df_proto::transcript::v1::ToolKind::Execute as i32
    );
    assert_eq!(
        call.status,
        df_proto::transcript::v1::ToolCallStatus::Completed as i32
    );
    assert_eq!(call.locations.len(), 1);
    assert_eq!(call.locations[0].path, "src/lib.rs");
    assert!(call.truncated, "truncated survives the stripping: {call:?}");
    assert_eq!(
        call.origin,
        df_proto::transcript::v1::ToolOrigin::Factory as i32,
        "origin survives the stripping: {call:?}"
    );
}

// A tool call with a revision above the content limit keeps its content: a stream morphs a row
// that changed since the client's cursor with it.
#[tokio::test]
async fn a_tool_call_above_the_revision_keeps_its_content() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = seed(&pool).await;
    insert_event(&pool, task, run, 1, "tool_call", finished_call("Run tests")).await;
    insert_event(
        &pool,
        task,
        run,
        2,
        "tool_call",
        finished_call("Read values.yaml"),
    )
    .await;
    let stored = transcript_items_after_id(&pool, task, 0, 100, ToolCallContent::LeftOutUpTo(0))
        .await
        .unwrap();
    let first = stored[0].revision;

    let items = transcript_items_after_id(&pool, task, 0, 100, ToolCallContent::LeftOutUpTo(first))
        .await
        .unwrap();

    let call = tool_call_of(&items[1]);
    assert_eq!(call.content.len(), 1, "content kept: {call:?}");
    assert_eq!(call.raw_input_json, "{\"command\":\"cargo test\"}");
    assert_eq!(call.raw_output_json, "{\"exit\":0}");
}

// A `create_task` call keeps its content whatever the revision: the page titles the task it
// created from the input and the output. A call without a title keeps it too (the title
// comparison is NULL, so the content stays).
#[tokio::test]
async fn a_create_task_call_and_a_call_without_a_title_keep_their_content() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = seed(&pool).await;
    insert_event(
        &pool,
        task,
        run,
        1,
        "tool_call",
        finished_call("mcp__factory__create_task"),
    )
    .await;
    insert_event(
        &pool,
        task,
        run,
        2,
        "tool_call",
        serde_json::json!({"toolCall": {"toolCallId": "c2",
            "status": "TOOL_CALL_STATUS_COMPLETED",
            "content": [{"content": {"text": {"text": "41 passed"}}}]}}),
    )
    .await;

    let items = transcript_items_after_id(&pool, task, 0, 100, ToolCallContent::LeftOut)
        .await
        .unwrap();

    let created = tool_call_of(&items[0]);
    assert_eq!(
        created.content.len(),
        1,
        "a create_task call keeps its content: {created:?}"
    );
    assert!(!created.raw_input_json.is_empty());
    let untitled = tool_call_of(&items[1]);
    assert_eq!(
        untitled.content.len(),
        1,
        "a call without a title keeps its content: {untitled:?}"
    );
}

// Messages and thoughts are not tool calls: their content is read whatever the revision.
#[tokio::test]
async fn messages_and_thoughts_are_read_unchanged() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = seed(&pool).await;
    insert_event(
        &pool,
        task,
        run,
        1,
        "agent_message",
        serde_json::json!({"agentMessage": {"messageId": "m1",
            "content": [{"text": {"text": "done"}}]}}),
    )
    .await;
    insert_event(
        &pool,
        task,
        run,
        2,
        "thought",
        serde_json::json!({"thought": {"messageId": "t1",
            "content": [{"text": {"text": "hmm"}}]}}),
    )
    .await;

    let items = transcript_items_after_id(&pool, task, 0, 100, ToolCallContent::LeftOut)
        .await
        .unwrap();

    assert_eq!(agent_message_of(&items[0]).content.len(), 1);
    let Some(df_proto::transcript::v1::item::Kind::Thought(thought)) =
        items[1].item.as_ref().and_then(|item| item.kind.as_ref())
    else {
        panic!("not a decodable thought: {:?}", items[1]);
    };
    assert_eq!(thought.content.len(), 1);
}

// `read_transcript` applies the content limit to its first read only.
#[tokio::test]
async fn read_transcript_leaves_the_tool_call_content_out_of_its_first_read() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = seed(&pool).await;
    insert_event(&pool, task, run, 1, "tool_call", finished_call("Run tests")).await;
    insert_event(
        &pool,
        task,
        run,
        2,
        "agent_message",
        serde_json::json!({"agentMessage": {"messageId": "m1",
            "content": [{"text": {"text": "done"}}]}}),
    )
    .await;

    let mut read = Vec::new();
    read_transcript(&pool, task, 100, ToolCallContent::LeftOut, |item| {
        read.push(item.clone());
    })
    .await
    .unwrap();

    assert_eq!(read.len(), 2);
    assert!(
        tool_call_of(&read[0]).content.is_empty(),
        "the first read leaves the content out"
    );
    assert_eq!(agent_message_of(&read[1]).content.len(), 1);
}

/// The `ToolCall` event of the call the mid-read test changes, as the runtime writes it: turn
/// `t1`, toolCallId `c1`, with the content the first read leaves out.
fn call_event() -> df_proto::transcript::v1::Event {
    use df_proto::transcript::v1::ToolCallContent as CallContent;
    use df_proto::transcript::v1::{
        ContentBlock, Event, ToolCall, ToolCallStatus, ToolKind, event::Kind, tool_call_content,
    };

    Event {
        schema_version: 1,
        turn_id: "t1".into(),
        kind: Some(Kind::ToolCall(ToolCall {
            tool_call_id: "c1".into(),
            title: "Run tests".into(),
            kind: ToolKind::Execute.into(),
            status: ToolCallStatus::Completed.into(),
            content: vec![CallContent {
                kind: Some(tool_call_content::Kind::Content(ContentBlock::text(
                    "41 passed",
                ))),
            }],
            raw_input_json: "{\"command\":\"cargo test\"}".into(),
            raw_output_json: "{\"exit\":0}".into(),
            ..Default::default()
        })),
        ..Default::default()
    }
}

/// The `ToolCallUpdate` event that changes the call mid-read: new content, raw input and raw
/// output, so the second delivery is provably the changed call.
fn call_update_event() -> df_proto::transcript::v1::Event {
    use df_proto::transcript::v1::ToolCallContent as CallContent;
    use df_proto::transcript::v1::{
        ContentBlock, Event, ToolCallContentList, ToolCallUpdate, event::Kind, tool_call_content,
    };

    Event {
        schema_version: 1,
        turn_id: "t1".into(),
        kind: Some(Kind::ToolCallUpdate(ToolCallUpdate {
            tool_call_id: "c1".into(),
            content: Some(ToolCallContentList {
                items: vec![CallContent {
                    kind: Some(tool_call_content::Kind::Content(ContentBlock::text(
                        "42 passed",
                    ))),
                }],
            }),
            raw_input_json: Some("{\"command\":\"cargo test --workspace\"}".into()),
            raw_output_json: Some("{\"exit\":0,\"tests\":42}".into()),
            ..Default::default()
        })),
        ..Default::default()
    }
}

// A call that changes while the transcript is read is handed over again by the second read
// (ADR-0079), with its content: the second read applies no content limit, even when the new
// revision is at or below the limit of the first read. The call and its update are written with
// `store_event`, as the runtime writes them: the update merges into the call by its toolCallId
// and gets its revision from the writer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_changed_during_the_read_is_delivered_again_with_its_content() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = seed(&pool).await;
    let call = crate::transcript::testing::store_event(
        &pool,
        task,
        df_core::RunId::from_uuid(run),
        1,
        call_event(),
    )
    .await
    .unwrap()
    .expect("the call is a new item");
    insert_event(
        &pool,
        task,
        run,
        2,
        "agent_message",
        serde_json::json!({"agentMessage": {"messageId": "m1",
            "content": [{"text": {"text": "done"}}]}}),
    )
    .await;

    // The update lands from the callback, after the first read has delivered the call.
    let pool2 = pool.clone();
    let mut deliveries: Vec<df_proto::transcript::v1::ToolCall> = Vec::new();
    let mut others = 0;
    read_transcript(&pool, task, 100, ToolCallContent::LeftOut, |item| {
        if item.id == call {
            deliveries.push(tool_call_of(item).clone());
            if deliveries.len() == 1 {
                store_event_during_read(&pool2, task, run, 3, call_update_event());
            }
        } else {
            others += 1;
        }
    })
    .await
    .unwrap();

    assert_eq!(others, 1, "the unchanged message is delivered once");
    assert_eq!(
        deliveries.len(),
        2,
        "the changed call is handed over twice: {deliveries:?}"
    );
    let first = &deliveries[0];
    assert!(
        first.content.is_empty()
            && first.raw_input_json.is_empty()
            && first.raw_output_json.is_empty(),
        "the first read leaves the content out: {first:?}"
    );
    let second = &deliveries[1];
    assert_eq!(
        second.content.len(),
        1,
        "the second read delivers the content: {second:?}"
    );
    assert_eq!(
        second.raw_input_json, "{\"command\":\"cargo test --workspace\"}",
        "the second read delivers the raw input of the changed call: {second:?}"
    );
    assert_eq!(
        second.raw_output_json, "{\"exit\":0,\"tests\":42}",
        "the second read delivers the raw output: {second:?}"
    );
}

// The detail of a deleted task carries its deletion time and deleter, and a link to a deleted
// parent is marked (`task-retention` 7.1, 7.3).
#[tokio::test]
async fn the_detail_of_a_deleted_task_names_the_deletion_and_marks_a_deleted_parent() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: df_core::ProjectKey = "DF".parse().unwrap();
    let (project, persona) = crate::tasks::tests::seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let parent = crate::create_task(
        &pool,
        crate::tasks::tests::new_task(project, persona, Some("P")),
    )
    .await
    .unwrap()
    .0;
    let mut input = crate::tasks::tests::new_task(project, persona, Some("S"));
    input.parent_id = Some(parent.id);
    let subtask = crate::create_task(&pool, input).await.unwrap().0;
    for task in [&parent, &subtask] {
        crate::task_events::set_status_for_test(&pool, task.id, TaskStatus::Completed).await;
        sqlx::query("INSERT INTO runs (id, task_id, number, state, ended_at) VALUES ($1, $2, 1, 'succeeded', now())")
            .bind(Uuid::now_v7())
            .bind(task.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
    }
    let mut tx = pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &parent.key,
        &Principal::human(df_core::UserId::new(), "Peter"),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let detail = get_task_detail(&pool, subtask.id).await.unwrap().unwrap();
    assert!(detail.deleted);
    assert!(detail.deleted_at.is_some());
    assert_eq!(detail.deleted_by_name.as_deref(), Some("Peter"));
    assert!(detail.parent_deleted, "{detail:?}");
    let parent_detail = get_task_detail(&pool, parent.id).await.unwrap().unwrap();
    assert!(!parent_detail.parent_deleted);
}
