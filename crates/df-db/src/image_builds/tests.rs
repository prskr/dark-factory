//! Tests of the image build queries, the migration `20261215000001_image_builds` and the build
//! retention queries (change `image-build-retention`).

use std::time::Duration;

use df_core::{ImageBuildState, Principal, ProjectId, ProjectKey, RunId, UserId};
use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;
use sqlx::error::DatabaseError;
use uuid::Uuid;

use super::*;
use crate::tasks::create_task;
use crate::tasks::tests::{new_task, seed_project_and_persona};

const MIGRATION_VERSION: i64 = 20_261_215_000_001;

fn jane() -> Principal {
    Principal::human(UserId::new(), "Jane Doe")
}

async fn project(pool: &PgPool, key: &str) -> ProjectId {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image_source) \
         VALUES ($1, $2, $2, 'https://forge.example.test/df.git', 'build')",
    )
    .bind(id)
    .bind(key)
    .execute(pool)
    .await
    .unwrap();
    id.into()
}

async fn start(pool: &PgPool, project: ProjectId) -> ImageBuild {
    let principal = jane();
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    start_build(pool, actor, project).await.unwrap()
}

async fn state(pool: &PgPool, id: ImageBuildId) -> ImageBuildState {
    get_build(pool, id).await.unwrap().unwrap().state
}

/// The default build retention (design D7).
const RETENTION_SECONDS: u64 = 604_800;

/// Inserts a build directly: `state`, finished `ago_days` days ago (`None`: still active), with
/// `digest` and `image_ref`.
async fn build_with(
    pool: &PgPool,
    project: ProjectId,
    state: &str,
    ago_days: Option<i64>,
    digest: Option<&str>,
    image_ref: Option<&str>,
) -> ImageBuild {
    let id = ImageBuildId::new();
    sqlx::query(
        "INSERT INTO image_builds (id, project_id, number, state, digest, image_ref, created_by, \
         finished_at) \
         VALUES ($1, $2, \
                 (SELECT COALESCE(MAX(number), 0) + 1 FROM image_builds WHERE project_id = $2), \
                 $3, $4, $5, 'test', \
                 CASE WHEN $6::bigint IS NULL THEN NULL \
                      ELSE now() - $6::bigint * interval '1 day' END)",
    )
    .bind(id.as_uuid())
    .bind(project.as_uuid())
    .bind(state)
    .bind(digest)
    .bind(image_ref)
    .bind(ago_days)
    .execute(pool)
    .await
    .unwrap();
    get_build(pool, id).await.unwrap().unwrap()
}

/// A run of a task of a second project that pins `image` as its `runs.image`; returned so the
/// test can end it.
async fn run_pinning(pool: &PgPool, image: &str) -> RunId {
    let key: ProjectKey = "HL".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Linus").await.unwrap();
    let (task, _) = create_task(pool, new_task(project_id, persona_id, Some("T")))
        .await
        .unwrap();
    let run_id = RunId::new();
    sqlx::query(
        "INSERT INTO runs (id, task_id, number, state, image) \
         VALUES ($1, $2, 1, 'running', $3)",
    )
    .bind(run_id.as_uuid())
    .bind(task.id.as_uuid())
    .bind(image)
    .execute(pool)
    .await
    .unwrap();
    run_id
}

async fn end_run(pool: &PgPool, run: RunId) {
    sqlx::query("UPDATE runs SET state = 'succeeded', ended_at = now() WHERE id = $1")
        .bind(run.as_uuid())
        .execute(pool)
        .await
        .unwrap();
}

fn due_ids(builds: &[ImageBuild]) -> Vec<ImageBuildId> {
    builds.iter().map(|b| b.id).collect()
}

