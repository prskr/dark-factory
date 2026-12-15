//! Tests of the image build queries and the migration `20261215000001_image_builds`.

use std::time::Duration;

use df_core::{ImageBuildState, Principal, ProjectId, UserId};
use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;
use sqlx::error::DatabaseError;
use uuid::Uuid;

use super::*;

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
    let first = append_log(&pool, build.id, LogContainer::Builder, "a\nb\n")
        .await
        .unwrap();
    let second = append_log(&pool, build.id, LogContainer::Pusher, "c\n")
        .await
        .unwrap();

    let position = |upto| log_position(&pool, build.id, upto);

    assert_eq!(
        position(first).await.unwrap(),
        LogPosition {
            lines: 2,
            last_container: Some(LogContainer::Builder)
        }
    );
    assert_eq!(
        position(second).await.unwrap(),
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
async fn deleting_the_log_resets_the_dropped_counter_and_keeps_other_builds() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let a = start(&pool, project(&pool, "AA").await).await;
    let b = start(&pool, project(&pool, "BB").await).await;
    append_log(&pool, a.id, LogContainer::Builder, "a\n")
        .await
        .unwrap();
    append_log(&pool, b.id, LogContainer::Pusher, "b\n")
        .await
        .unwrap();

    delete_log(&pool, a.id).await.unwrap();

    assert!(list_log(&pool, a.id, 0, 10).await.unwrap().is_empty());
    let kept = list_log(&pool, b.id, 0, 10).await.unwrap();
    assert_eq!((kept.len(), kept[0].container), (1, LogContainer::Pusher));
}
