//! Fixtures of the container-backed tests: a provider with a model, a persona, a project and
//! tasks, written directly.

use df_core::{Principal, UserId};
use df_db::PgPool;
use df_db::catalog::Actor;
use df_db::minion::{MinionSetting, set_minion};
use uuid::Uuid;

pub(crate) struct Seed {
    pub provider: Uuid,
    pub project: Uuid,
    pub persona: Uuid,
}

/// A provider with the model `claude-haiku-5-5`, a project `DF` and a persona.
pub(crate) async fn seed(pool: &PgPool) -> Seed {
    let (credential, provider, project, persona) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    sqlx::query("INSERT INTO credential_refs (id, name, secret_ref) VALUES ($1, 'c', 'k8s://s/k')")
        .bind(credential)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO model_providers (id, name, credential_ref_id, credential_scheme) VALUES ($1, 'Anthropic work', $2, 'bearer')")
        .bind(provider)
        .bind(credential)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO model_provider_apis (provider_id, wire_api, upstream_url) VALUES ($1, 'anthropic-messages', 'https://api.example.test')")
        .bind(provider)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO model_provider_models (provider_id, model_id, wire_api) VALUES ($1, 'claude-haiku-5-5', 'anthropic-messages')")
        .bind(provider)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, key, name, repo_url, image) VALUES ($1, 'DF', 'P', 'https://g/o/r.git', 'img')")
        .bind(project)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES ($1, 'Linus', 'linus', 'l@example.org', 'Review patches.', 'claude-haiku-5-5', $2)")
        .bind(persona)
        .bind(provider)
        .execute(pool)
        .await
        .unwrap();
    Seed {
        provider,
        project,
        persona,
    }
}

/// Selects `claude-haiku-5-5` for the minion.
pub(crate) async fn turn_on(pool: &PgPool, seed: &Seed) {
    let principal = Principal::human(UserId::new(), "Peter");
    set_minion(
        pool,
        Actor {
            principal: &principal,
            roles: &[],
        },
        Some(&MinionSetting {
            provider_id: seed.provider,
            model_id: "claude-haiku-5-5".into(),
            reasoning_effort: None,
        }),
    )
    .await
    .unwrap();
}

/// Task `DF-<number>` with `title_source` and `description`.
pub(crate) async fn task(
    pool: &PgPool,
    seed: &Seed,
    number: i64,
    title_source: &str,
    description: &str,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO tasks (id, project_id, number, key, title, title_source, description, persona_id, created_by) VALUES ($1, $2, $3, 'DF-' || $3::text, 'Placeholder title', $4, $5, $6, '{\"kind\":\"system\",\"reason\":\"test\"}')")
        .bind(id)
        .bind(seed.project)
        .bind(number)
        .bind(title_source)
        .bind(description)
        .bind(seed.persona)
        .execute(pool)
        .await
        .unwrap();
    id
}
