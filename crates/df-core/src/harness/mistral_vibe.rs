//! The Mistral Vibe configuration document (mistral-vibe-harness design D2, D10), delivered as
//! the file `.vibe/config.toml` below `HOME`: the provider `df` at the gateway's inference
//! endpoint, whose backend follows the provider kind, a replacement for Vibe's built-in `mistral`
//! provider (so its default provider never points at api.mistral.ai), `vibe_base_url` at the
//! inference endpoint so first-party requests stay at the gateway, the persona's model as the
//! only and active model, and every network feature off.

use super::ConfigInput;
use crate::model_provider::WireApi;

/// The name of the gateway provider the document defines.
const PROVIDER: &str = "df";

/// The name of Vibe's built-in provider, which the document replaces by name (Vibe merges its
/// `DEFAULT_PROVIDERS` into the effective config by name). It stays `backend = "generic"` for
/// every kind, so Vibe's default provider never points at api.mistral.ai; its `api_base` is the
/// gateway's, so even an accidental use stays inside the perimeter.
const BUILTIN_PROVIDER: &str = "mistral";

/// The fixed file `.vibe/trusted_folders.toml`: the workspace is trusted, so Vibe reads the
/// repository's `AGENTS.md` and its `.vibe/` configuration without asking (design D2).
pub(super) const TRUSTED_FOLDERS: &str = "trusted = [\"/data/repo\"]\nuntrusted = []\n";

/// The document of design D2/D10 as a serde struct, serialized with `toml`: the serializer
/// escapes the model ID and the base URLs, so neither can inject keys into the document. The
/// field order is the document's order, values before the tables, as TOML requires.
#[derive(serde::Serialize)]
struct Config {
    active_model: String,
    default_approval_policy: &'static str,
    enable_telemetry: bool,
    enable_model_catalog: bool,
    enable_builtin_models: bool,
    enable_update_checks: bool,
    enable_connectors: bool,
    enable_pr_monitoring: bool,
    enable_otel: bool,
    vibe_base_url: String,
    session_logging: SessionLogging,
    providers: Vec<Provider>,
    models: Vec<Model>,
}

#[derive(serde::Serialize)]
struct SessionLogging {
    generate_titles: bool,
}

#[derive(serde::Serialize)]
struct Provider {
    name: &'static str,
    api_base: String,
    api_key_env_var: &'static str,
    api_style: &'static str,
    backend: &'static str,
}

#[derive(serde::Serialize)]
struct Model {
    name: String,
    provider: &'static str,
    alias: String,
}

/// Renders the document of design D2/D10. `limits` are not rendered: the verified Vibe schema of
/// task 1.7 takes no limit keys in the design's model entry, and the Mistral preset models carry
/// none. The backend of the provider `df` follows the provider kind: `mistral` speaks Mistral's
/// dialect (reasoning as `thinking` chunks), `generic` the plain wire format. `vibe_base_url` is
/// the inference endpoint without `/v1`, so Vibe's first-party requests (the managed-config fetch
/// of a `mistral` backend) reach the gateway, which answers 404 and Vibe carries on. Web search
/// is a built-in connector in Vibe 3.2, off through `enable_connectors = false`; the document
/// does not list it in `disabled_tools`, where Vibe warns that the name matches no tool.
pub(super) fn render_config(input: &ConfigInput<'_>) -> String {
    let api_base = format!("{}/v1", input.base_url);
    let style = api_style(input.wire_api);
    let config = Config {
        active_model: input.model_id.to_owned(),
        default_approval_policy: "auto-approve",
        enable_telemetry: false,
        enable_model_catalog: false,
        enable_builtin_models: false,
        enable_update_checks: false,
        enable_connectors: false,
        enable_pr_monitoring: false,
        enable_otel: false,
        vibe_base_url: input.base_url.to_owned(),
        session_logging: SessionLogging {
            generate_titles: false,
        },
        providers: vec![
            Provider {
                name: PROVIDER,
                api_base: api_base.clone(),
                api_key_env_var: "MISTRAL_API_KEY",
                api_style: style,
                backend: input.provider_kind.as_str(),
            },
            Provider {
                name: BUILTIN_PROVIDER,
                api_base,
                api_key_env_var: "MISTRAL_API_KEY",
                api_style: style,
                backend: "generic",
            },
        ],
        models: vec![Model {
            name: input.model_id.to_owned(),
            provider: PROVIDER,
            alias: input.model_id.to_owned(),
        }],
    };
    toml::to_string(&config).expect("a struct of strings, booleans and lists always serializes")
}

