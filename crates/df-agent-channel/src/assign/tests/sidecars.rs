//! The sidecars of a run in its `Assign` (`specs/sidecar-services`, "Sidecars in the run
//! instructions" and "Sidecar MCP servers in the harness settings").

use df_core::sidecar::{SidecarMcpEndpoint, SidecarSpec};
use df_core::{RunId, TaskId};
use df_db::catalog::Actor;

use super::*;

const INTRO: &str = "Sidecar services run next to you in this pod. Reach them at localhost; \
                     their ports are taken.";

fn playwright() -> SidecarSpec {
    SidecarSpec {
        ports: vec![8931],
        mcp: Some(SidecarMcpEndpoint {
            port: 8931,
            path: "/mcp".to_string(),
        }),
        shared_dir: true,
        ..SidecarSpec::new("playwright", "img/playwright")
    }
}

fn postgres() -> SidecarSpec {
    SidecarSpec {
        ports: vec![5432],
        purpose: "postgres://localhost:5432/app, user and password dev".to_string(),
        ..SidecarSpec::new("postgres", "img/postgres")
    }
}

/// The `Assign` of a run of `DF-1` whose snapshot is `sidecars`: its MCP servers and its
/// system prompt.
async fn assigned(sidecars: &[SidecarSpec]) -> anyhow::Result<(Vec<(String, String)>, String)> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.insert_run(env.task.id, 1, "connecting").await;
    sqlx::query("UPDATE runs SET sidecars = $2 WHERE id = $1")
        .bind(run_id.as_uuid())
        .bind(serde_json::to_value(sidecars)?)
        .execute(&pool)
        .await?;
    read(&env, run_id).await
}

/// The MCP servers and the system prompt of the `Assign` of run `run_id`.
async fn read(env: &Env, run_id: RunId) -> anyhow::Result<(Vec<(String, String)>, String)> {
    let pool = &env.ctx.pool;
    let rc = load_run_context(pool, get_run(pool, run_id).await?.expect("run")).await?;
    let assign = build_assign(&env.ctx, &rc).await?;
    let Some(harness_kind::Kind::Acp(acp)) = assign.harness.expect("harness").kind else {
        anyhow::bail!("expected ACP harness");
    };
    let servers = acp
        .sidecar_mcp_servers
        .into_iter()
        .map(|server| (server.name, server.url))
        .collect();
    let prompt = acp.files.into_iter().next().expect("system prompt").content;
    Ok((servers, prompt))
}

/// Gives the project the sidecar `postgres` and creates the run of `task` as the scheduler does.
async fn run_of_a_project_with_postgres(env: &Env, task: TaskId) -> anyhow::Result<RunId> {
    let principal = env.human();
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    let pool = &env.ctx.pool;
    df_db::projects::sidecars::insert(pool, actor, env.project_id, &postgres()).await?;
    let images = df_core::testing::default_image_sources();
    let runs = df_db::runs::start_queued_runs(pool, 10, 4, 4, &images).await?;
    let run = runs.iter().find(|run| run.task_id == task);
    Ok(run.expect("a run of the task").id)
}

#[tokio::test]
async fn the_prompt_keeps_a_sidecar_deleted_after_the_run_was_created() -> anyhow::Result<()> {
    let env = Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await;
    let run_id = run_of_a_project_with_postgres(&env, env.task.id).await?;
    let principal = env.human();
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };
    df_db::projects::sidecars::delete(&env.ctx.pool, actor, env.project_id, "postgres").await?;

    let (_, prompt) = read(&env, run_id).await?;

    assert!(prompt.contains("- postgres: ports 5432."), "{prompt}");
    Ok(())
}

#[tokio::test]
async fn the_prompt_of_a_chat_run_names_no_sidecar() -> anyhow::Result<()> {
    let env = Env::new(df_test_postgres::migrated_pool(&df_db::MIGRATOR).await).await;
    let chat = env.chat().await;
    let run_id = run_of_a_project_with_postgres(&env, chat.id).await?;

    let (_, prompt) = read(&env, run_id).await?;

    assert!(!prompt.contains(INTRO), "{prompt}");
    assert!(!prompt.contains("postgres"), "{prompt}");
    Ok(())
}

#[tokio::test]
async fn assign_names_the_mcp_server_of_each_sidecar_that_has_one() -> anyhow::Result<()> {
    let (servers, _) = assigned(&[playwright(), postgres()]).await?;
    assert_eq!(
        servers,
        [(
            "playwright".to_string(),
            "http://localhost:8931/mcp".to_string()
        )]
    );
    Ok(())
}

#[tokio::test]
async fn the_system_prompt_of_a_run_names_its_sidecars() -> anyhow::Result<()> {
    let (_, prompt) = assigned(&[playwright(), postgres()]).await?;
    let part = format!(
        "{INTRO}\n- playwright: ports 8931. MCP server \"playwright\".\n  Shared directory: \
         /var/factory/shared.\n- postgres: ports 5432. \
         postgres://localhost:5432/app, user and password dev"
    );
    assert!(prompt.contains("## Sandbox"), "{prompt}");
    assert!(prompt.contains(&part), "{prompt}");
    Ok(())
}

#[tokio::test]
async fn a_run_without_sidecars_has_no_sidecar_part() -> anyhow::Result<()> {
    let (servers, prompt) = assigned(&[]).await?;
    assert!(servers.is_empty());
    assert!(!prompt.contains("Sidecar"), "{prompt}");
    assert!(!prompt.contains("/var/factory/shared"), "{prompt}");
    Ok(())
}

#[test]
fn enforced_landlock_names_the_shared_directory_as_writable() {
    let prompt = system_prompt("", &[], LandlockMode::Enforce, &[playwright()]);
    let writable = "Writable: /data/repo (workspace), /data/home (your home), /tmp, \
                    /var/factory/shared (shared with the sidecars). Everything else";
    assert!(prompt.contains(writable), "{prompt}");
    let without = system_prompt("", &[], LandlockMode::Enforce, &[postgres()]);
    assert!(!without.contains("/var/factory/shared"), "{without}");
}

#[test]
fn the_sidecar_part_does_not_depend_on_landlock() {
    let prompt = system_prompt("", &[], LandlockMode::Disabled, &[postgres()]);
    assert!(
        prompt.starts_with(&format!("## Sandbox\n\n{INTRO}\n- postgres:")),
        "{prompt}"
    );
    assert!(!prompt.contains("Writable:"), "{prompt}");
}

#[test]
fn a_line_has_only_what_the_sidecar_has_and_the_purpose_stays_on_it() {
    let worker = SidecarSpec {
        purpose: "Runs jobs\nof the queue".to_string(),
        mcp: Some(SidecarMcpEndpoint {
            port: 9000,
            path: "/mcp".to_string(),
        }),
        ..SidecarSpec::new("worker", "img/worker")
    };
    let cache = SidecarSpec::new("cache", "img/cache");
    let prompt = system_prompt("", &[], LandlockMode::Disabled, &[worker, cache]);
    assert!(
        prompt.ends_with("- worker: Runs jobs of the queue. MCP server \"worker\".\n- cache\n"),
        "{prompt}"
    );
}