#[tokio::test]
async fn the_migration_keeps_existing_projects_on_their_image() {
    let pool = df_test_postgres::empty_pool().await;
    for migration in crate::MIGRATOR
        .iter()
        .filter(|m| m.version < MIGRATION_VERSION && m.migration_type.is_up_migration())
    {
        sqlx::raw_sql(migration.sql.clone())
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image) \
         VALUES ($1, 'DF', 'DF', 'https://forge.example.test/df.git', 'img:1')",
    )
    .bind(Uuid::now_v7())
    .execute(&pool)
    .await
    .unwrap();
    let ours = crate::MIGRATOR
        .iter()
        .find(|m| m.version == MIGRATION_VERSION)
        .expect("the migration exists");
    sqlx::raw_sql(ours.sql.clone())
        .execute(&pool)
        .await
        .unwrap();

    let (source, image): (String, Option<String>) =
        sqlx::query_as("SELECT image_source, image FROM projects WHERE key = 'DF'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (source.as_str(), image.as_deref()),
        ("image", Some("img:1"))
    );
}

#[tokio::test]
async fn the_migration_protects_repository_configuration_of_stored_policies_first() {
    let pool = df_test_postgres::empty_pool().await;
    for migration in crate::MIGRATOR
        .iter()
        .filter(|m| m.version < MIGRATION_VERSION && m.migration_type.is_up_migration())
    {
        sqlx::raw_sql(migration.sql.clone())
            .execute(&pool)
            .await
            .unwrap();
    }
    for (key, globs) in [
        ("DF", vec!["deploy/**"]),
        ("HL", vec!["CODEOWNERS", ".dark-factory/**"]),
    ] {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO projects (id, key, name, repo_url, image) \
             VALUES ($1, $2, $2, 'https://forge.example.test/df.git', 'img')",
        )
        .bind(id)
        .bind(key)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO project_push_policies (project_id, protected_globs, protected_mode, \
                 secret_mode, size_mode, max_blob_bytes) \
             VALUES ($1, $2, 'reject', 'approval', 'approval', 1024)",
        )
        .bind(id)
        .bind(globs)
        .execute(&pool)
        .await
        .unwrap();
    }
    let ours = crate::MIGRATOR
        .iter()
        .find(|m| m.version == MIGRATION_VERSION)
        .expect("the migration exists");
    sqlx::raw_sql(ours.sql.clone())
        .execute(&pool)
        .await
        .unwrap();

    let rows: Vec<(String, Vec<String>, String)> = sqlx::query_as(
        "SELECT p.key, pp.protected_globs, pp.protected_mode FROM project_push_policies pp \
         JOIN projects p ON p.id = pp.project_id ORDER BY p.key",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            (
                "DF".into(),
                vec![".dark-factory/**".into(), "deploy/**".into()],
                "reject".into()
            ),
            (
                "HL".into(),
                vec!["CODEOWNERS".into(), ".dark-factory/**".into()],
                "reject".into()
            ),
        ]
    );
}

#[tokio::test]
async fn log_chunks_are_compressed_with_lz4() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;

    let compression: String = sqlx::query_scalar(
        "SELECT attcompression::text FROM pg_attribute \
         WHERE attrelid = 'image_build_logs'::regclass AND attname = 'chunk'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(compression, "l");
}

#[tokio::test]
async fn the_check_rejects_an_image_source_without_a_reference() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;

    let err = sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image_source) \
         VALUES ($1, 'DF', 'DF', 'https://forge.example.test/df.git', 'image')",
    )
    .bind(Uuid::now_v7())
    .execute(&pool)
    .await
    .unwrap_err();

    assert!(
        err.as_database_error()
            .is_some_and(DatabaseError::is_check_violation),
        "{err}"
    );
}

#[tokio::test]
async fn build_numbers_count_per_project_from_one() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let hl = project(&pool, "HL").await;

    let numbers = [
        start(&pool, df).await.number,
        start(&pool, df).await.number,
        start(&pool, hl).await.number,
    ];

    assert_eq!(numbers, [1, 2, 1]);
}

#[tokio::test]
async fn build_numbers_are_unique_per_project() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let build = start(&pool, df).await;

    let err = sqlx::query(
        "INSERT INTO image_builds (id, project_id, number, created_by) VALUES ($1, $2, $3, 'x')",
    )
    .bind(Uuid::now_v7())
    .bind(df.as_uuid())
    .bind(build.number)
    .execute(&pool)
    .await
    .unwrap_err();

    assert!(
        err.as_database_error()
            .is_some_and(DatabaseError::is_unique_violation),
        "{err}"
    );
}

