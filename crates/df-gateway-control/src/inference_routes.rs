//! The inference part of the policy snapshot: each run's model provider as a finished route
//! (wire API, upstream URLs, credential scheme, rendered headers) and the provider credentials
//! the routes refer to (iter3-inference-gateway design D7, D8).

use std::collections::{HashMap, HashSet};

use df_core::header_template::{self, TemplateVars};
use df_core::{CredentialKind, CredentialRef, SecretStore, harness};
use df_db::ActiveRun;
use df_db::model_providers::{self, RunModelProvider};
use df_proto::gateway::v1 as pb;
use secrecy::ExposeSecret;

use df_gateway::convert::{scheme_to_proto, wire_api_to_proto};

/// The route of `run`: the wire API of its persona's model, the upstream of every API the
/// provider offers and the headers rendered for the run. `None` (with a warning) if the
/// harness cannot use the model's wire API or a header does not render; the run then gets no
/// model access.
pub(super) fn route(run: &ActiveRun, found: &RunModelProvider) -> Option<pb::InferenceRoute> {
    let input = &found.provider.input;
    let chosen = found.model.wire_api;
    if let Err(error) = harness::check_compatible(&found.harness, chosen, input.scheme) {
        tracing::warn!(run = %run.run_id, harness = %found.harness, provider = %input.name, %error, "no inference route: incompatible model");
        return None;
    }
    let task_id = run.task_id.to_string();
    let run_id = run.run_id.to_string();
    let persona_id = run.persona_id.to_string();
    let vars = TemplateVars {
        task_id: &task_id,
        task_key: &run.task_key,
        run_id: &run_id,
        project_key: &run.project_key,
        persona_id: &persona_id,
    };
    let mut headers = Vec::with_capacity(input.headers.len());
    for header in &input.headers {
        match header_template::render(&header.template, &vars) {
            Ok(value) => headers.push(pb::Header {
                name: header.name.clone(),
                value,
            }),
            Err(error) => {
                tracing::warn!(run = %run.run_id, provider = %input.name, header = %header.name, %error, "no inference route: header does not render");
                return None;
            }
        }
    }
    Some(pb::InferenceRoute {
        wire_api: wire_api_to_proto(chosen).into(),
        upstreams: input
            .apis
            .iter()
            .map(|api| pb::ApiUpstream {
                wire_api: wire_api_to_proto(api.wire_api).into(),
                upstream_url: api.upstream_url.clone(),
            })
            .collect(),
        credential_ref: input.credential_ref_id.to_string(),
        scheme: scheme_to_proto(input.scheme).into(),
        credential_header: input.credential_header.clone().unwrap_or_default(),
        credential_prefix: input.credential_prefix.clone().unwrap_or_default(),
        headers,
    })
}

/// The route of the factory minion's calls and its credential, `None` while the minion is off.
/// The header templates are not rendered: the gateway renders them for each call. A selected
/// model that is gone, or whose provider no longer offers its wire API, gives no route (with a
/// warning): the database refuses both, so this is a backstop.
pub(super) async fn minion_route(
    pool: &df_db::PgPool,
    secrets: &dyn SecretStore,
    references: &[CredentialRef],
) -> Result<Option<(pb::MinionRoute, HashMap<String, pb::ProviderCredential>)>, df_db::DbError> {
    let Some(setting) = df_db::minion::get_minion(pool).await? else {
        return Ok(None);
    };
    let Some(provider) = model_providers::get_model_provider(pool, setting.provider_id).await?
    else {
        return Ok(None);
    };
    let input = &provider.input;
    let found = provider.model(&setting.model_id).and_then(|model| {
        let api = input
            .apis
            .iter()
            .find(|api| api.wire_api == model.wire_api)?;
        Some((model, api))
    });
    let Some((model, api)) = found else {
        tracing::warn!(provider = %input.name, model = %setting.model_id, "no minion route: the model or its wire API is gone");
        return Ok(None);
    };
    let route = pb::MinionRoute {
        wire_api: wire_api_to_proto(model.wire_api).into(),
        upstream_url: api.upstream_url.clone(),
        model_id: model.model_id.clone(),
        max_output_tokens: model
            .limits
            .and_then(|limits| u32::try_from(limits.max_output_tokens).ok())
            .unwrap_or_default(),
        reasoning_effort: setting.reasoning_effort.unwrap_or_default(),
        credential_ref: input.credential_ref_id.to_string(),
        scheme: scheme_to_proto(input.scheme).into(),
        credential_header: input.credential_header.clone().unwrap_or_default(),
        credential_prefix: input.credential_prefix.clone().unwrap_or_default(),
        headers: input
            .headers
            .iter()
            .map(|header| pb::Header {
                name: header.name.clone(),
                value: header.template.clone(),
            })
            .collect(),
    };
    let wanted = HashSet::from([route.credential_ref.as_str()]);
    let credentials = credentials_for(secrets, &wanted, references).await;
    Ok(Some((route, credentials)))
}

