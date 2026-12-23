//! The seed: credential reference, persona and projects of the end-to-end suite. Sandboxes reach
//! Forgejo only through the gateway's Git proxy, so there is no forge allowlist entry. The demo
//! profile for screenshots is [`demo`].
//!
//! Idempotent: a record is looked up by name or key and only written when it differs, so a second
//! run changes nothing (and writes no audit entries).

pub mod demo;
pub mod memories;
mod sidecars;

use anyhow::{Context, Result};
use df_core::model_provider::{CredentialScheme, ProviderApi, ProviderModel, WireApi};
use df_core::{CredentialKind, CredentialRef, Principal, SecretRef};
use df_db::PgPool;
use df_db::catalog::{
    Actor, CredentialRefInput, PersonaInput, ProjectInput, get_project_by_key,
    list_credential_refs, list_personas, save_credential_ref, save_persona, save_project,
    update_project_checked,
};
use df_db::model_providers::{ModelProviderInput, list_model_providers, save_model_provider};
use df_db::push_checks::push_policy;
use uuid::Uuid;

use crate::data;

/// A project of the demo: the fake agent script it runs and the paths it hides.
struct SeedProject {
    key: &'static str,
    name: &'static str,
    script: &'static str,
    /// Repository of the owner the project is linked to.
    repository: &'static str,
    hidden: &'static [&'static str],
    /// Who merges the pull requests of subtasks.
    subtask_merge: df_core::SubtaskMerge,
}

/// Writes the well-known data into the database behind `pool`.
pub async fn run(pool: &PgPool) -> Result<()> {
    let principal = Principal::system("e2e seed");
    let actor = Actor {
        principal: &principal,
        roles: &[],
    };

    let credential = ensure_credentials_and_persona(pool, actor).await?;
    for SeedProject {
        key,
        name,
        script,
        repository,
        hidden,
        subtask_merge,
    } in projects()
    {
        let wanted = ProjectInput {
            subtask_merge,
            ..project_input(
                key,
                name,
                &data::repo_url_of(repository),
                None,
                data::PROJECT_IMAGE,
                data::adapter_command(script),
                credential,
            )
        };
        ensure_project(pool, actor, &wanted, hidden).await?;
    }
    sidecars::ensure(pool, actor, credential).await?;
    ensure_skill(pool, actor).await?;
    ensure_project_memories(pool).await?;
    Ok(())
}

/// The memories of project `ME`: the pinned one of a board member and two of the agent.
async fn ensure_project_memories(pool: &PgPool) -> Result<()> {
    let project = get_project_by_key(pool, data::MEMORY_PROJECT_KEY)
        .await?
        .context("the seeded project ME")?;
    let persona = list_personas(pool)
        .await?
        .into_iter()
        .find(|persona| persona.handle == data::PERSONA_HANDLE)
        .context("the seeded persona")?;
    memories::ensure_memories(
        pool,
        project.id,
        persona.id,
        &[
            memories::SeedMemory {
                summary: data::MEMORY_PINNED_SUMMARY,
                content: data::MEMORY_PINNED_CONTENT,
                persona_scope: false,
                writer: memories::Writer::Human("Peter Kurfer"),
                pinned: true,
            },
            memories::SeedMemory {
                summary: data::MEMORY_PROJECT_SUMMARY,
                content: "Write them with the release workflow.",
                persona_scope: false,
                writer: memories::Writer::Agent,
                pinned: false,
            },
            memories::SeedMemory {
                summary: data::MEMORY_PERSONA_SUMMARY,
                content: "Retry the job once before you investigate.",
                persona_scope: true,
                writer: memories::Writer::Agent,
                pinned: false,
            },
        ],
    )
    .await
}