#[tokio::test]
async fn starting_a_build_cancels_the_running_one_of_the_project_only() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let hl = project(&pool, "HL").await;
    let old = start(&pool, df).await;
    let other = start(&pool, hl).await;
    dispatch_queued(&pool, None).await.unwrap();
    assert!(mark_running(&pool, old.id).await.unwrap());

    let new = start(&pool, df).await;

    assert_eq!(state(&pool, old.id).await, ImageBuildState::Cancelled);
    assert_eq!(state(&pool, new.id).await, ImageBuildState::Queued);
    assert_eq!(state(&pool, other.id).await, ImageBuildState::Preparing);
}

/// The `image_build.cancel` entries as (resource, details, actor name).
async fn cancel_entries(pool: &PgPool) -> Vec<(String, serde_json::Value, String)> {
    sqlx::query_as(
        "SELECT resource_id, details, actor ->> 'display_name' FROM audit_log
         WHERE action = 'image_build.cancel' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_build_cancelled_by_a_newer_build_is_audited_with_the_project_number_and_member() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let old = start(&pool, df).await;

    start(&pool, df).await;

    let entries = cancel_entries(&pool).await;
    assert_eq!(entries.len(), 1, "{entries:?}");
    let (resource, details, actor) = &entries[0];
    assert_eq!(resource, "DF#1");
    assert_eq!(details["project"], "DF");
    assert_eq!(details["number"], 1);
    assert_eq!(details["id"], serde_json::json!(old.id));
    assert_eq!(actor, "Jane Doe");
}

#[tokio::test]
async fn every_build_a_newer_build_cancels_gets_one_audit_entry() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    start(&pool, df).await;
    start(&pool, df).await;
    start(&pool, df).await;

    let resources: Vec<String> = cancel_entries(&pool)
        .await
        .into_iter()
        .map(|(resource, _, _)| resource)
        .collect();
    assert_eq!(resources, ["DF#1", "DF#2"]);
}

#[tokio::test]
async fn a_build_records_who_started_it_and_is_audited() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;

    let build = start(&pool, df).await;

    assert_eq!(build.created_by, "Jane Doe");
    let (action, resource): (String, String) =
        sqlx::query_as("SELECT action, resource_id FROM audit_log")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (action.as_str(), resource.as_str()),
        ("image_build.start", "DF#1")
    );
}

#[tokio::test]
async fn cancelling_marks_the_build_cancelled_once_and_audits_it() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let build = start(&pool, df).await;
    let principal = jane();
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };

    assert!(cancel_build(&pool, actor, build.id).await.unwrap());
    assert!(!cancel_build(&pool, actor, build.id).await.unwrap());

    assert_eq!(state(&pool, build.id).await, ImageBuildState::Cancelled);
    let cancels: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'image_build.cancel'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cancels, 1);
}

#[tokio::test]
async fn the_instance_limit_keeps_further_builds_queued_in_order() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let mut builds = Vec::new();
    for key in ["AA", "BB", "CC"] {
        let p = project(&pool, key).await;
        builds.push(start(&pool, p).await);
    }

    let first = dispatch_queued(&pool, Some(2)).await.unwrap();
    assert_eq!(
        first.iter().map(|b| b.id).collect::<Vec<_>>(),
        [builds[0].id, builds[1].id]
    );
    assert!(dispatch_queued(&pool, Some(2)).await.unwrap().is_empty());

    finish_build(
        &pool,
        builds[0].id,
        &BuildOutcome::Failed { reason: "x".into() },
    )
    .await
    .unwrap();
    let next = dispatch_queued(&pool, Some(2)).await.unwrap();
    assert_eq!(
        next.iter().map(|b| b.id).collect::<Vec<_>>(),
        [builds[2].id]
    );
}

#[tokio::test]
async fn a_cancelled_preparing_build_does_not_move_to_running() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let build = start(&pool, df).await;
    dispatch_queued(&pool, None).await.unwrap();
    start(&pool, df).await;

    assert!(!mark_running(&pool, build.id).await.unwrap());
    assert!(
        !finish_build(
            &pool,
            build.id,
            &BuildOutcome::Failed {
                reason: "late".into()
            }
        )
        .await
        .unwrap()
    );
    assert_eq!(state(&pool, build.id).await, ImageBuildState::Cancelled);
}

