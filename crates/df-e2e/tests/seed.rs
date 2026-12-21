//! e2e-local: skip: container-backed test of the seed program, not a cluster test; runs with cargo test -p df-e2e
//!
//! The seed writes the demo data once and changes nothing on the second run.

#![expect(
    clippy::disallowed_methods,
    reason = "SQL: the test reads the seeded database directly (AGENTS.md, \"Database access\"); no Locator in this file"
)]

use anyhow::{Context, Result};
use df_core::model_provider::{CredentialScheme, ProviderKind, WireApi};
use df_db::MIGRATOR;
use df_db::catalog::{get_project_by_key, list_credential_refs, list_personas};
use df_db::model_providers::list_model_providers;
use df_db::push_checks::push_policy;
use df_e2e::{data, seed};

async fn audit_entries(pool: &df_db::PgPool) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(pool)
        .await?)
}

/// `EB` has a repository of its own (its tests move `main`); `LC` shares the one of `DF`.
async fn assert_repositories_of_the_projects(pool: &df_db::PgPool) -> Result<()> {
    for (key, repository) in [
        (
            data::EXISTING_BRANCH_PROJECT_KEY,
            data::FORGE_EXISTING_BRANCH_REPO,
        ),
        (data::LIFECYCLE_PROJECT_KEY, data::FORGE_REPO),
    ]
    .into_iter()
    .chain(data::IMAGE_BUILD_PROJECTS.map(|build| (build.key, build.repository)))
    {
        let project = get_project_by_key(pool, key)
            .await?
            .with_context(|| format!("project {key}"))?;
        assert_eq!(project.repo_url, data::repo_url_of(repository), "{key}");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario checks every seeded project"
)]
async fn seed_writes_the_demo_data() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&MIGRATOR).await;

    seed::run(&pool).await?;

    let credentials = list_credential_refs(&pool).await?;
    assert_eq!(
        credentials.len(),
        3,
        "forge, model and MCP server credential"
    );
    let forge = credentials
        .iter()
        .find(|c| c.name == data::CREDENTIAL_NAME)
        .context("forge credential")?;
    let providers = list_model_providers(&pool).await?;
    assert_eq!(
        providers.len(),
        3,
        "the fake upstream, the settings provider and the Mistral provider"
    );
    let fake = providers
        .iter()
        .find(|p| p.input.name == data::MODEL_PROVIDER_NAME)
        .context("fake upstream provider")?;
    assert_eq!(fake.input.apis[0].upstream_url, data::fake_upstream_url());
    let settings = providers
        .iter()
        .find(|p| p.input.name == data::SETTINGS_PROVIDER_NAME)
        .context("settings provider")?;
    assert_eq!(
        settings.input.apis[0].upstream_url,
        data::SETTINGS_PROVIDER_URL
    );
    let mistral = providers
        .iter()
        .find(|p| p.input.name == data::MISTRAL_PROVIDER_NAME)
        .context("Mistral provider")?;
    assert_eq!(mistral.input.scheme, CredentialScheme::Bearer);
    assert_eq!(mistral.input.kind, ProviderKind::Mistral);
    assert_eq!(
        mistral.input.apis[0].upstream_url,
        data::MISTRAL_PROVIDER_URL
    );
    assert_eq!(mistral.input.apis[0].wire_api, WireApi::OpenAiChat);
    let personas = list_personas(&pool).await?;
    assert_eq!(
        personas.len(),
        2,
        "the e2e persona and the mistral-vibe persona"
    );
    assert_eq!(
        (
            personas[0].handle.as_str(),
            personas[0].display_name.as_str(),
            personas[0].commit_email.as_str()
        ),
        (
            data::PERSONA_HANDLE,
            data::PERSONA_NAME,
            data::PERSONA_EMAIL
        )
    );
    assert_eq!(personas[0].model_provider_id, fake.id);
    assert_eq!(personas[0].model, data::PERSONA_MODEL);
    assert_eq!(fake.input.models.len(), 1);
    let vibe = personas
        .iter()
        .find(|p| p.handle == data::MISTRAL_PERSONA_HANDLE)
        .context("mistral-vibe persona")?;
    assert_eq!(vibe.display_name, data::MISTRAL_PERSONA_NAME);
    assert_eq!(vibe.commit_email, data::MISTRAL_PERSONA_EMAIL);
    assert_eq!(vibe.harness, df_core::config::MISTRAL_VIBE_HARNESS);
    assert_eq!(vibe.model, data::MISTRAL_PERSONA_MODEL);
    assert_eq!(vibe.model_provider_id, mistral.id);
    let project = get_project_by_key(&pool, data::PROJECT_KEY)
        .await?
        .context("project DF")?;
    assert_eq!(project.repo_url, data::repo_url());
    assert_eq!(project.forge_credential_id, Some(forge.id.as_uuid()));
    assert_eq!(
        project.adapter_command,
        data::adapter_command(data::DEMO_SCRIPT)
    );
    let rate_limit = get_project_by_key(&pool, data::RATE_LIMIT_PROJECT_KEY)
        .await?
        .context("project RL")?;
    assert_eq!(
        rate_limit.adapter_command,
        data::adapter_command(data::RATE_LIMIT_SCRIPT)
    );
    let short = get_project_by_key(&pool, data::RATE_LIMIT_SHORT_PROJECT_KEY)
        .await?
        .context("project RT")?;
    assert_eq!(
        short.adapter_command,
        data::adapter_command(data::RATE_LIMIT_SHORT_SCRIPT)
    );
    let network = get_project_by_key(&pool, data::NETWORK_PROJECT_KEY)
        .await?
        .context("project NA")?;
    assert_eq!(
        network.adapter_command,
        data::adapter_command(data::NETWORK_SCRIPT)
    );
    for (key, script) in [
        (data::SECRET_PROJECT_KEY, data::SECRET_SCRIPT),
        (data::PROTECTED_PROJECT_KEY, data::PROTECTED_SCRIPT),
        (data::UNSIGNED_PROJECT_KEY, data::UNSIGNED_SCRIPT),
        (data::DELEGATION_PROJECT_KEY, data::DELEGATION_SCRIPT),
        (
            data::EXISTING_BRANCH_PROJECT_KEY,
            data::EXISTING_BRANCH_SCRIPT,
        ),
        (data::LIFECYCLE_PROJECT_KEY, data::DEMO_SCRIPT),
        (data::OAUTH_PROJECT_KEY, data::DEMO_SCRIPT),
        (data::RESEARCH_PROJECT_KEY, data::RESEARCH_SCRIPT),
        (data::READ_ONLY_PROJECT_KEY, data::READ_ONLY_SCRIPT),
        (data::TASK_TREE_PROJECT_KEY, data::TASK_TREE_SCRIPT),
        (data::INTERRUPT_PROJECT_KEY, data::INTERRUPT_SCRIPT),
        (data::LANDLOCK_PROJECT_KEY, data::LANDLOCK_SCRIPT),
        (data::MCP_PROJECT_KEY, data::MCP_SCRIPT),
        (data::MEMORY_PROJECT_KEY, data::MEMORY_SCRIPT),
    ] {
        let project = get_project_by_key(&pool, key)
            .await?
            .with_context(|| format!("project {key}"))?;
        assert_eq!(project.adapter_command, data::adapter_command(script));
    }
    assert_repositories_of_the_projects(&pool).await?;
    let hidden = get_project_by_key(&pool, data::HIDDEN_PROJECT_KEY)
        .await?
        .context("project HP")?;
    assert_eq!(
        hidden.adapter_command,
        data::adapter_command(data::HIDDEN_SCRIPT)
    );
    assert_eq!(
        push_policy(&pool, hidden.id).await?.hidden_globs,
        [data::HIDDEN_GLOB]
    );
    assert!(
        push_policy(&pool, project.id)
            .await?
            .hidden_globs
            .is_empty()
    );
    // Sandboxes reach Forgejo through the gateway's Git proxy: no allowlist entry.
    assert!(df_db::list_entries(&pool).await?.is_empty());
    Ok(())
}