/// The instance skill of the seed: created when no skill of that name exists, never changed.
pub(crate) async fn ensure_skill(pool: &PgPool, actor: Actor<'_>) -> Result<()> {
    let name = data::SKILL_NAME;
    if df_db::skills::get_skill_by_name(pool, name)
        .await?
        .is_some()
    {
        return Ok(());
    }
    let skill = df_core::skill::Skill {
        name: name.to_string(),
        description: "Write release notes from the merged pull requests.".to_string(),
        body: "# Release notes\n\nCollect the merged pull requests since the last tag and group \
               them by area.\n"
            .to_string(),
        files: Vec::new(),
    };
    df_db::skills::create_skill(pool, actor, &skill)
        .await
        .context("create the seed skill")?;
    Ok(())
}

/// A project of the suite or of the demo with the defaults the seed profiles share.
pub(crate) fn project_input(
    key: &str,
    name: &str,
    repo_url: &str,
    issue_tracker_url: Option<&str>,
    image: &str,
    adapter_command: Vec<String>,
    forge_credential: Uuid,
) -> ProjectInput {
    ProjectInput {
        key: key.into(),
        name: name.into(),
        repo_url: repo_url.into(),
        issue_tracker_url: issue_tracker_url.map(str::to_owned),
        image: image.into(),
        base_branch: data::BASE_BRANCH.into(),
        adapter_command,
        forge_credential_id: Some(forge_credential),
        webhook_wake: df_core::webhooks::WebhookWake::Members,
        branch_rewrite_policy: df_core::RewritePolicy::default(),
        agent_branch_globs: df_core::default_agent_branch_globs(),
        subtask_merge: df_core::SubtaskMerge::default(),
        continuation_summary: df_core::ContinuationSummary::default(),
    }
}

/// The projects of the suite that run a script on `factory/demo` with the default settings: key,
/// name and script.
const PLAIN_PROJECTS: [(&str, &str, &str); 20] = [
    (data::PROJECT_KEY, data::PROJECT_NAME, data::DEMO_SCRIPT),
    (
        data::RATE_LIMIT_PROJECT_KEY,
        data::RATE_LIMIT_PROJECT_NAME,
        data::RATE_LIMIT_SCRIPT,
    ),
    (
        data::RATE_LIMIT_SHORT_PROJECT_KEY,
        data::RATE_LIMIT_SHORT_PROJECT_NAME,
        data::RATE_LIMIT_SHORT_SCRIPT,
    ),
    (
        data::NETWORK_PROJECT_KEY,
        data::NETWORK_PROJECT_NAME,
        data::NETWORK_SCRIPT,
    ),
    (
        data::SECRET_PROJECT_KEY,
        data::SECRET_PROJECT_NAME,
        data::SECRET_SCRIPT,
    ),
    (
        data::PROTECTED_PROJECT_KEY,
        data::PROTECTED_PROJECT_NAME,
        data::PROTECTED_SCRIPT,
    ),
    (
        data::UNSIGNED_PROJECT_KEY,
        data::UNSIGNED_PROJECT_NAME,
        data::UNSIGNED_SCRIPT,
    ),
    (
        data::WEBHOOK_PROJECT_KEY,
        data::WEBHOOK_PROJECT_NAME,
        data::WEBHOOK_SCRIPT,
    ),
    (
        data::LIFECYCLE_PROJECT_KEY,
        data::LIFECYCLE_PROJECT_NAME,
        data::DEMO_SCRIPT,
    ),
    (
        data::CHAT_PROJECT_KEY,
        data::CHAT_PROJECT_NAME,
        data::CHAT_SCRIPT,
    ),
    (
        data::DELEGATION_PROJECT_KEY,
        data::DELEGATION_PROJECT_NAME,
        data::DELEGATION_SCRIPT,
    ),
    (
        data::RESEARCH_PROJECT_KEY,
        data::RESEARCH_PROJECT_NAME,
        data::RESEARCH_SCRIPT,
    ),
    (
        data::READ_ONLY_PROJECT_KEY,
        data::READ_ONLY_PROJECT_NAME,
        data::READ_ONLY_SCRIPT,
    ),
    (
        data::INTERRUPT_PROJECT_KEY,
        data::INTERRUPT_PROJECT_NAME,
        data::INTERRUPT_SCRIPT,
    ),
    (
        data::LANDLOCK_PROJECT_KEY,
        data::LANDLOCK_PROJECT_NAME,
        data::LANDLOCK_SCRIPT,
    ),
    (
        data::MCP_PROJECT_KEY,
        data::MCP_PROJECT_NAME,
        data::MCP_SCRIPT,
    ),
    (
        data::MEMORY_PROJECT_KEY,
        data::MEMORY_PROJECT_NAME,
        data::MEMORY_SCRIPT,
    ),
    (
        data::EGRESS_PROJECT_KEY,
        data::EGRESS_PROJECT_NAME,
        data::DEMO_SCRIPT,
    ),
    (
        data::EGRESS_OTHER_PROJECT_KEY,
        data::EGRESS_OTHER_PROJECT_NAME,
        data::DEMO_SCRIPT,
    ),
    (
        data::OAUTH_PROJECT_KEY,
        data::OAUTH_PROJECT_NAME,
        data::DEMO_SCRIPT,
    ),
];