#[tokio::test]
async fn a_stale_preparing_build_fails_and_a_fresh_one_stays() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let stale = start(&pool, project(&pool, "AA").await).await;
    let fresh = start(&pool, project(&pool, "BB").await).await;
    dispatch_queued(&pool, None).await.unwrap();
    sqlx::query(
        "UPDATE image_builds SET heartbeat_at = now() - interval '5 minutes' WHERE id = $1",
    )
    .bind(stale.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    let failed = fail_stale_preparing(&pool, Timestamp::now() - SignedDuration::from_mins(2))
        .await
        .unwrap();

    assert_eq!(failed, [stale.id]);
    assert_eq!(state(&pool, fresh.id).await, ImageBuildState::Preparing);
}

#[tokio::test]
async fn the_decisive_build_ignores_cancelled_builds() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    assert!(decisive_build(&pool, df).await.unwrap().is_none());
    let five = start(&pool, df).await;
    dispatch_queued(&pool, None).await.unwrap();
    record_context(&pool, five.id, "ab12", "registry.example.org/df/df:ab12-1")
        .await
        .unwrap();
    mark_running(&pool, five.id).await.unwrap();
    finish_build(
        &pool,
        five.id,
        &BuildOutcome::Succeeded {
            digest: "sha256:9f".into(),
        },
    )
    .await
    .unwrap();
    let six = start(&pool, df).await;
    let principal = jane();
    cancel_build(
        &pool,
        Actor {
            principal: &principal,
            roles: &[],
        },
        six.id,
    )
    .await
    .unwrap();

    let decisive = decisive_build(&pool, df).await.unwrap().unwrap();

    assert_eq!(decisive.id, five.id);
    assert_eq!(
        decisive.digest_reference().as_deref(),
        Some("registry.example.org/df/df:ab12-1@sha256:9f")
    );
}

#[tokio::test]
async fn a_failed_build_after_a_success_gives_no_image() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let one = start(&pool, df).await;
    dispatch_queued(&pool, None).await.unwrap();
    record_context(&pool, one.id, "ab12", "r/df:ab12-1")
        .await
        .unwrap();
    mark_running(&pool, one.id).await.unwrap();
    finish_build(
        &pool,
        one.id,
        &BuildOutcome::Succeeded {
            digest: "sha256:9f".into(),
        },
    )
    .await
    .unwrap();
    let two = start(&pool, df).await;
    dispatch_queued(&pool, None).await.unwrap();
    finish_build(
        &pool,
        two.id,
        &BuildOutcome::Failed {
            reason: "boom".into(),
        },
    )
    .await
    .unwrap();

    assert_eq!(
        decisive_build(&pool, df)
            .await
            .unwrap()
            .and_then(|build| build.digest_reference()),
        None
    );
    assert_eq!(
        decisive_build(&pool, df)
            .await
            .unwrap()
            .unwrap()
            .failure_reason
            .as_deref(),
        Some("boom")
    );
}

#[tokio::test]
async fn the_log_keeps_the_last_ten_mebibytes_and_counts_what_it_dropped() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let build = start(&pool, project(&pool, "DF").await).await;
    let chunk = "x".repeat(64 * 1024);

    // 15 MiB in chunks of 64 KiB.
    for _ in 0..240 {
        append_log(&pool, build.id, LogContainer::Builder, &chunk)
            .await
            .unwrap();
    }

    let stored: i64 = list_log(&pool, build.id, 0, 10_000)
        .await
        .unwrap()
        .iter()
        .map(|c| i64::try_from(c.text.len()).unwrap())
        .sum();
    assert_eq!(stored, LOG_CAP_BYTES);
    let dropped = get_build(&pool, build.id)
        .await
        .unwrap()
        .unwrap()
        .log_dropped_bytes;
    assert_eq!(dropped, 5 * 1024 * 1024);
}

