//! The minion route of the snapshot (factory-minion design D3, spec "Minion route in the
//! snapshot").

use anyhow::Result;
use df_core::{Principal, UserId};
use df_db::catalog::Actor;
use df_db::minion::{MinionSetting, set_minion};

use super::*;

/// The model of `seed`: `test-model` of "Claude subscription", with an output limit.
async fn minion_on(pool: &PgPool, effort: Option<&str>) -> Result<Uuid> {
    let provider: Uuid = sqlx::query_scalar("SELECT id FROM model_providers")
        .fetch_one(pool)
        .await?;
    sqlx::query(
        "UPDATE model_provider_models SET context_window_tokens = 200000, max_output_tokens = 8192",
    )
    .execute(pool)
    .await?;
    let (principal, roles) = (Principal::human(UserId::new(), "Peter"), Vec::new());
    set_minion(
        pool,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        Some(&MinionSetting {
            provider_id: provider,
            model_id: "test-model".into(),
            reasoning_effort: effort.map(str::to_owned),
        }),
    )
    .await?;
    Ok(provider)
}

#[tokio::test]
async fn the_snapshot_carries_the_minion_route_and_its_credential_also_without_runs() -> Result<()>
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    minion_on(&pool, Some("low")).await?;

    let update = build_snapshot(&pool, Arc::new(TestSecrets::new("sk-1")), &git_settings()).await?;

    let snapshot = update.snapshot.unwrap();
    assert!(snapshot.sandboxes.is_empty());
    let route = snapshot.minion.unwrap();
    assert_eq!(route.wire_api, pb::WireApi::AnthropicMessages as i32);
    assert_eq!(route.upstream_url, "https://api.anthropic.com");
    assert_eq!(route.model_id, "test-model");
    assert_eq!(route.max_output_tokens, 8192);
    assert_eq!(route.reasoning_effort, "low");
    assert_eq!(route.credential_ref, seed.credential.to_string());
    assert_eq!(route.headers.len(), 1);
    assert_eq!(route.headers[0].name, "x-session");
    assert_eq!(
        route.headers[0].value, "{{ task_id | sha256 }}",
        "the template is not rendered"
    );
    assert_eq!(
        snapshot.provider_credentials[&seed.credential.to_string()].value,
        "sk-1"
    );
    Ok(())
}

#[tokio::test]
async fn without_a_minion_setting_the_snapshot_has_no_minion_route_and_no_credential() -> Result<()>
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    seed(&pool).await?;

    let update = build_snapshot(&pool, Arc::new(TestSecrets::new("sk-1")), &git_settings()).await?;

    let snapshot = update.snapshot.unwrap();
    assert_eq!(snapshot.minion, None);
    assert!(snapshot.provider_credentials.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_setting_change_rebuilds_the_snapshot_with_the_route() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    seed(&pool).await?;
    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let replica = Replica::start(&pool, &pki).await?;
    let (files, _dir) = gateway_credentials(&pki)?;
    let channel = gateway_connector(files)
        .connect(&replica.addr.to_string())
        .await?;
    let mut updates = watch(channel).await?;
    let first = next(&mut updates).await?;
    assert_eq!(first.snapshot.unwrap().minion, None);

    minion_on(&pool, None).await?;

    let second = next(&mut updates).await?;
    assert!(second.version > first.version);
    assert!(second.snapshot.unwrap().minion.is_some());
    replica.stop().await;
    Ok(())
}
