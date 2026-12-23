//! The sidecar snapshot of a run and the commit of its sidecar files.

use df_core::sidecar::SidecarSpec;
use df_core::{ImageSources, TaskKind};

use super::*;
use crate::catalog::Actor;
use crate::chats::{NewChat, create_chat};
use crate::projects::sidecars;

async fn add_sidecar(env: &Env, name: &str) {
    let admin = env.human();
    let actor = Actor {
        principal: &admin,
        roles: &[],
    };
    let spec = SidecarSpec::new(name, "example.org/img");
    sidecars::insert(&env.pool, actor, env.project_id, &spec)
        .await
        .unwrap();
}

fn names(sidecars: &[SidecarSpec]) -> Vec<&str> {
    sidecars.iter().map(|s| s.name.as_str()).collect()
}

async fn start(env: &Env) -> Vec<RunRow> {
    start_queued_runs(&env.pool, 10, 10, 10, &ImageSources::default())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_task_run_stores_the_sidecars_of_its_project_when_it_is_created() {
    let env = Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await;
    add_sidecar(&env, "playwright").await;
    add_sidecar(&env, "postgres").await;

    let run = start(&env).await.remove(0);
    add_sidecar(&env, "redis").await;

    let stored = run_sidecars(&env.pool, run.id).await.unwrap();
    assert_eq!(names(&stored.sidecars), ["playwright", "postgres"]);
    assert_eq!(stored.files_commit, None);
}

#[tokio::test]
async fn a_chat_run_and_a_project_without_sidecars_store_none() {
    let env = Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await;
    let without = start(&env).await.remove(0);
    assert!(
        run_sidecars(&env.pool, without.id)
            .await
            .unwrap()
            .sidecars
            .is_empty()
    );

    add_sidecar(&env, "playwright").await;
    let (chat, _) = create_chat(
        &env.pool,
        NewChat {
            project_id: env.project_id,
            persona_id: env.persona_id,
            author: env.human(),
            text: "Plan".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(chat.kind(), TaskKind::Chat);
    let run = start(&env).await.remove(0);
    assert_eq!(run.task_id, chat.id);

    assert!(
        run_sidecars(&env.pool, run.id)
            .await
            .unwrap()
            .sidecars
            .is_empty()
    );
}

#[tokio::test]
async fn the_commit_of_the_sidecar_files_is_set_once() {
    let env = Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await;
    let run = start(&env).await.remove(0);

    let first = store_sidecar_files_commit(&env.pool, run.id, "a1b2c3d")
        .await
        .unwrap();
    let second = store_sidecar_files_commit(&env.pool, run.id, "e4f5a6b")
        .await
        .unwrap();

    assert_eq!((first.as_str(), second.as_str()), ("a1b2c3d", "a1b2c3d"));
    let stored = run_sidecars(&env.pool, run.id).await.unwrap();
    assert_eq!(stored.files_commit.as_deref(), Some("a1b2c3d"));
}