/// The projects of the end-to-end suite: the plain ones and the three with their own settings (a
/// hidden path, another repository, merges by the parent agent).
fn projects() -> Vec<SeedProject> {
    let project = |(key, name, script)| SeedProject {
        key,
        name,
        script,
        repository: data::FORGE_REPO,
        hidden: &[],
        subtask_merge: df_core::SubtaskMerge::default(),
    };
    let mut all: Vec<SeedProject> = PLAIN_PROJECTS.into_iter().map(project).collect();
    all.extend([
        SeedProject {
            hidden: &[data::HIDDEN_GLOB],
            ..project((
                data::HIDDEN_PROJECT_KEY,
                data::HIDDEN_PROJECT_NAME,
                data::HIDDEN_SCRIPT,
            ))
        },
        SeedProject {
            repository: data::FORGE_EXISTING_BRANCH_REPO,
            ..project((
                data::EXISTING_BRANCH_PROJECT_KEY,
                data::EXISTING_BRANCH_PROJECT_NAME,
                data::EXISTING_BRANCH_SCRIPT,
            ))
        },
        SeedProject {
            subtask_merge: df_core::SubtaskMerge::ParentAgent,
            ..project((
                data::TASK_TREE_PROJECT_KEY,
                data::TASK_TREE_PROJECT_NAME,
                data::TASK_TREE_SCRIPT,
            ))
        },
    ]);
    all.extend(data::IMAGE_BUILD_PROJECTS.map(|build| SeedProject {
        repository: build.repository,
        ..project((build.key, build.name, data::DEMO_SCRIPT))
    }));
    all
}

