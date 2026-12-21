//! `Assign` of a `mistral-vibe` run: the Vibe files, the environment and the adapter command
//! (mistral-vibe-harness design D2, D3).

use super::skills::acp;
use super::*;

/// The Skills section of the system prompt of a `mistral-vibe` persona.
const VIBE_SKILLS_SECTION: &str = "## Skills\n\nLoad the skill `dark-factory-basics` before your \
    first action and follow it. The skill directory `~/.vibe/skills` is managed by Dark \
    Factory; changes to it are discarded.";

/// Turns the persona of `Env` into a `mistral-vibe` persona with the Chat Completions model
/// `mistral-large-4` at a bearer provider of the given kind that also offers Anthropic Messages
/// (removed for kind `mistral`, which offers only Chat Completions).
async fn use_mistral_vibe(pool: &PgPool, kind: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE model_providers SET credential_scheme = 'bearer', kind = $1")
        .bind(kind)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO model_provider_apis (provider_id, wire_api, upstream_url)
             SELECT id, 'openai-chat', 'https://api.mistral.ai/v1' FROM model_providers",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO model_provider_models (provider_id, model_id, wire_api)
             SELECT id, 'mistral-large-4', 'openai-chat' FROM model_providers",
    )
    .execute(pool)
    .await?;
    sqlx::query("UPDATE personas SET harness = 'mistral-vibe', model = 'mistral-large-4'")
        .execute(pool)
        .await?;
    if kind == "mistral" {
        sqlx::query("DELETE FROM model_provider_models WHERE wire_api <> 'openai-chat'")
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM model_provider_apis WHERE wire_api <> 'openai-chat'")
            .execute(pool)
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn mistral_vibe_gets_its_prompt_the_configuration_document_and_the_trusted_workspace_file()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    env.ctx.config = std::sync::Arc::new(ChannelConfig {
        landlock: LandlockMode::Disabled,
        ..ChannelConfig::default()
    });
    use_mistral_vibe(&pool, "generic").await?;

    let (acp, files) = assign_of(&env).await?;

    let paths: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        [
            ".vibe/AGENTS.md",
            ".vibe/config.toml",
            ".vibe/trusted_folders.toml"
        ]
    );
    assert_eq!(
        files[0].1,
        format!("You are Linus.\n\n{VIBE_SKILLS_SECTION}")
    );
    let document = &files[1].1;
    assert!(
        document.contains("active_model = \"mistral-large-4\""),
        "{document}"
    );
    assert!(document.contains("api_style = \"openai\""), "{document}");
    assert!(
        document.contains("api_key_env_var = \"MISTRAL_API_KEY\""),
        "{document}"
    );
    assert!(
        document.contains(&format!(
            "api_base = \"{}/v1\"",
            inference_base_url(&env.ctx.config.git_proxy)
        )),
        "{document}"
    );
    assert!(
        document.contains(&format!(
            "vibe_base_url = \"{}\"",
            inference_base_url(&env.ctx.config.git_proxy)
        )),
        "{document}"
    );
    assert!(
        !document.contains("disabled_tools"),
        "web search is a connector, off through enable_connectors: {document}"
    );
    // The document also replaces Vibe's built-in `mistral` provider by name with a generic
    // one (task 7.6), so Vibe attempts no first-party call (managed-config fetch) with the
    // run's key; both providers point at the gateway.
    assert!(document.contains("name = \"mistral\"\n"), "{document}");
    assert_eq!(
        document.matches("backend = \"generic\"").count(),
        2,
        "{document}"
    );
    assert_eq!(files[2].1, "trusted = [\"/data/repo\"]\nuntrusted = []\n");
    assert_eq!(acp.skills_dir, ".vibe/skills");
    assert_eq!(acp.other_home_skill_dirs, [".agents/skills"]);
    assert_eq!(
        acp.repository_skill_dirs,
        [".vibe/skills", ".agents/skills"]
    );
    Ok(())
}

#[tokio::test]
async fn mistral_vibe_on_a_mistral_provider_gets_the_mistral_backend() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    use_mistral_vibe(&pool, "mistral").await?;

    let (_acp, files) = assign_of(&env).await?;

    let document = &files[1].1;
    // The provider `df` speaks Mistral's dialect; the replacement of Vibe's built-in provider
    // stays generic (design D10).
    let df_at = document.find("name = \"df\"").unwrap();
    let df_block = &document[df_at
        ..document[df_at..]
            .find("[[providers]]")
            .map_or(document.len(), |next| df_at + next)];
    assert!(df_block.contains("backend = \"mistral\""), "{document}");
    assert_eq!(
        document.matches("backend = \"generic\"").count(),
        1,
        "{document}"
    );
    assert!(
        document.contains(&format!(
            "vibe_base_url = \"{}\"",
            inference_base_url(&env.ctx.config.git_proxy)
        )),
        "{document}"
    );
    Ok(())
}

#[tokio::test]
async fn mistral_vibe_gets_the_placeholder_key_the_ca_and_its_fixed_variables() -> anyhow::Result<()>
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    use_mistral_vibe(&pool, "generic").await?;

    let vars = harness_env(&env).await?;

    assert_eq!(vars["MISTRAL_API_KEY"], "df-placeholder");
    assert_eq!(vars["DF_HARNESS_CA_FILE"], "/run/factory/ca/ca.crt");
    assert_eq!(vars["VIBE_DISABLE_EXTERNAL_MONITORING"], "1");
    for absent in [
        "ANTHROPIC_BASE_URL",
        "ANTHROPIC_MODEL",
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "OPENCODE_CONFIG_CONTENT",
        "NODE_EXTRA_CA_CERTS",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
    ] {
        assert!(!vars.contains_key(absent), "{absent}");
    }
    Ok(())
}

#[tokio::test]
async fn mistral_vibe_gets_the_configured_environment_and_the_inference_values_win()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let mut config = ChannelConfig::default();
    config
        .harness
        .mistral_vibe
        .env
        .insert("VIBE_CUSTOM".into(), "custom".into());
    config
        .harness
        .mistral_vibe
        .env
        .insert("MISTRAL_API_KEY".into(), "configured".into());
    env.ctx.config = std::sync::Arc::new(config);
    use_mistral_vibe(&pool, "generic").await?;

    let vars = harness_env(&env).await?;

    assert_eq!(vars["VIBE_CUSTOM"], "custom");
    assert_eq!(vars["MISTRAL_API_KEY"], "df-placeholder");
    Ok(())
}

#[tokio::test]
async fn mistral_vibe_with_a_read_only_workspace_gets_its_session_state_directories()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    use_mistral_vibe(&pool, "generic").await?;
    let chat = env.chat().await;
    let run = env.insert_run(chat.id, 1, "connecting").await;
    let run = get_run(&env.ctx.pool, run).await?.expect("run");
    let rc = load_run_context(&env.ctx.pool, run).await?;

    let assign = build_assign(&env.ctx, &rc).await?;

    assert_eq!(acp(assign).session_state_dirs, [".vibe/logs/session"]);
    Ok(())
}

#[tokio::test]
async fn mistral_vibe_gets_the_adapter_command_of_the_harness_image() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    use_mistral_vibe(&pool, "generic").await?;

    let (acp, _) = assign_of(&env).await?;

    assert_eq!(acp.command, ["/opt/harness/mistral-vibe/bin/vibe-acp"]);
    Ok(())
}