/// The `api_style` of the provider for `wire_api` (verified against Vibe 3.2.4, task 1.7).
const fn api_style(wire_api: WireApi) -> &'static str {
    match wire_api {
        WireApi::OpenAiChat => "openai",
        WireApi::OpenAiResponses => "openai-responses",
        WireApi::AnthropicMessages => "anthropic",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_provider::ProviderKind;

    const BASE_URL: &str = "https://gateway.example:8443/inference";

    fn render(model_id: &str, wire_api: WireApi, kind: ProviderKind) -> String {
        render_config(&ConfigInput {
            base_url: BASE_URL,
            model_id,
            wire_api,
            limits: None,
            provider_kind: kind,
        })
    }

    fn parse(document: &str) -> toml::Table {
        toml::from_str(document).expect("the document is TOML")
    }

    #[test]
    fn the_document_for_mistral_large_4_equals_the_design_example() {
        let document = render(
            "mistral-large-4",
            WireApi::OpenAiChat,
            ProviderKind::Generic,
        );
        parse(&document);
        assert_eq!(
            document,
            include_str!("../../testdata/mistral-vibe-config.toml")
        );
    }

    #[test]
    fn the_document_for_a_mistral_kind_provider_equals_its_fixture() {
        let document = render(
            "mistral-large-4",
            WireApi::OpenAiChat,
            ProviderKind::Mistral,
        );
        parse(&document);
        assert_eq!(
            document,
            include_str!("../../testdata/mistral-vibe-config-kind-mistral.toml")
        );
    }

    #[test]
    fn the_document_names_the_model_the_provider_and_the_placeholder_key_variable() {
        let document = parse(&render(
            "mistral-large-4",
            WireApi::OpenAiChat,
            ProviderKind::Generic,
        ));
        assert_eq!(document["active_model"].as_str(), Some("mistral-large-4"));
        assert_eq!(
            document["default_approval_policy"].as_str(),
            Some("auto-approve")
        );
        let provider = &document["providers"][0];
        assert_eq!(provider["name"].as_str(), Some("df"));
        assert_eq!(
            provider["api_base"].as_str(),
            Some("https://gateway.example:8443/inference/v1")
        );
        assert_eq!(
            provider["api_key_env_var"].as_str(),
            Some("MISTRAL_API_KEY")
        );
        assert_eq!(provider["backend"].as_str(), Some("generic"));
        let model = &document["models"][0];
        assert_eq!(model["name"].as_str(), Some("mistral-large-4"));
        assert_eq!(model["provider"].as_str(), Some("df"));
        assert_eq!(model["alias"].as_str(), Some("mistral-large-4"));
    }

    #[test]
    fn the_backend_follows_the_provider_kind() {
        for (kind, expected) in [
            (ProviderKind::Generic, "generic"),
            (ProviderKind::Mistral, "mistral"),
        ] {
            let document = parse(&render("m", WireApi::OpenAiChat, kind));
            let providers = document["providers"].as_array().unwrap();
            assert_eq!(providers[0]["name"].as_str(), Some("df"));
            assert_eq!(
                providers[0]["backend"].as_str(),
                Some(expected),
                "{kind}: {document:?}"
            );
            // The replacement of Vibe's built-in provider stays generic for every kind.
            assert_eq!(providers[1]["name"].as_str(), Some("mistral"));
            assert_eq!(
                providers[1]["backend"].as_str(),
                Some("generic"),
                "{kind}: {document:?}"
            );
        }
    }

    #[test]
    fn the_document_sets_the_base_url_for_first_party_requests() {
        for kind in [ProviderKind::Generic, ProviderKind::Mistral] {
            let document = parse(&render("m", WireApi::OpenAiChat, kind));
            assert_eq!(
                document["vibe_base_url"].as_str(),
                Some(BASE_URL),
                "{kind}: {document:?}"
            );
        }
    }

    #[test]
    fn the_rendered_document_round_trips_the_model_id_and_the_base_urls() {
        // The serializer escapes what TOML defines; parsing the document back returns the
        // values unchanged, also when they contain quotes, backslashes or control characters.
        let model_id = "mistral-\"large\"\\\t4";
        let document = parse(&render(
            model_id,
            WireApi::OpenAiChat,
            ProviderKind::Generic,
        ));
        assert_eq!(document["active_model"].as_str(), Some(model_id));
        let model = &document["models"][0];
        assert_eq!(model["name"].as_str(), Some(model_id));
        assert_eq!(model["alias"].as_str(), Some(model_id));
        assert_eq!(document["vibe_base_url"].as_str(), Some(BASE_URL));
        for provider in document["providers"].as_array().unwrap() {
            assert_eq!(
                provider["api_base"].as_str(),
                Some("https://gateway.example:8443/inference/v1")
            );
        }
    }

    #[test]
    fn the_document_replaces_the_builtin_mistral_provider_with_a_generic_one() {
        // Vibe merges its DEFAULT_PROVIDERS into the effective config by name (live-test finding,
        // task 7.6): without a replacement, the built-in `mistral` provider (backend `mistral`,
        // key variable MISTRAL_API_KEY) makes Vibe fetch the org managed config from
        // chat.mistral.ai with the run's key. An entry named `mistral` replaces the built-in
        // one; with `backend = "generic"` no Mistral-backend provider exists, so Vibe attempts
        // no first-party call.
        let document = parse(&render(
            "mistral-large-4",
            WireApi::OpenAiChat,
            ProviderKind::Generic,
        ));
        let providers = document["providers"].as_array().unwrap();
        assert_eq!(providers.len(), 2);
        assert_eq!(providers[0]["name"].as_str(), Some("df"));
        let replacement = &providers[1];
        assert_eq!(replacement["name"].as_str(), Some("mistral"));
        assert_eq!(replacement["backend"].as_str(), Some("generic"));
        assert_eq!(
            replacement["api_base"].as_str(),
            Some("https://gateway.example:8443/inference/v1")
        );
        assert_eq!(
            replacement["api_key_env_var"].as_str(),
            Some("MISTRAL_API_KEY")
        );
    }

    #[test]
    fn the_api_style_follows_the_wire_api() {
        for (wire_api, style) in [
            (WireApi::OpenAiChat, "openai"),
            (WireApi::OpenAiResponses, "openai-responses"),
            (WireApi::AnthropicMessages, "anthropic"),
        ] {
            let document = parse(&render("m", wire_api, ProviderKind::Generic));
            for provider in document["providers"].as_array().unwrap() {
                assert_eq!(provider["api_style"].as_str(), Some(style));
            }
        }
    }

    #[test]
    fn every_network_feature_is_off() {
        let document = parse(&render("m", WireApi::OpenAiChat, ProviderKind::Generic));
        for key in [
            "enable_telemetry",
            "enable_model_catalog",
            "enable_builtin_models",
            "enable_update_checks",
            "enable_connectors",
            "enable_pr_monitoring",
            "enable_otel",
        ] {
            assert_eq!(document[key].as_bool(), Some(false), "{key}");
        }
        assert_eq!(
            document["session_logging"]["generate_titles"].as_bool(),
            Some(false)
        );
    }

    #[test]
    fn web_search_is_not_listed_in_disabled_tools() {
        // In Vibe 3.2 web search is a built-in connector, off through `enable_connectors = false`;
        // listing it in `disabled_tools` makes Vibe warn that the name matches no tool.
        let document = parse(&render("m", WireApi::OpenAiChat, ProviderKind::Generic));
        assert!(document.get("disabled_tools").is_none(), "{document:?}");
    }

    #[test]
    fn a_model_id_cannot_inject_toml() {
        let document = render(
            "x\"\n[injected]",
            WireApi::OpenAiChat,
            ProviderKind::Generic,
        );
        let parsed = parse(&document);
        assert_eq!(parsed["active_model"].as_str(), Some("x\"\n[injected]"));
        assert_eq!(parsed["models"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn the_trusted_workspace_file_trusts_the_repository() {
        let parsed = parse(TRUSTED_FOLDERS);
        let trusted = parsed["trusted"].as_array().unwrap();
        assert_eq!(trusted.len(), 1);
        assert_eq!(trusted[0].as_str(), Some("/data/repo"));
        assert_eq!(parsed["untrusted"].as_array().map(Vec::len), Some(0));
    }
}