/// The forge and model credentials, the model providers and the persona `e2e`. Returns the id of
/// the forge credential.
async fn ensure_credentials_and_persona(pool: &PgPool, actor: Actor<'_>) -> Result<Uuid> {
    let credential = ensure_credential(
        pool,
        actor,
        &CredentialRefInput {
            name: data::CREDENTIAL_NAME.into(),
            kind: token(data::CREDENTIAL_SECRET, data::CREDENTIAL_KEY)?,
        },
    )
    .await?
    .id
    .as_uuid();
    let model_credential = ensure_credential(
        pool,
        actor,
        &CredentialRefInput {
            name: data::MODEL_CREDENTIAL_NAME.into(),
            kind: token(data::MODEL_CREDENTIAL_SECRET, data::MODEL_CREDENTIAL_KEY)?,
        },
    )
    .await?;
    ensure_credential(
        pool,
        actor,
        &CredentialRefInput {
            name: data::MCP_CREDENTIAL_NAME.into(),
            kind: token(data::MCP_CREDENTIAL_SECRET, data::MCP_CREDENTIAL_KEY)?,
        },
    )
    .await?;
    let provider = ensure_model_provider(
        pool,
        actor,
        &anthropic_provider(
            &model_credential,
            data::MODEL_PROVIDER_NAME,
            &data::fake_upstream_url(),
        ),
    )
    .await?;
    ensure_model_provider(
        pool,
        actor,
        &anthropic_provider(
            &model_credential,
            data::SETTINGS_PROVIDER_NAME,
            data::SETTINGS_PROVIDER_URL,
        ),
    )
    .await?;
    let mistral = ensure_model_provider(pool, actor, &mistral_provider(&model_credential)).await?;
    ensure_persona(
        pool,
        actor,
        &PersonaInput {
            handle: data::PERSONA_HANDLE.into(),
            display_name: data::PERSONA_NAME.into(),
            commit_email: data::PERSONA_EMAIL.into(),
            description: String::new(),
            system_prompt: "You are the e2e persona.".into(),
            harness: df_core::config::CLAUDE_CODE_HARNESS.into(),
            model: data::PERSONA_MODEL.into(),
            model_provider_id: provider,
        },
    )
    .await?;
    ensure_persona(
        pool,
        actor,
        &PersonaInput {
            handle: data::MISTRAL_PERSONA_HANDLE.into(),
            display_name: data::MISTRAL_PERSONA_NAME.into(),
            commit_email: data::MISTRAL_PERSONA_EMAIL.into(),
            description: String::new(),
            system_prompt: "You are the e2e Mistral Vibe persona.".into(),
            harness: df_core::config::MISTRAL_VIBE_HARNESS.into(),
            model: data::MISTRAL_PERSONA_MODEL.into(),
            model_provider_id: mistral,
        },
    )
    .await?;
    Ok(credential)
}

/// The secret reference of key `key` of Secret `secret` in the instance namespace.
pub(crate) fn k8s_ref(secret: &str, key: &str) -> Result<SecretRef> {
    SecretRef::parse(&format!("k8s://{secret}/{key}")).context("secret reference")
}

/// The kind of a seeded reference: a fixed token in key `key` of Secret `secret`.
pub(crate) fn token(secret: &str, key: &str) -> Result<CredentialKind> {
    Ok(CredentialKind::Token {
        secret_ref: k8s_ref(secret, key)?,
    })
}

/// The credential reference `wanted`, written when it is missing or differs.
pub(crate) async fn ensure_credential(
    pool: &PgPool,
    actor: Actor<'_>,
    wanted: &CredentialRefInput,
) -> Result<CredentialRef> {
    let existing = list_credential_refs(pool)
        .await?
        .into_iter()
        .find(|c| c.name == wanted.name);
    match existing {
        Some(c) if c.kind == wanted.kind => Ok(c),
        other => save_credential_ref(pool, actor, other.map(|c| c.id.as_uuid()), wanted)
            .await
            .context("save credential reference"),
    }
}

/// An Anthropic Messages provider `name` with the upstream `upstream_url` and the persona model.
fn anthropic_provider(
    credential: &CredentialRef,
    name: &str,
    upstream_url: &str,
) -> ModelProviderInput {
    ModelProviderInput {
        name: name.into(),
        kind: df_core::model_provider::ProviderKind::Generic,
        credential_ref_id: credential.id.as_uuid(),
        scheme: CredentialScheme::XApiKey,
        credential_header: None,
        credential_prefix: None,
        headers: Vec::new(),
        apis: vec![ProviderApi {
            wire_api: WireApi::AnthropicMessages,
            upstream_url: upstream_url.into(),
        }],
        models: vec![ProviderModel {
            model_id: data::PERSONA_MODEL.into(),
            wire_api: WireApi::AnthropicMessages,
            limits: None,
        }],
    }
}