/// Project `ME` has a pinned memory of a board member and two of an agent, one per scope, and a
/// second run of the seed adds none.
#[tokio::test]
async fn seed_writes_the_memories_of_project_me_once() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&MIGRATOR).await;
    let rows = || async {
        sqlx::query_as::<_, (String, bool, String, bool)>(
            "SELECT m.summary, m.pinned, m.created_by_kind, m.persona_id IS NOT NULL
             FROM memories m JOIN projects p ON p.id = m.project_id
             WHERE p.key = $1 ORDER BY m.id",
        )
        .bind(data::MEMORY_PROJECT_KEY)
        .fetch_all(&pool)
        .await
    };

    seed::run(&pool).await?;
    seed::run(&pool).await?;

    assert_eq!(
        rows().await?,
        [
            (
                data::MEMORY_PINNED_SUMMARY.to_owned(),
                true,
                "human".to_owned(),
                false
            ),
            (
                data::MEMORY_PROJECT_SUMMARY.to_owned(),
                false,
                "agent".to_owned(),
                false
            ),
            (
                data::MEMORY_PERSONA_SUMMARY.to_owned(),
                false,
                "agent".to_owned(),
                true
            ),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn second_seed_run_changes_nothing() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&MIGRATOR).await;
    seed::run(&pool).await?;
    let before = audit_entries(&pool).await?;

    seed::run(&pool).await?;

    assert_eq!(audit_entries(&pool).await?, before);
    Ok(())
}
