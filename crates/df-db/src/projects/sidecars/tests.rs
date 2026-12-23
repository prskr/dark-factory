use df_core::sidecar::{SidecarMcpEndpoint, SidecarSpec};
use df_core::{Principal, ProjectId, UserId};
use serde_json::Value;

use super::*;
use crate::tasks::tests::seed_project_and_persona;

struct Env {
    pool: PgPool,
    project: ProjectId,
    admin: Principal,
    roles: Vec<String>,
}

impl Env {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let (project, _) = seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
            .await
            .unwrap();
        Self {
            pool,
            project,
            admin: Principal::human(UserId::new(), "Ada"),
            roles: vec!["admin".into()],
        }
    }

    fn actor(&self) -> Actor<'_> {
        Actor {
            principal: &self.admin,
            roles: &self.roles,
        }
    }

    async fn add(&self, spec: &SidecarSpec) -> Result<(), DbError> {
        insert(&self.pool, self.actor(), self.project, spec).await
    }

    async fn names(&self) -> Vec<String> {
        list(&self.pool, self.project)
            .await
            .unwrap()
            .into_iter()
            .map(|sidecar| sidecar.name)
            .collect()
    }

    /// The audit entries of sidecars, oldest first: action, resource and details.
    async fn audit(&self) -> Vec<(String, String, Value)> {
        sqlx::query_as(
            "SELECT action, resource_id, details FROM audit_log
             WHERE resource_type = 'sidecar' ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

fn sidecar(name: &str, port: u16) -> SidecarSpec {
    SidecarSpec {
        ports: vec![port],
        ..SidecarSpec::new(name, "example.org/img@sha256:0")
    }
}

#[tokio::test]
async fn a_stored_playwright_sidecar_is_listed_and_audited() {
    let env = Env::new().await;
    let playwright = SidecarSpec {
        mcp: Some(SidecarMcpEndpoint {
            port: 8931,
            path: "/mcp".into(),
        }),
        shared_dir: true,
        ..sidecar("playwright", 8931)
    };

    env.add(&playwright).await.unwrap();

    assert_eq!(list(&env.pool, env.project).await.unwrap(), [playwright]);
    let audit = env.audit().await;
    assert_eq!(audit.len(), 1);
    let (action, resource, details) = &audit[0];
    assert_eq!(
        (action.as_str(), resource.as_str()),
        ("sidecar.create", "DF/playwright")
    );
    assert_eq!(details["after"]["shared_dir"], true);
    assert_eq!(details["before"], Value::Null);
}

#[tokio::test]
async fn sidecars_keep_their_order_through_moves_updates_and_deletes() {
    let env = Env::new().await;
    for (name, port) in [("a", 1), ("b", 2), ("c", 3)] {
        env.add(&sidecar(name, port)).await.unwrap();
    }
    assert_eq!(env.names().await, ["a", "b", "c"]);

    let actor = env.actor();
    move_by_one(&env.pool, actor, env.project, "c", true)
        .await
        .unwrap();
    assert_eq!(env.names().await, ["a", "c", "b"]);
    move_by_one(&env.pool, actor, env.project, "a", false)
        .await
        .unwrap();
    assert_eq!(env.names().await, ["c", "a", "b"]);
    // Past either end nothing moves.
    move_by_one(&env.pool, actor, env.project, "c", true)
        .await
        .unwrap();
    move_by_one(&env.pool, actor, env.project, "b", false)
        .await
        .unwrap();
    assert_eq!(env.names().await, ["c", "a", "b"]);

    // A renamed sidecar keeps its place.
    update(&env.pool, actor, env.project, "a", &sidecar("a2", 1))
        .await
        .unwrap();
    assert_eq!(env.names().await, ["c", "a2", "b"]);

    delete(&env.pool, actor, env.project, "a2").await.unwrap();
    assert_eq!(env.names().await, ["c", "b"]);
    env.add(&sidecar("d", 4)).await.unwrap();
    assert_eq!(env.names().await, ["c", "b", "d"]);

    let actions: Vec<_> = env
        .audit()
        .await
        .into_iter()
        .map(|(action, resource, _)| format!("{action} {resource}"))
        .collect();
    assert_eq!(
        actions,
        [
            "sidecar.create DF/a",
            "sidecar.create DF/b",
            "sidecar.create DF/c",
            "sidecar.reorder DF/c",
            "sidecar.reorder DF/a",
            "sidecar.update DF/a2",
            "sidecar.delete DF/a2",
            "sidecar.create DF/d",
        ]
    );
}

#[tokio::test]
async fn an_invalid_change_stores_and_audits_nothing() {
    let env = Env::new().await;
    env.add(&sidecar("postgres", 5432)).await.unwrap();

    let error = env.add(&sidecar("pg2", 5432)).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "conflict: Port 5432 is used by sidecar postgres."
    );
    env.add(&sidecar("agent", 1)).await.unwrap_err();
    for i in 1..5 {
        env.add(&sidecar(&format!("s{i}"), i)).await.unwrap();
    }
    env.add(&sidecar("sixth", 6)).await.unwrap_err();
    let missing = update(
        &env.pool,
        env.actor(),
        env.project,
        "nope",
        &sidecar("n", 9),
    )
    .await
    .unwrap_err();
    assert!(matches!(missing, DbError::NotFound(_)), "{missing}");

    assert_eq!(env.names().await, ["postgres", "s1", "s2", "s3", "s4"]);
    assert_eq!(env.audit().await.len(), 5);
}

#[tokio::test]
async fn sidecars_go_with_their_project() {
    let env = Env::new().await;
    env.add(&sidecar("postgres", 5432)).await.unwrap();

    sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(env.project.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM project_sidecars")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}