/// The Mistral provider of the seed: kind `mistral`, Chat Completions at `https://api.mistral.ai`,
/// scheme `bearer`, with the mistral-vibe persona's model. Never called in the suite (the cluster
/// has no route to api.mistral.ai); it shares the model credential reference.
fn mistral_provider(credential: &CredentialRef) -> ModelProviderInput {
    ModelProviderInput {
        name: data::MISTRAL_PROVIDER_NAME.into(),
        kind: df_core::model_provider::ProviderKind::Mistral,
        credential_ref_id: credential.id.as_uuid(),
        scheme: CredentialScheme::Bearer,
        credential_header: None,
        credential_prefix: None,
        headers: Vec::new(),
        apis: vec![ProviderApi {
            wire_api: WireApi::OpenAiChat,
            upstream_url: data::MISTRAL_PROVIDER_URL.into(),
        }],
        models: vec![ProviderModel {
            model_id: data::MISTRAL_PERSONA_MODEL.into(),
            wire_api: WireApi::OpenAiChat,
            limits: None,
        }],
    }
}

/// The model provider `wanted`, written when it is missing or differs.
pub(crate) async fn ensure_model_provider(
    pool: &PgPool,
    actor: Actor<'_>,
    wanted: &ModelProviderInput,
) -> Result<Uuid> {
    let existing = list_model_providers(pool)
        .await?
        .into_iter()
        .find(|p| p.input.name == wanted.name);
    if let Some(p) = &existing
        && p.input == *wanted
    {
        return Ok(p.id);
    }
    let saved = save_model_provider(pool, actor, existing.map(|p| p.id), wanted)
        .await
        .context("save model provider")?;
    Ok(saved.id)
}

/// The persona `wanted`, written when it is missing or differs.
pub(crate) async fn ensure_persona(
    pool: &PgPool,
    actor: Actor<'_>,
    wanted: &PersonaInput,
) -> Result<Uuid> {
    let existing = list_personas(pool)
        .await?
        .into_iter()
        .find(|p| p.handle == wanted.handle);
    if let Some(p) = &existing
        && p.display_name == wanted.display_name
        && p.commit_email == wanted.commit_email
        && p.system_prompt == wanted.system_prompt
        && p.description == wanted.description
        && p.harness == wanted.harness
        && p.model == wanted.model
        && p.model_provider_id == wanted.model_provider_id
    {
        return Ok(p.id);
    }
    let id = existing.map(|p| p.id);
    let saved = save_persona(pool, actor, id, wanted)
        .await
        .context("save persona")?;
    Ok(saved.id)
}

/// The project `wanted` with the hidden globs `hidden`, written when it is missing or differs.
/// Returns its id.
pub(crate) async fn ensure_project(
    pool: &PgPool,
    actor: Actor<'_>,
    wanted: &ProjectInput,
    hidden: &[&str],
) -> Result<Uuid> {
    let key = wanted.key.as_str();
    let existing = get_project_by_key(pool, key).await?;
    let id = match &existing {
        Some(p)
            if p.name == wanted.name
                && p.repo_url == wanted.repo_url
                && p.issue_tracker_url == wanted.issue_tracker_url
                && p.image == wanted.image
                && p.base_branch == wanted.base_branch
                && p.adapter_command == wanted.adapter_command
                && p.forge_credential_id == wanted.forge_credential_id
                && p.webhook_wake == wanted.webhook_wake
                && p.subtask_merge == wanted.subtask_merge =>
        {
            p.id
        }
        other => {
            save_project(pool, actor, other.as_ref().map(|p| p.id), wanted)
                .await
                .with_context(|| format!("save project {key}"))?
                .id
        }
    };
    let mut policy = push_policy(pool, id).await?;
    if policy.hidden_globs != hidden {
        policy.hidden_globs = hidden.iter().map(|glob| (*glob).to_owned()).collect();
        update_project_checked(pool, actor, id, wanted, Some(&policy), None, &|_, _| true)
            .await
            .with_context(|| format!("save push policy of project {key}"))?;
    }
    Ok(id)
}