#[tokio::test]
async fn the_log_position_counts_lines_up_to_a_chunk_and_names_the_last_container() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let build = start(&pool, project(&pool, "DF").await).await;
    append_log(&pool, build.id, LogContainer::Builder, "a\nb\n")
        .await
        .unwrap();
    append_log(&pool, build.id, LogContainer::Pusher, "c\n")
        .await
        .unwrap();
    let chunks = list_log(&pool, build.id, 0, 10).await.unwrap();

    let position = |upto| log_position(&pool, build.id, upto);

    assert_eq!(
        position(chunks[0].id).await.unwrap(),
        LogPosition {
            lines: 2,
            last_container: Some(LogContainer::Builder)
        }
    );
    assert_eq!(
        position(chunks[1].id).await.unwrap(),
        LogPosition {
            lines: 3,
            last_container: Some(LogContainer::Pusher)
        }
    );
    assert_eq!(
        position(0).await.unwrap(),
        LogPosition {
            lines: 0,
            last_container: None
        }
    );
}

#[tokio::test]
async fn only_one_follower_holds_a_build_and_the_next_one_takes_over_when_it_is_gone() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let build = start(&pool, project(&pool, "DF").await).await;
    let other = start(&pool, project(&pool, "HL").await).await;

    let first = try_follow(&pool, build.id).await.unwrap();
    assert!(first.is_some());
    assert!(try_follow(&pool, build.id).await.unwrap().is_none());
    // Another build is independent.
    assert!(try_follow(&pool, other.id).await.unwrap().is_some());

    drop(first);
    let mut taken = None;
    // The server notices the closed connection a moment later.
    for _ in 0..50 {
        taken = try_follow(&pool, build.id).await.unwrap();
        if taken.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(taken.is_some());
}

#[tokio::test]
async fn resetting_the_log_clears_it_and_keeps_other_builds() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let a = start(&pool, project(&pool, "AA").await).await;
    let b = start(&pool, project(&pool, "BB").await).await;
    append_log(&pool, a.id, LogContainer::Builder, "a\n")
        .await
        .unwrap();
    append_log(&pool, b.id, LogContainer::Pusher, "b\n")
        .await
        .unwrap();

    reset_log(&pool, a.id).await.unwrap();

    assert!(list_log(&pool, a.id, 0, 10).await.unwrap().is_empty());
    let kept = list_log(&pool, b.id, 0, 10).await.unwrap();
    assert_eq!((kept.len(), kept[0].container), (1, LogContainer::Pusher));
}

// Build retention (change `image-build-retention`), one test per scenario of the spec
// "Build retention" and "Images in use are kept", at the query level.

#[tokio::test]
async fn an_old_replaced_build_is_due_and_loses_its_log_and_image() {
    // "Old failed build": builds 1 (succeeded), 2 (failed), 3 (succeeded), all 8 days old.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let one = build_with(
        &pool,
        df,
        "succeeded",
        Some(8),
        Some("sha256:aa"),
        Some("registry.example.org/df/df:ab12-1"),
    )
    .await;
    let two = build_with(
        &pool,
        df,
        "failed",
        Some(8),
        None,
        Some("registry.example.org/df/df:ab12-2"),
    )
    .await;
    let three = build_with(
        &pool,
        df,
        "succeeded",
        Some(8),
        Some("sha256:cc"),
        Some("registry.example.org/df/df:ab12-3"),
    )
    .await;
    append_log(&pool, one.id, LogContainer::Builder, "one\n")
        .await
        .unwrap();
    append_log(&pool, two.id, LogContainer::Builder, "two\n")
        .await
        .unwrap();

    let due = due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
        .await
        .unwrap();
    assert_eq!(due_ids(&due), [one.id, two.id], "build 3 is kept");

    // The scan deletes each due log; build 2 has no digest, so only build 1 has an image due.
    assert!(delete_log(&pool, one.id).await.unwrap());
    assert!(delete_log(&pool, two.id).await.unwrap());
    let due = due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
        .await
        .unwrap();
    assert_eq!(due_ids(&due), [one.id], "only the image of build 1 is left");

    assert!(record_image_deleted(&pool, one.id).await.unwrap());
    assert!(
        due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
            .await
            .unwrap()
            .is_empty()
    );

    // The builds stay in the build list, and build 1 records both deletes.
    assert_eq!(list_builds(&pool, df).await.unwrap().len(), 3);
    let one = get_build(&pool, one.id).await.unwrap().unwrap();
    assert!(one.log_deleted_at.is_some());
    assert!(one.image_deleted_at.is_some());
    assert!(list_log(&pool, one.id, 0, 10).await.unwrap().is_empty());
    assert_eq!(three.state, ImageBuildState::Succeeded);
}