/// The credentials of the routes in `sandboxes`, read once per credential reference. A credential
/// that cannot be read is left out with a warning (never its value); the route stays, so the
/// gateway answers its requests with its own error.
pub(super) async fn credentials(
    secrets: &dyn SecretStore,
    sandboxes: &[pb::SandboxEntry],
    references: &[CredentialRef],
) -> HashMap<String, pb::ProviderCredential> {
    let wanted: HashSet<&str> = sandboxes
        .iter()
        .filter_map(|sandbox| sandbox.inference.as_ref())
        .map(|route| route.credential_ref.as_str())
        .collect();
    credentials_for(secrets, &wanted, references).await
}

/// The credentials of the references whose ids are in `wanted`, read once per reference. One
/// that cannot be read is left out with a warning (never its value).
pub(super) async fn credentials_for(
    secrets: &dyn SecretStore,
    wanted: &HashSet<&str>,
    references: &[CredentialRef],
) -> HashMap<String, pb::ProviderCredential> {
    let mut found = HashMap::new();
    for reference in references {
        let key = reference.id.to_string();
        if !wanted.contains(key.as_str()) {
            continue;
        }
        // A private key must never reach an upstream as a bearer token.
        let CredentialKind::Token { secret_ref } = &reference.kind else {
            tracing::warn!(credential = %reference.name, kind = reference.kind.kind_name().as_str(), "credential is not a token; its inference routes or MCP servers stay without credential");
            continue;
        };
        match secrets.get(secret_ref).await {
            Ok(value) => {
                found.insert(
                    key,
                    pb::ProviderCredential {
                        value: value.expose_secret().to_string(),
                    },
                );
            }
            Err(error) => {
                tracing::warn!(%error, credential = %reference.name, "credential unavailable; its inference routes or MCP servers stay without credential");
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use df_core::model_provider::{
        CredentialScheme, HeaderTemplate, ProviderApi, ProviderModel, WireApi,
    };
    use df_db::model_providers::{ModelProviderInput, ModelProviderRecord};
    use uuid::Uuid;

    use super::*;

    fn run(task_id: Uuid) -> ActiveRun {
        ActiveRun {
            run_id: Uuid::now_v7(),
            pod_ip: "10.0.0.1".into(),
            task_id,
            task_key: "DF-7".into(),
            run_number: 1,
            project_id: Uuid::now_v7(),
            project_key: "DF".into(),
            persona_id: Uuid::now_v7(),
            repo_url: "https://example.test/r.git".into(),
            base_branch: "main".into(),
            task_branch: "factory/task/DF-7".into(),
            rewrite_policy: df_core::RewritePolicy::WithLease,
            commit_identity: df_core::CommitIdentity {
                name: "Linus".into(),
                email: "linus@example.org".into(),
            },
            signing_public_key: None,
            forge_credential: None,
            read_only: false,
        }
    }

    fn found(model_api: WireApi, apis: &[WireApi], template: &str) -> RunModelProvider {
        RunModelProvider {
            harness: "claude-code".into(),
            model: ProviderModel {
                model_id: "m".into(),
                wire_api: model_api,
                limits: None,
            },
            provider: ModelProviderRecord {
                id: Uuid::now_v7(),
                input: ModelProviderInput {
                    name: "p".into(),
                    kind: df_core::model_provider::ProviderKind::Generic,
                    credential_ref_id: Uuid::now_v7(),
                    scheme: CredentialScheme::XApiKey,
                    credential_header: None,
                    credential_prefix: None,
                    headers: vec![HeaderTemplate {
                        name: "x-session".into(),
                        template: template.into(),
                    }],
                    apis: apis
                        .iter()
                        .map(|api| ProviderApi {
                            wire_api: *api,
                            upstream_url: "https://llm.example.test".into(),
                        })
                        .collect(),
                    models: Vec::new(),
                },
            },
        }
    }

    #[test]
    fn two_runs_of_a_task_get_the_same_rendered_header() {
        let task = Uuid::now_v7();
        let provider = found(
            WireApi::AnthropicMessages,
            &[WireApi::AnthropicMessages],
            "{{ task_id | sha256 }}",
        );

        let first = route(&run(task), &provider).unwrap();
        let second = route(&run(task), &provider).unwrap();
        let other = route(&run(Uuid::now_v7()), &provider).unwrap();

        assert_eq!(first.headers, second.headers);
        assert_ne!(first.headers, other.headers);
    }

    #[test]
    fn the_wire_api_of_the_model_decides_the_route() {
        let mut provider = found(
            WireApi::OpenAiChat,
            &[WireApi::OpenAiChat, WireApi::AnthropicMessages],
            "x",
        );
        provider.harness = "opencode".into();

        let route = route(&run(Uuid::now_v7()), &provider).unwrap();

        assert_eq!(route.wire_api(), pb::WireApi::OpenaiChat);
        assert_eq!(
            route.upstreams.len(),
            2,
            "every offered API stays reachable"
        );
    }

    #[test]
    fn a_saved_provider_with_the_api_key_header_makes_the_upstream_get_that_header() {
        let mut provider = found(
            WireApi::AnthropicMessages,
            &[WireApi::AnthropicMessages],
            "x",
        );
        provider.provider.input.scheme = CredentialScheme::Header;
        provider.provider.input.credential_header = Some("api-key".into());

        let route = route(&run(Uuid::now_v7()), &provider).unwrap();

        let client: hyper::HeaderMap = [
            ("api-key", "df-placeholder"),
            ("authorization", "Bearer df-placeholder"),
        ]
        .into_iter()
        .map(|(name, value)| {
            (
                hyper::header::HeaderName::from_static(name),
                hyper::header::HeaderValue::from_static(value),
            )
        })
        .collect();
        let sent =
            df_gateway::inference::headers::upstream_headers(&client, &route, "sk-real").unwrap();
        assert_eq!(sent.get("api-key").unwrap(), "sk-real");
        assert!(sent.get("authorization").is_none());
        assert_eq!(sent.get_all("api-key").iter().count(), 1);
    }

    #[test]
    fn a_model_the_harness_cannot_use_gives_no_route() {
        let provider = found(WireApi::OpenAiChat, &[WireApi::OpenAiChat], "x");
        assert!(route(&run(Uuid::now_v7()), &provider).is_none());
    }

    #[test]
    fn a_header_that_does_not_render_gives_no_route() {
        let provider = found(
            WireApi::AnthropicMessages,
            &[WireApi::AnthropicMessages],
            "{{ nope }}",
        );
        assert!(route(&run(Uuid::now_v7()), &provider).is_none());
    }

    /// A model provider route or an MCP server whose reference is a GitHub App gets no
    /// credential, and the secret store is not read for it: a private key must never reach an
    /// upstream as a bearer token.
    #[tokio::test]
    async fn a_github_app_reference_gets_no_credential_and_its_key_is_not_read() {
        let app = CredentialRef {
            id: df_core::CredentialRefId::new(),
            name: "gh-app".into(),
            kind: CredentialKind::GitHubApp {
                secret_ref: df_core::SecretRef::parse("k8s://gh-app/private-key").unwrap(),
                app_id: 1,
                installation_id: 2,
                api_url: df_core::ApiUrl::parse("https://api.github.com").unwrap(),
            },
        };
        let secrets = df_core::testing::FakeSecretStore::new();
        secrets.insert(app.secret_ref().unwrap(), "-----BEGIN RSA PRIVATE KEY-----");
        let key = app.id.to_string();
        let wanted = HashSet::from([key.as_str()]);

        let found = credentials_for(&secrets, &wanted, std::slice::from_ref(&app)).await;

        assert!(found.is_empty());
        assert!(secrets.calls().is_empty());
    }
}
