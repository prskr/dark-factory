use df_core::{Principal, UserId};

use super::*;
use crate::model_providers::tests::input;
use crate::model_providers::{ModelProviderRecord, save_model_provider};

fn actor() -> (Principal, Vec<String>) {
    (
        Principal::human(UserId::new(), "Peter"),
        vec!["board-member".to_string()],
    )
}

/// A provider with the models `claude-sonnet-5-5` (Anthropic Messages) and `glm-5.3` (Chat
/// Completions).
pub(crate) async fn provider(pool: &PgPool) -> ModelProviderRecord {
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let credential = crate::catalog::save_credential_ref(
        pool,
        actor,
        None,
        &crate::catalog::CredentialRefInput {
            name: "llm".into(),
            kind: df_core::CredentialKind::Token {
                secret_ref: df_core::SecretRef::parse("k8s://llm/key").unwrap(),
            },
        },
    )
    .await
    .unwrap()
    .id
    .as_uuid();
    save_model_provider(pool, actor, None, &input("Anthropic work", credential))
        .await
        .unwrap()
}

pub(crate) fn setting(provider: &ModelProviderRecord, effort: Option<&str>) -> MinionSetting {
    MinionSetting {
        provider_id: provider.id,
        model_id: "claude-sonnet-5-5".into(),
        reasoning_effort: effort.map(str::to_owned),
    }
}

async fn save(pool: &PgPool, handle: &str, description: &str, prompt: &str, provider: Uuid) {
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    crate::catalog::save_persona(
        pool,
        actor,
        None,
        &crate::catalog::PersonaInput {
            handle: handle.into(),
            display_name: handle.into(),
            commit_email: format!("{handle}@example.org"),
            description: description.into(),
            system_prompt: prompt.into(),
            harness: "claude-code".into(),
            model: "claude-sonnet-5-5".into(),
            model_provider_id: provider,
        },
    )
    .await
    .unwrap();
}

async fn description_jobs(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind = $1")
        .bind(PERSONA_DESCRIPTION_KIND)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn saving_a_persona_enqueues_a_description_job_only_for_an_empty_description_and_a_prompt() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    save(&pool, "off", "", "Prompt.", provider.id).await;
    assert_eq!(description_jobs(&pool).await, 0, "minion off");
    set_minion(&pool, actor, Some(&setting(&provider, None)))
        .await
        .unwrap();
    assert_eq!(
        description_jobs(&pool).await,
        1,
        "turned on: the persona that waits"
    );

    save(&pool, "with-text", "Has one", "Prompt.", provider.id).await;
    save(&pool, "no-prompt", "", "", provider.id).await;
    assert_eq!(description_jobs(&pool).await, 1);

    save(&pool, "waiting", "", "Prompt.", provider.id).await;
    assert_eq!(description_jobs(&pool).await, 2);
}

#[tokio::test]
async fn turning_the_minion_on_enqueues_one_job_per_persona_without_a_description() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    save(&pool, "linus", "", "Prompt.", provider.id).await;
    save(&pool, "reviewer", "Reviews", "Prompt.", provider.id).await;

    set_minion(&pool, actor, Some(&setting(&provider, None)))
        .await
        .unwrap();
    // Another model while on is no new "turn on".
    let other = MinionSetting {
        model_id: "glm-5.3".into(),
        ..setting(&provider, None)
    };
    set_minion(&pool, actor, Some(&other)).await.unwrap();

    assert_eq!(description_jobs(&pool).await, 1);
}