#[tokio::test]
async fn a_deleted_log_stores_no_further_chunks() {
    // Design D2: once retention deleted the log, a follower that still reads the survived pod
    // stores nothing and announces nothing; the log stays empty and the marker stays set.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let build = start(&pool, project(&pool, "DF").await).await;
    append_log(&pool, build.id, LogContainer::Builder, "before\n")
        .await
        .unwrap();
    assert!(delete_log(&pool, build.id).await.unwrap());

    assert!(
        !append_log(&pool, build.id, LogContainer::Pusher, "after\n")
            .await
            .unwrap(),
        "nothing is stored once the log is deleted"
    );
    assert!(
        list_log(&pool, build.id, 0, 10).await.unwrap().is_empty(),
        "the log stays empty"
    );
    let build = get_build(&pool, build.id).await.unwrap().unwrap();
    assert!(build.log_deleted_at.is_some());
    // A reset writes nothing either.
    reset_log(&pool, build.id).await.unwrap();
    assert!(list_log(&pool, build.id, 0, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_latest_succeeded_and_the_latest_finished_build_are_kept() {
    // "Latest failure kept": build 4 succeeded 10 days ago, build 5 failed 9 days ago.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(10),
        Some("sha256:aa"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    build_with(&pool, df, "failed", Some(9), None, None).await;

    assert!(
        due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_newer_cancelled_build_keeps_the_latest_finished_slot() {
    // "Latest cancelled build kept": builds 4 (succeeded, 10 days), 5 (failed, 9 days),
    // 6 (cancelled, 8 days).
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(10),
        Some("sha256:aa"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    let five = build_with(&pool, df, "failed", Some(9), None, None).await;
    build_with(&pool, df, "cancelled", Some(8), None, None).await;

    let due = due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
        .await
        .unwrap();
    assert_eq!(due_ids(&due), [five.id]);
}

#[tokio::test]
async fn a_build_within_the_retention_time_is_not_due() {
    // "Within the retention time": build 6 finished 3 days ago, build 7 succeeded after it.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let six = build_with(
        &pool,
        df,
        "succeeded",
        Some(3),
        Some("sha256:aa"),
        Some("registry.example.org/df/df:ab12-6"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(2),
        Some("sha256:bb"),
        Some("registry.example.org/df/df:ab12-7"),
    )
    .await;

    assert!(
        due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
            .await
            .unwrap()
            .is_empty()
    );
    // Six days later build 6 is past the retention time and due; build 7 is still kept as the
    // latest succeeded and latest finished build.
    let later = Timestamp::now() + SignedDuration::from_hours(24 * 6);
    let due = due_builds(&pool, later, RETENTION_SECONDS).await.unwrap();
    assert_eq!(due_ids(&due), [six.id]);
}

#[tokio::test]
async fn the_latest_succeeded_build_is_kept_after_the_project_switches_to_an_image() {
    // "Project switched to an image": the project now takes its image from a reference; its
    // latest successful build 8 finished 30 days ago and is still kept.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    sqlx::query(
        "UPDATE projects SET image_source = 'image', image = 'registry.example.org/x:1' \
                 WHERE id = $1",
    )
    .bind(df.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    let seven = build_with(
        &pool,
        df,
        "succeeded",
        Some(40),
        Some("sha256:aa"),
        Some("registry.example.org/df/df:ab12-7"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(30),
        Some("sha256:bb"),
        Some("registry.example.org/df/df:ab12-8"),
    )
    .await;

    let due = due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
        .await
        .unwrap();
    assert_eq!(due_ids(&due), [seven.id]);
}

#[tokio::test]
async fn active_builds_are_never_due() {
    // "Active builds untouched": with a retention time of 1 hour, a running and a queued build
    // keep their logs; only the replaced finished build is due.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let one = build_with(&pool, df, "failed", Some(1), None, None).await;
    let two = build_with(&pool, df, "failed", Some(1), None, None).await;
    // Finished hours ago instead of days: build 1 two hours, build 2 half an hour ago.
    for (build, finished) in [(&one, "2 hours"), (&two, "30 minutes")] {
        sqlx::query("UPDATE image_builds SET finished_at = now() - $2::interval WHERE id = $1")
            .bind(build.id.as_uuid())
            .bind(finished)
            .execute(&pool)
            .await
            .unwrap();
    }
    build_with(&pool, df, "running", None, None, None).await;
    build_with(&pool, df, "queued", None, None, None).await;

    let due = due_builds(&pool, Timestamp::now(), 3600).await.unwrap();
    assert_eq!(
        due_ids(&due),
        [one.id],
        "build 2 is the latest finished build and within the retention time"
    );
}

#[tokio::test]
async fn a_due_build_without_a_digest_loses_only_its_log() {
    // "Build without a digest": build 3 was cancelled while its pusher pushed.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let three = build_with(
        &pool,
        df,
        "cancelled",
        Some(8),
        None,
        Some("registry.example.org/df/df:ab12-3"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(6),
        Some("sha256:bb"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    append_log(&pool, three.id, LogContainer::Pusher, "pushing\n")
        .await
        .unwrap();

    let due = due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
        .await
        .unwrap();
    assert_eq!(due_ids(&due), [three.id]);
    assert_eq!(due[0].digest, None);

    assert!(delete_log(&pool, three.id).await.unwrap());
    // No digest, so no image delete is due and nothing more is recorded.
    assert!(
        due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
            .await
            .unwrap()
            .is_empty()
    );
    let three = get_build(&pool, three.id).await.unwrap().unwrap();
    assert!(three.log_deleted_at.is_some());
    assert!(three.image_deleted_at.is_none());
    assert!(three.image_delete_error.is_none());
}

#[tokio::test]
async fn an_image_pinned_by_a_run_that_has_not_ended_is_in_use() {
    // "Pinned by a running run": build 4 of DF is due, run 3 of another project was provisioned
    // with build 4's image and still runs.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let four = build_with(
        &pool,
        df,
        "succeeded",
        Some(10),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(9),
        Some("sha256:ee"),
        Some("registry.example.org/df/df:ab12-5"),
    )
    .await;
    let run = run_pinning(&pool, "registry.example.org/df/df:ab12-4@sha256:dd").await;

    let now = Timestamp::now();
    assert!(
        image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap()
    );
    // A digest no build has and no run pins is not in use.
    assert!(
        !image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:other",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap()
    );
    assert!(
        !image_in_use(
            &pool,
            df,
            "registry.example.org/other/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap()
    );

    // Once the run has ended, the image is no longer in use and due.
    end_run(&pool, run).await;
    assert!(
        !image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap()
    );
    let due = due_builds(&pool, now, RETENTION_SECONDS).await.unwrap();
    assert_eq!(due_ids(&due), [four.id]);
}

#[tokio::test]
async fn an_image_pinned_by_a_digest_only_reference_is_in_use() {
    // A run provisioned with a project Image that names the digest only (<repository>@<digest>,
    // no tag) pins the image all the same.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(10),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(9),
        Some("sha256:ee"),
        Some("registry.example.org/df/df:ab12-5"),
    )
    .await;
    let _run = run_pinning(&pool, "registry.example.org/df/df@sha256:dd").await;

    let now = Timestamp::now();
    assert!(
        image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap(),
        "the digest-only reference pins the image"
    );
    // A digest-only reference of another repository does not protect this one.
    assert!(
        !image_in_use(
            &pool,
            df,
            "registry.example.org/other/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap()
    );
}

#[tokio::test]
async fn an_image_with_the_digest_of_a_kept_build_is_in_use() {
    // "Same digest as a kept build": build 4 is due and has the digest of build 5, the latest
    // successful build.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let four = build_with(
        &pool,
        df,
        "succeeded",
        Some(10),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(9),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-5"),
    )
    .await;

    let now = Timestamp::now();
    let due = due_builds(&pool, now, RETENTION_SECONDS).await.unwrap();
    assert_eq!(due_ids(&due), [four.id]);
    assert!(
        image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap()
    );
    assert!(
        !image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:other",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap()
    );
}

#[tokio::test]
async fn an_image_with_the_digest_of_a_build_within_its_retention_time_is_in_use() {
    // The clause "a build that is not due … has the same digest": build 5 finished 2 days ago,
    // is not the latest build and shares its digest with the due build 4; build 6 is the latest.
    // Build 5 is not due only because it is still within its retention time.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let four = build_with(
        &pool,
        df,
        "succeeded",
        Some(10),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(2),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-5"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(1),
        Some("sha256:d6"),
        Some("registry.example.org/df/df:ab12-6"),
    )
    .await;

    let now = Timestamp::now();
    let due = due_builds(&pool, now, RETENTION_SECONDS).await.unwrap();
    assert_eq!(due_ids(&due), [four.id], "only build 4 is due");
    assert!(
        image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap(),
        "build 5 is not due (still within its retention time) and shares the digest"
    );
}

#[tokio::test]
async fn an_image_pinned_through_another_due_build_is_in_use() {
    // "Same digest pinned through another due build": builds 4 and 5 are due and share a digest;
    // a run pinned build 5's image and still runs.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let four = build_with(
        &pool,
        df,
        "succeeded",
        Some(10),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-4"),
    )
    .await;
    let five = build_with(
        &pool,
        df,
        "succeeded",
        Some(9),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-5"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(8),
        Some("sha256:ff"),
        Some("registry.example.org/df/df:ab12-6"),
    )
    .await;
    let run = run_pinning(&pool, "registry.example.org/df/df:ab12-5@sha256:dd").await;

    let now = Timestamp::now();
    let due = due_builds(&pool, now, RETENTION_SECONDS).await.unwrap();
    assert_eq!(due_ids(&due), [four.id, five.id]);
    assert!(
        image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap(),
        "the run pins the digest through build 5's tag"
    );

    end_run(&pool, run).await;
    assert!(
        !image_in_use(
            &pool,
            df,
            "registry.example.org/df/df",
            "sha256:dd",
            now,
            RETENTION_SECONDS
        )
        .await
        .unwrap(),
        "both builds are due, so neither keeps the digest"
    );
}

#[tokio::test]
async fn a_refused_image_delete_is_recorded_once_and_not_due_again() {
    // "Registry without delete support": the refusal is stored and the build is not due for its
    // image again.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let two = build_with(
        &pool,
        df,
        "succeeded",
        Some(8),
        Some("sha256:dd"),
        Some("registry.example.org/df/df:ab12-2"),
    )
    .await;
    build_with(
        &pool,
        df,
        "succeeded",
        Some(7),
        Some("sha256:ee"),
        Some("registry.example.org/df/df:ab12-3"),
    )
    .await;
    append_log(&pool, two.id, LogContainer::Builder, "log\n")
        .await
        .unwrap();

    assert!(delete_log(&pool, two.id).await.unwrap());
    assert!(
        record_image_refused(
            &pool,
            two.id,
            "405 Method Not Allowed: The operation is unsupported."
        )
        .await
        .unwrap()
    );
    // Set once: a second refusal does not overwrite the first.
    assert!(!record_image_refused(&pool, two.id, "other").await.unwrap());

    let two = get_build(&pool, two.id).await.unwrap().unwrap();
    assert_eq!(
        two.image_delete_error.as_deref(),
        Some("405 Method Not Allowed: The operation is unsupported.")
    );
    assert!(two.image_deleted_at.is_none());
    assert!(
        due_builds(&pool, Timestamp::now(), RETENTION_SECONDS)
            .await
            .unwrap()
            .is_empty(),
        "a refused delete is not retried"
    );
}
