//! Tests of the migration `20261226000001_sidecar_scratch_size_limit` (change
//! `sidecar-scratch-size-limit`, design D5): a stored ephemeral storage limit becomes the
//! sidecar's scratch size limit when it has a scratch path, and is dropped otherwise.

use df_core::ProjectId;
use df_core::config::SandboxResources;
use df_core::sidecar::SidecarSpec;
use sqlx::PgPool;

use super::*;
use crate::tasks::tests::seed_project_and_persona;

/// A database at the schema before the migration, with project `DF`.
async fn before_the_migration() -> (PgPool, ProjectId) {
    let pool = df_test_postgres::empty_pool().await;
    let versions: Vec<_> = crate::MIGRATOR.iter().collect();
    let at = versions
        .iter()
        .position(|m| m.description.contains("sidecar scratch size limit"))
        .expect("the sidecar scratch size limit migration exists");
    crate::MIGRATOR
        .run_to(versions[at - 1].version, &pool)
        .await
        .unwrap();
    let (project, _) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
        .await
        .unwrap();
    (pool, project)
}

/// A sidecar as the previous release stored it, before the migration.
async fn insert_stored(
    pool: &PgPool,
    project: ProjectId,
    name: &str,
    definition: serde_json::Value,
) {
    sqlx::query(
        "INSERT INTO project_sidecars (project_id, name, position, definition)\n         VALUES ($1, $2, 1, $3)",
    )
    .bind(project.as_uuid())
    .bind(name)
    .bind(definition)
    .execute(pool)
    .await
    .unwrap();
}

fn resources(requests: &[(&str, &str)], limits: &[(&str, &str)]) -> SandboxResources {
    let map = |entries: &[(&str, &str)]| {
        entries
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect()
    };
    SandboxResources {
        requests: map(requests),
        limits: map(limits),
    }
}

fn by_name<'a>(sidecars: &'a [SidecarSpec], name: &str) -> &'a SidecarSpec {
    sidecars
        .iter()
        .find(|sidecar| sidecar.name == name)
        .unwrap_or_else(|| panic!("no sidecar {name}"))
}

// The three rows of design D5: limit and scratch path, limit without a scratch path, no limit.
#[tokio::test]
async fn the_migration_rewrites_the_stored_definitions() {
    let (pool, project) = before_the_migration().await;
    insert_stored(
        &pool,
        project,
        "postgres",
        serde_json::json!({
            "name": "postgres",
            "image": "img/postgres",
            "resources": { "requests": {}, "limits": { "ephemeral-storage": "2Gi" } },
            "scratch_path": "/var/lib/postgresql/data"
        }),
    )
    .await;
    insert_stored(
        &pool,
        project,
        "redis",
        serde_json::json!({
            "name": "redis",
            "image": "img/redis",
            "resources": { "requests": {}, "limits": { "ephemeral-storage": "512Mi" } }
        }),
    )
    .await;
    insert_stored(
        &pool,
        project,
        "plain",
        serde_json::json!({
            "name": "plain",
            "image": "img/plain",
            "resources": { "requests": { "cpu": "100m" }, "limits": { "memory": "1Gi" } }
        }),
    )
    .await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let sidecars = list(&pool, project).await.unwrap();
    assert_eq!(sidecars.len(), 3);
    assert_eq!(
        by_name(&sidecars, "postgres"),
        &SidecarSpec {
            resources: SandboxResources::default(),
            scratch_path: Some("/var/lib/postgresql/data".to_string()),
            scratch_size_limit: Some("2Gi".to_string()),
            ..SidecarSpec::new("postgres", "img/postgres")
        }
    );
    assert_eq!(
        by_name(&sidecars, "redis"),
        &SidecarSpec::new("redis", "img/redis")
    );
    assert_eq!(
        by_name(&sidecars, "plain"),
        &SidecarSpec {
            resources: resources(&[("cpu", "100m")], &[("memory", "1Gi")]),
            ..SidecarSpec::new("plain", "img/plain")
        }
    );
}