#[tokio::test]
async fn a_persona_saved_while_the_minion_is_turned_on_gets_a_job_in_either_order() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };

    // The switch holds the row, the save waits and then sees the minion on.
    let mut switch = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM minion_settings FOR UPDATE")
        .execute(&mut *switch)
        .await
        .unwrap();
    let saving = tokio::spawn({
        let (pool, provider) = (pool.clone(), provider.id);
        async move { save(&pool, "ada", "", "Prompt.", provider).await }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert!(
        !saving.is_finished(),
        "the save did not wait for the switch"
    );
    sqlx::query("UPDATE minion_settings SET provider_id = $1, model_id = 'claude-sonnet-5-5'")
        .bind(provider.id)
        .execute(&mut *switch)
        .await
        .unwrap();
    switch.commit().await.unwrap();
    saving.await.unwrap();
    assert_eq!(description_jobs(&pool).await, 1, "save after the switch");

    // The save holds the share lock, the switch waits and then lists the new persona.
    set_minion(&pool, actor, None).await.unwrap();
    let mut persona_save = pool.begin().await.unwrap();
    assert_eq!(get_minion_for_share(&mut persona_save).await.unwrap(), None);
    let switching = tokio::spawn({
        let (pool, setting) = (pool.clone(), setting(&provider, None));
        async move {
            let (principal, roles) = self::actor();
            let actor = Actor {
                principal: &principal,
                roles: &roles,
            };
            set_minion(&pool, actor, Some(&setting)).await.unwrap();
        }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert!(
        !switching.is_finished(),
        "the switch did not wait for the save"
    );
    sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES ($1, 'bob', 'bob', 'bob@example.org', 'Prompt.', 'claude-sonnet-5-5', $2)")
        .bind(Uuid::now_v7())
        .bind(provider.id)
        .execute(&mut *persona_save)
        .await
        .unwrap();
    persona_save.commit().await.unwrap();
    switching.await.unwrap();
    // "ada" and "bob" both wait for a description when the minion is turned on again.
    assert_eq!(description_jobs(&pool).await, 3);
}

#[tokio::test]
async fn the_migration_inserts_the_one_row_with_the_minion_off() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;

    assert_eq!(get_minion(&pool).await.unwrap(), None);

    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM minion_settings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn the_database_refuses_a_provider_without_a_model() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;

    let refused = sqlx::query("UPDATE minion_settings SET provider_id = $1")
        .bind(provider.id)
        .execute(&pool)
        .await;

    assert!(refused.is_err());
}

#[tokio::test]
async fn the_database_refuses_a_reasoning_effort_that_is_not_a_lowercase_word() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;

    for effort in ["Very Low", "very low", "1low", "", &"a".repeat(33)] {
        let refused = sqlx::query("UPDATE minion_settings SET reasoning_effort = $1")
            .bind(effort)
            .execute(&pool)
            .await;
        assert!(refused.is_err(), "`{effort}` was stored");
    }
    for effort in ["low", "xhigh", "none", "a".repeat(32).as_str()] {
        sqlx::query("UPDATE minion_settings SET reasoning_effort = $1")
            .bind(effort)
            .execute(&pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_setting_is_stored_with_its_reasoning_effort_and_audited_as_minion_update() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };

    set_minion(&pool, actor, Some(&setting(&provider, Some("low"))))
        .await
        .unwrap();

    assert_eq!(
        get_minion(&pool).await.unwrap(),
        Some(setting(&provider, Some("low")))
    );
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'minion.update'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audited, 1);
}

#[tokio::test]
async fn clearing_the_setting_turns_the_minion_off_and_drops_the_effort() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    set_minion(&pool, actor, Some(&setting(&provider, Some("low"))))
        .await
        .unwrap();

    set_minion(&pool, actor, None).await.unwrap();

    assert_eq!(get_minion(&pool).await.unwrap(), None);
    let effort: Option<String> = sqlx::query_scalar("SELECT reasoning_effort FROM minion_settings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(effort, None);
}

#[tokio::test]
async fn an_invalid_reasoning_effort_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };

    let refused = set_minion(&pool, actor, Some(&setting(&provider, Some("very low")))).await;

    assert!(matches!(refused, Err(DbError::Conflict(_))));
    assert_eq!(get_minion(&pool).await.unwrap(), None);
}

#[tokio::test]
async fn a_model_that_does_not_exist_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let unknown = MinionSetting {
        model_id: "gone".into(),
        ..setting(&provider, None)
    };

    let refused = set_minion(&pool, actor, Some(&unknown)).await;

    assert!(matches!(refused, Err(DbError::NotFound(_))));
}

#[tokio::test]
async fn deleting_the_provider_of_the_minion_is_refused_naming_the_minion() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    set_minion(&pool, actor, Some(&setting(&provider, None)))
        .await
        .unwrap();

    let refused = crate::model_providers::delete_model_provider(&pool, actor, provider.id).await;

    let message = refused.unwrap_err().to_string();
    assert!(message.contains("factory minion"), "{message}");
}

#[tokio::test]
async fn removing_the_model_of_the_minion_is_refused_naming_the_minion() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    set_minion(&pool, actor, Some(&setting(&provider, None)))
        .await
        .unwrap();
    let mut without_model = provider.input.clone();
    without_model
        .models
        .retain(|model| model.model_id != "claude-sonnet-5-5");

    let refused = save_model_provider(&pool, actor, Some(provider.id), &without_model).await;

    let message = refused.unwrap_err().to_string();
    assert!(message.contains("factory minion"), "{message}");
}

#[tokio::test]
async fn removing_the_wire_api_of_the_minions_model_is_refused_naming_the_minion() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let provider = provider(&pool).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    set_minion(&pool, actor, Some(&setting(&provider, None)))
        .await
        .unwrap();
    let mut without_api = provider.input.clone();
    without_api
        .apis
        .retain(|api| api.wire_api != df_core::model_provider::WireApi::AnthropicMessages);

    let refused = save_model_provider(&pool, actor, Some(provider.id), &without_api).await;

    let message = refused.unwrap_err().to_string();
    assert!(message.contains("factory minion"), "{message}");
}
