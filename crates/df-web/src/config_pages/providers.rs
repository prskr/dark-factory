//! Model provider pages (`specs/model-providers/spec.md`): the upstream model services the
//! gateway forwards to, with their wire APIs, credential scheme and extra headers.

use axum::extract::{Form, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Router};
use df_core::CredentialRef;
use df_core::harness;
use df_core::model_provider::{
    CredentialScheme, HeaderTemplate, ProviderApi, ProviderConfig, ProviderError, ProviderKind,
    WireApi,
};
use df_db::DbError;
use df_db::catalog::Actor;
use df_db::model_providers::{ModelProviderInput, ModelProviderRecord};
use maud::{Markup, html};
use serde::Deserialize;
use std::collections::BTreeMap;
use uuid::Uuid;

use self::models::{ModelRow, PresetModel};
use super::{
    FormTarget, Tab, chosen_token, conflict, create_button, form_grid, full_row, list_header,
    list_page, tabbed_form, wider_modal,
};
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::TabsStyle;
use crate::components::forms::invalid as invalid_attr;
use crate::components::forms::{
    INPUT_CLASS, SELECT_CLASS, described_by, field, field_with_markup_hint, select_chevron,
    select_field_with_hint,
};
use crate::components::{
    Cell, FormErrors, ICON_BUTTON_CLASS, Icon, actions_cell, data_table, empty_panel, entry_link,
    entry_tr, field_label, icon, legend_label, name_cell, select_field, separator, td, text_field,
    th,
};
use crate::htmx::Region;
use crate::layout::{Nav, Shell};
use crate::responses::{htmx_location, internal_error, invalid, not_found};

mod minion;
mod models;
mod page;

pub(super) fn routes() -> Router<WebState> {
    Router::new()
        .route("/model-providers", get(list).post(create))
        .route("/model-providers/minion", post(minion::save))
        .route("/model-providers/new", get(new))
        .route("/model-providers/preset", get(preset_form))
        .route("/model-providers/refresh", post(refresh))
        .route(
            "/model-providers/{id}",
            get(page::page).post(update).merge(delete(remove)),
        )
}

/// The compatible providers for the persona form: id and name.
pub(super) fn compatible_options(
    providers: &[ModelProviderRecord],
    harness_name: &str,
) -> Vec<(String, String)> {
    providers
        .iter()
        .filter(|provider| {
            harness::check_provider_compatible(
                harness_name,
                &provider.wire_apis(),
                provider.input.scheme,
            )
            .is_ok()
        })
        .map(|provider| (provider.id.to_string(), provider.input.name.clone()))
        .collect()
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub(super) struct ProviderForm {
    name: String,
    kind: String,
    credential_ref_id: String,
    scheme: String,
    credential_header: String,
    credential_prefix: String,
    /// One `Name: template` per line.
    headers: String,
    api_anthropic_messages: String,
    url_anthropic_messages: String,
    api_openai_chat: String,
    url_openai_chat: String,
    api_openai_responses: String,
    url_openai_responses: String,
    /// The provider being edited; empty when creating.
    entity_id: String,
    /// The open tab of the settings page (posted by the page style of the form).
    tab: String,
    /// The model rows (`model_id_<n>` and so on), see [`ProviderForm::with_models`].
    #[serde(flatten)]
    fields: BTreeMap<String, String>,
    #[serde(skip)]
    models: Vec<ModelRow>,
}

/// A provider configuration the form can be prefilled with. Presets are not stored.
struct Preset {
    id: &'static str,
    label: &'static str,
    kind: ProviderKind,
    apis: &'static [(WireApi, &'static str)],
    scheme: CredentialScheme,
    headers: &'static [(&'static str, &'static str)],
    models: &'static [PresetModel],
}

const MODELS_TAB: &str = "models";

/// The text an example token shows next to the prefix. A fixed text, never derived from the
/// credential: the control plane does not read the Secret for this form.
const EXAMPLE_TOKEN: &str = "sk-…example…4f7a";

/// The hint of the extra headers while the scheme allows them.
const HEADERS_HINT: &str = "One “Name: value” per line. Values are templates over task_id, task_key, run_id, project_key and persona_id with the sha256 filter, for example {{ task_id | sha256 }}.";

const fn model(id: &'static str, wire_api: WireApi, context: i64, output: i64) -> PresetModel {
    PresetModel {
        id,
        wire_api,
        context,
        output,
    }
}

/// Limits from `OpenCode`'s catalog snapshot (2.2.5).
const CLAUDE_MODELS: &[PresetModel] = &[
    model(
        "claude-opus-5-5",
        WireApi::AnthropicMessages,
        1_000_000,
        128_000,
    ),
    model(
        "claude-sonnet-5-5",
        WireApi::AnthropicMessages,
        1_000_000,
        128_000,
    ),
    model(
        "claude-haiku-5-5",
        WireApi::AnthropicMessages,
        1_000_000,
        128_000,
    ),
];

const OPENAI_MODELS: &[PresetModel] = &[
    model("gpt-6-luna", WireApi::OpenAiResponses, 1_050_000, 128_000),
    model(
        "gpt-6.1-terra",
        WireApi::OpenAiResponses,
        1_050_000,
        128_000,
    ),
    model("gpt-6.1-sol", WireApi::OpenAiResponses, 1_050_000, 128_000),
    model("gpt-6-astra", WireApi::OpenAiResponses, 1_050_000, 128_000),
];

const OPENCODE_GO_MODELS: &[PresetModel] = &[
    model("glm-5.3", WireApi::OpenAiChat, 1_000_000, 131_072),
    model("kimi-k3", WireApi::OpenAiChat, 1_048_576, 131_072),
    model("deepseek-v4-pro", WireApi::OpenAiChat, 1_000_000, 384_000),
    model("minimax-m3", WireApi::AnthropicMessages, 1_000_000, 131_072),
    model(
        "qwen3.8-max",
        WireApi::AnthropicMessages,
        1_000_000,
        131_072,
    ),
    model(
        "claude-haiku-5-5",
        WireApi::AnthropicMessages,
        1_000_000,
        128_000,
    ),
    model("gpt-6-luna", WireApi::OpenAiResponses, 1_050_000, 128_000),
];

/// The models of the Mistral preset (design D6, checked against the API in task 1.8): all on
/// Chat Completions, context window 1048576 each; the max output tokens are set by hand because
/// `/v1/models` lists none (task 1.8).
const MISTRAL_MODELS: &[PresetModel] = &[
    model("mistral-5-flash", WireApi::OpenAiChat, 1_048_576, 262_144),
    model("mistral-5-nano", WireApi::OpenAiChat, 1_048_576, 262_144),
    model("mistral-large-4", WireApi::OpenAiChat, 1_048_576, 262_144),
    model("zai-glm-5", WireApi::OpenAiChat, 1_048_576, 131_072),
    model("zai-glm-5-3-flash", WireApi::OpenAiChat, 1_048_576, 131_072),
    model("zai-glm-5-3", WireApi::OpenAiChat, 1_048_576, 131_072),
    model(
        "deepseek-v4-1-flash-1017",
        WireApi::OpenAiChat,
        1_048_576,
        1_048_576,
    ),
];

const PRESETS: [Preset; 5] = [
    Preset {
        id: "anthropic",
        label: "Anthropic",
        kind: ProviderKind::Generic,
        apis: &[(WireApi::AnthropicMessages, "https://api.anthropic.com")],
        scheme: CredentialScheme::XApiKey,
        headers: &[],
        models: CLAUDE_MODELS,
    },
    Preset {
        id: "claude-subscription",
        label: "Claude subscription",
        kind: ProviderKind::Generic,
        apis: &[(WireApi::AnthropicMessages, "https://api.anthropic.com")],
        scheme: CredentialScheme::ClaudeSubscription,
        headers: &[],
        models: CLAUDE_MODELS,
    },
    Preset {
        id: "openai",
        label: "OpenAI",
        kind: ProviderKind::Generic,
        apis: &[
            (WireApi::OpenAiChat, "https://api.openai.com"),
            (WireApi::OpenAiResponses, "https://api.openai.com"),
        ],
        scheme: CredentialScheme::Bearer,
        headers: &[],
        models: OPENAI_MODELS,
    },
    Preset {
        id: "opencode-go",
        label: "OpenCode Go",
        kind: ProviderKind::Generic,
        apis: &[
            (
                WireApi::OpenAiChat,
                "https://opencode.ai/inference/go/openai",
            ),
            (
                WireApi::OpenAiResponses,
                "https://opencode.ai/inference/go/openai",
            ),
            (
                WireApi::AnthropicMessages,
                "https://opencode.ai/inference/go/anthropic",
            ),
        ],
        scheme: CredentialScheme::Bearer,
        headers: &[("x-opencode-session", "{{ task_id | sha256 }}")],
        models: OPENCODE_GO_MODELS,
    },
    Preset {
        id: "mistral",
        label: "Mistral",
        kind: ProviderKind::Mistral,
        apis: &[(WireApi::OpenAiChat, "https://api.mistral.ai")],
        scheme: CredentialScheme::Bearer,
        headers: &[],
        models: MISTRAL_MODELS,
    },
];

// ---------------------------------------------------------------------------------------------
// Form
// ---------------------------------------------------------------------------------------------

/// The fields of a wire API in the form: its checkbox and its URL input.
fn api_fields(api: WireApi) -> (&'static str, &'static str) {
    match api {
        WireApi::AnthropicMessages => ("api_anthropic_messages", "url_anthropic_messages"),
        WireApi::OpenAiChat => ("api_openai_chat", "url_openai_chat"),
        WireApi::OpenAiResponses => ("api_openai_responses", "url_openai_responses"),
    }
}

impl ProviderForm {
    /// The checkbox and URL value of `api`.
    fn api_values(&self, api: WireApi) -> (bool, &str) {
        match api {
            WireApi::AnthropicMessages => (
                !self.api_anthropic_messages.is_empty(),
                &self.url_anthropic_messages,
            ),
            WireApi::OpenAiChat => (!self.api_openai_chat.is_empty(), &self.url_openai_chat),
            WireApi::OpenAiResponses => (
                !self.api_openai_responses.is_empty(),
                &self.url_openai_responses,
            ),
        }
    }

    fn set_api(&mut self, api: WireApi, url: &str) {
        let (checkbox, field) = match api {
            WireApi::AnthropicMessages => (
                &mut self.api_anthropic_messages,
                &mut self.url_anthropic_messages,
            ),
            WireApi::OpenAiChat => (&mut self.api_openai_chat, &mut self.url_openai_chat),
            WireApi::OpenAiResponses => (
                &mut self.api_openai_responses,
                &mut self.url_openai_responses,
            ),
        };
        "on".clone_into(checkbox);
        url.clone_into(field);
    }

    fn from_preset(preset: &Preset, name: &str) -> Self {
        let mut form = Self {
            name: name.to_string(),
            kind: preset.kind.as_str().to_string(),
            scheme: preset.scheme.as_str().to_string(),
            headers: preset
                .headers
                .iter()
                .map(|(name, template)| format!("{name}: {template}"))
                .collect::<Vec<_>>()
                .join("\n"),
            ..Self::default()
        };
        for (api, url) in preset.apis {
            form.set_api(*api, url);
        }
        form.models = preset.models.iter().map(ModelRow::from_preset).collect();
        form
    }

    fn from_record(record: &ModelProviderRecord) -> Self {
        let input = &record.input;
        let mut form = Self {
            name: input.name.clone(),
            kind: input.kind.as_str().to_string(),
            credential_ref_id: input.credential_ref_id.to_string(),
            scheme: input.scheme.as_str().to_string(),
            credential_header: input.credential_header.clone().unwrap_or_default(),
            credential_prefix: input.credential_prefix.clone().unwrap_or_default(),
            headers: input
                .headers
                .iter()
                .map(|header| format!("{}: {}", header.name, header.template))
                .collect::<Vec<_>>()
                .join("\n"),
            ..Self::default()
        };
        for api in &input.apis {
            form.set_api(api.wire_api, &api.upstream_url);
        }
        form.models = input.models.iter().map(ModelRow::from_model).collect();
        form
    }

    /// Reads the model rows among the submitted fields.
    fn with_models(mut self) -> Self {
        self.models = models::rows_from_fields(&self.fields);
        self
    }

    /// The wire API a new model row starts with: the first the form offers.
    fn first_api(&self) -> WireApi {
        WireApi::ALL
            .into_iter()
            .find(|api| self.api_values(*api).0)
            .unwrap_or(WireApi::ALL[0])
    }
}

/// Parses the headers textarea: one `Name: template` per line, blank lines skipped.
fn parse_headers(text: &str) -> Result<Vec<HeaderTemplate>, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (name, template) = line
                .split_once(':')
                .ok_or_else(|| format!("`{line}` must look like `Name: value`."))?;
            Ok(HeaderTemplate {
                name: name.trim().to_string(),
                template: template.trim().to_string(),
            })
        })
        .collect()
}

/// The form field a provider error belongs to.
fn error_field(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::NoApi
        | ProviderError::DuplicateApi(_)
        | ProviderError::MistralKindWithAnotherApi { .. } => "apis",
        ProviderError::InvalidUrl(api) => api_fields(*api).1,
        ProviderError::SubscriptionNeedsAnthropic => "scheme",
        ProviderError::CredentialHeaderMissing | ProviderError::CredentialHeader(_) => {
            "credential_header"
        }
        ProviderError::Header { .. }
        | ProviderError::DuplicateHeader(_)
        | ProviderError::SubscriptionNoHeaders => "headers",
        ProviderError::EmptyModelId
        | ProviderError::DuplicateModel(_)
        | ProviderError::ModelApiNotOffered { .. }
        | ProviderError::ModelLimitNotPositive(_) => "models",
    }
}

fn validate(
    form: &ProviderForm,
    credentials: &[CredentialRef],
) -> Result<ModelProviderInput, FormErrors> {
    let mut errors = FormErrors::default();
    let name = form.name.trim().to_string();
    if name.is_empty() {
        errors.add("name", "Name is required.");
    }
    let credential_ref_id =
        chosen_token(credentials, &form.credential_ref_id).unwrap_or_else(|message| {
            errors.add("credential_ref_id", message);
            Uuid::nil()
        });
    let scheme = form.scheme.parse::<CredentialScheme>().unwrap_or_else(|_| {
        errors.add("scheme", "Choose a credential scheme.");
        CredentialScheme::Bearer
    });
    // An unchosen kind (no select rendered, an old form) is `generic`, the column default.
    let kind = match form.kind.as_str() {
        "" => ProviderKind::Generic,
        value => value.parse::<ProviderKind>().unwrap_or_else(|_| {
            errors.add("kind", "Choose a kind.");
            ProviderKind::Generic
        }),
    };
    let apis: Vec<ProviderApi> = WireApi::ALL
        .into_iter()
        .filter_map(|api| {
            let (checked, url) = form.api_values(api);
            checked.then(|| ProviderApi {
                wire_api: api,
                upstream_url: url.trim().to_string(),
            })
        })
        .collect();
    let headers = parse_headers(&form.headers).unwrap_or_else(|message| {
        errors.add("headers", message);
        Vec::new()
    });
    let uses_header = scheme == CredentialScheme::Header;
    let optional = |value: &str, keep: bool| {
        Some(value.trim().to_string()).filter(|value| keep && !value.is_empty())
    };
    let model_list = models::parse(&form.models, &mut errors);
    let config = ProviderConfig {
        kind,
        apis,
        scheme,
        credential_header: optional(&form.credential_header, uses_header),
        headers,
        models: model_list,
    };
    if errors.is_empty()
        && let Err(error) = config.validate()
    {
        let (field, message) = models::core_error(&error, &form.models)
            .unwrap_or_else(|| (error_field(&error).to_string(), error.to_string()));
        errors.add(field, message);
    }
    errors.into_result(ModelProviderInput {
        name,
        kind,
        credential_ref_id,
        scheme,
        credential_header: config.credential_header,
        // Spaces count: `Token ` before the value.
        credential_prefix: Some(form.credential_prefix.clone())
            .filter(|prefix| uses_header && !prefix.is_empty()),
        headers: config.headers,
        apis: config.apis,
        models: config.models,
    })
}

fn credential_options(credentials: &[CredentialRef]) -> Vec<(String, String)> {
    credentials
        .iter()
        .filter(|c| c.kind.is_token())
        .map(|c| (c.id.to_string(), super::credential_label(c)))
        .collect()
}

fn api_row(api: WireApi, values: &ProviderForm, errors: &FormErrors) -> Markup {
    let (checkbox, url) = api_fields(api);
    let (checked, value) = values.api_values(api);
    html! {
        div class="space-y-1" {
            div class="flex flex-wrap items-center gap-3" {
                label class="inline-flex min-h-11 w-56 shrink-0 cursor-pointer items-center gap-2 text-sm" for=(checkbox) {
                    input id=(checkbox) name=(checkbox) type="checkbox" value="on" checked[checked] class="size-4 accent-accent-strong";
                    (api.label())
                }
                input id=(url) name=(url) type="text" value=(value) placeholder="https://api.example.org"
                    aria-label={(api.label()) " upstream URL"} aria-invalid=[errors.get(url).map(|_| "true")]
                    class={(INPUT_CLASS) " min-w-0 flex-1 font-mono"};
            }
            @if let Some(error) = errors.get(url) { p class="text-sm text-failed" role="alert" { (error) } }
        }
    }
}

fn provider_form(
    target: FormTarget,
    values: &ProviderForm,
    errors: &FormErrors,
    credentials: &[CredentialRef],
    requested_tab: &str,
) -> Markup {
    let create = target.is_create();
    let submit = if create {
        "Create model provider"
    } else {
        "Save model provider"
    };
    let general = html! {
        div class="space-y-4" x-data=(scheme_state(values)) {
            (target.id_field())
            (form_grid(html! {
                @if create {
                    // The modal: Name full width, then Preset (left) and Kind (right)
                    // (design-boards.md, "Config - Model provider kind").
                    (full_row(text_field("Name", "name", &values.name, errors, None)))
                    (preset_select())
                    (kind_select(values, errors))
                } @else {
                    // The settings page: Name (left) and Kind (right).
                    (text_field("Name", "name", &values.name, errors, None))
                    (kind_select(values, errors))
                }
                (full_row(html! {
                    fieldset class="space-y-1" {
                        (legend_label("Wire APIs and upstream URLs"))
                        @for api in WireApi::ALL { (api_row(api, values, errors)) }
                        @if let Some(error) = errors.get("apis") { p class="text-sm text-failed" role="alert" { (error) } }
                        p class="text-xs text-faint" { "Dark Factory passes each API through unchanged. Upstream URLs use HTTPS." }
                    }
                }))
                (select_field("Credential reference", "credential_ref_id", &credential_options(credentials),
                    &values.credential_ref_id, Some("Choose…"), errors))
                (scheme_select(values, errors))
                (scheme_fields(values, errors))
            }))
        }
    };
    let tabs = [
        Tab {
            id: "general",
            label: "General",
            saves: true,
            panel: general,
        },
        Tab {
            id: MODELS_TAB,
            label: "Models",
            saves: true,
            panel: models::panel(&values.models, errors, !create),
        },
    ];
    // A re-rendered form with errors opens the tab of its first error.
    let open = if models_only(errors) || (errors.is_empty() && requested_tab == MODELS_TAB) {
        MODELS_TAB
    } else {
        "general"
    };
    // Creating happens in a modal, editing on the settings page.
    let style = if create {
        TabsStyle::Side
    } else {
        TabsStyle::Underline
    };
    tabbed_form(&target.action(), errors, &tabs, open, submit, style)
}

/// Whether the form has errors and all of them are in the model list.
fn models_only(errors: &FormErrors) -> bool {
    !errors.is_empty()
        && errors
            .fields()
            .all(|field| field == "models" || field.starts_with("model_"))
}

/// The scheme select. A change is handled in the browser, see [`scheme_state`].
fn scheme_select(values: &ProviderForm, errors: &FormErrors) -> Markup {
    let selected = effective_scheme(values);
    field(
        "Credential scheme",
        "scheme",
        errors,
        None,
        html! {
            div class="relative" {
                select id="scheme" name="scheme" class={(INPUT_CLASS) " " (SELECT_CLASS)} x-model="scheme"
                    aria-invalid=[invalid_attr("scheme", errors)] aria-describedby=[described_by("scheme", false, errors)] {
                    @for scheme in CredentialScheme::ALL {
                        option value=(scheme.as_str()) selected[scheme == selected] { (scheme.label()) }
                    }
                }
                (select_chevron())
            }
        },
    )
}

/// The scheme of the form; the first choice while none is chosen yet (what a browser selects).
fn effective_scheme(values: &ProviderForm) -> CredentialScheme {
    values.scheme.parse().unwrap_or(CredentialScheme::ALL[0])
}

/// The kind of the form; `generic` while none is chosen yet (what a browser selects).
fn effective_kind(values: &ProviderForm) -> ProviderKind {
    values.kind.parse().unwrap_or(ProviderKind::Generic)
}

/// The kind select. Picking a preset sets it; changing it by hand changes nothing else.
fn kind_select(values: &ProviderForm, errors: &FormErrors) -> Markup {
    let options: Vec<(String, String)> = ProviderKind::ALL
        .iter()
        .map(|kind| (kind.as_str().to_string(), kind.label().to_string()))
        .collect();
    select_field_with_hint(
        "Kind",
        "kind",
        &options,
        effective_kind(values).as_str(),
        None,
        Some(
            "The API dialect clients speak to this provider. Mistral offers only OpenAI Chat \
             Completions.",
        ),
        errors,
    )
}

/// The Alpine state of the form (`x-data`, plain data): the chosen scheme, what was typed in
/// Header, Value and Extra headers, and the header and prefix the schemes that fix them send.
/// Changing the scheme only enables, disables and previews, so typed values survive any sequence
/// of changes. Disabled controls are not submitted; the server stores what the scheme uses.
fn scheme_state(values: &ProviderForm) -> String {
    let fixed: serde_json::Map<String, serde_json::Value> = CredentialScheme::ALL
        .into_iter()
        .filter_map(|scheme| {
            let prefix = scheme.fixed_prefix()?;
            let header = scheme.header_name(None)?;
            Some((
                scheme.as_str().to_string(),
                serde_json::json!({ "header": header, "prefix": prefix }),
            ))
        })
        .collect();
    serde_json::json!({
        "scheme": effective_scheme(values).as_str(),
        "header": values.credential_header,
        "prefix": values.credential_prefix,
        "headers": values.headers,
        "fixed": fixed,
    })
    .to_string()
}

/// A hint with two texts; the Alpine condition `when` picks the first, `shown_first` is what the
/// server renders before Alpine runs.
fn switched_hint(when: &str, first: &str, second: &str, shown_first: bool) -> Markup {
    let hidden = "display: none";
    html! {
        span x-show=(when) style=[(!shown_first).then_some(hidden)] { (first) }
        span x-show={"!(" (when) ")"} style=[shown_first.then_some(hidden)] { (second) }
    }
}

/// Header, Value (prefix and an example token) and Extra headers, which depend on the scheme.
/// The same controls render for every scheme, disabled where the scheme fixes or forbids them,
/// so the dialog keeps its size when the scheme changes.
fn scheme_fields(values: &ProviderForm, errors: &FormErrors) -> Markup {
    let scheme = effective_scheme(values);
    let custom = scheme == CredentialScheme::Header;
    let subscription = scheme == CredentialScheme::ClaudeSubscription;
    let header = scheme
        .header_name(None)
        .unwrap_or(&values.credential_header);
    let prefix = scheme.fixed_prefix().unwrap_or(&values.credential_prefix);
    // Alpine conditions on the scheme selected in the form.
    let is_custom = format!("scheme === '{}'", CredentialScheme::Header.as_str());
    let not_custom = format!("scheme !== '{}'", CredentialScheme::Header.as_str());
    let is_subscription = format!(
        "scheme === '{}'",
        CredentialScheme::ClaudeSubscription.as_str()
    );
    let value_box = "flex min-h-11 items-stretch overflow-hidden rounded-lg border lg:min-h-10";
    html! {
        div class="contents" {
            (field_with_markup_hint("Header", "credential_header", errors,
                Some(switched_hint(&is_custom,
                    "Any header except hop-by-hop headers, Host and Content-Length.", "Set by the scheme.", custom)),
                html! {
                    input id="credential_header" name="credential_header" type="text" value=(header) disabled[!custom]
                        x-bind:value={(is_custom) " ? header : fixed[scheme].header"}
                        "x-on:input"="header = $event.target.value" "x-bind:disabled"=(not_custom)
                        aria-invalid=[invalid_attr("credential_header", errors)]
                        aria-describedby=[described_by("credential_header", true, errors)]
                        class={(INPUT_CLASS) " font-mono"};
                }))
            (field("Value", "credential_prefix", errors,
                Some("Prefix, then the secret. The token is an example."),
                html! {
                    div class=(value_box)
                        "x-bind:class"={"{ 'border-border-strong bg-panel': " (is_custom) ", 'border-border bg-sunk': " (not_custom) " }"} {
                        input id="credential_prefix" name="credential_prefix" type="text" value=(prefix) disabled[!custom]
                            x-bind:value={(is_custom) " ? prefix : fixed[scheme].prefix"}
                            "x-on:input"="prefix = $event.target.value" "x-bind:disabled"=(not_custom)
                            aria-invalid=[invalid_attr("credential_prefix", errors)]
                            aria-describedby=[described_by("credential_prefix", true, errors)]
                            class="w-24 shrink-0 border-0 border-r border-border bg-transparent px-3 font-mono text-base text-text disabled:text-faint";
                        span id="credential_example" class="min-w-0 flex-1 self-center truncate px-3 font-mono text-base text-faint" { (EXAMPLE_TOKEN) }
                    }
                }))
            (full_row(field_with_markup_hint("Extra headers", "headers", errors,
                Some(switched_hint(&is_subscription,
                    "Not available with the Claude subscription scheme.", HEADERS_HINT, subscription)),
                html! {
                    textarea id="headers" name="headers" rows="3" disabled[subscription] x-model="headers"
                        "x-bind:disabled"=(is_subscription)
                        aria-invalid=[invalid_attr("headers", errors)] aria-describedby=[described_by("headers", true, errors)]
                        class={(INPUT_CLASS) " font-mono"} { (values.headers) }
                })))
        }
    }
}

/// Picking a preset reloads the form with its values; the name typed so far stays.
fn preset_select() -> Markup {
    let options: Vec<(String, String)> = PRESETS
        .iter()
        .map(|preset| (preset.id.to_string(), preset.label.to_string()))
        .collect();
    html! {
        div class="space-y-1" {
            (field_label("preset", "Preset"))
            div class="relative" {
                select id="preset" name="preset" class={(INPUT_CLASS) " " (SELECT_CLASS)}
                    hx-get="/model-providers/preset" hx-trigger="change" hx-target=(Region::Form.selector()) hx-swap="outerHTML" hx-include="#name" {
                    option value="" { "Start from a preset…" }
                    @for (id, label) in &options { option value=(id) { (label) } }
                }
                (select_chevron())
            }
            p class="text-xs text-faint" { "Presets only prefill the form; the provider stores the values you save." }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// List
// ---------------------------------------------------------------------------------------------

struct ListEntry {
    record: ModelProviderRecord,
    personas: Vec<String>,
    /// The factory minion uses a model of this provider.
    minion: bool,
}

/// What the list page shows: the providers, their credentials and the minion setting.
struct ListData {
    entries: Vec<ListEntry>,
    credentials: Vec<CredentialRef>,
    minion: Option<df_db::minion::MinionSetting>,
}

fn region(data: &ListData, notice: Option<&str>) -> Markup {
    let ListData {
        entries,
        credentials,
        minion,
    } = data;
    let providers: Vec<ModelProviderRecord> =
        entries.iter().map(|entry| entry.record.clone()).collect();
    html! {
        div id=(Region::ConfigList.id()) {
            (list_header("Model providers", entries.len(), create_button("/model-providers/new", "New model provider"), None))
            @if let Some(notice) = notice {
                p class="mb-4 rounded-lg bg-danger-soft px-3 py-2 text-sm text-failed" role="alert" { (notice) }
            }
            @if entries.is_empty() {
                (empty_panel(
                    "No model providers yet",
                    "A model provider is an upstream model service with the credential Dark Factory uses for it. Personas use one; the gateway adds the credential, so no sandbox ever holds it.",
                    create_button("/model-providers/new", "New model provider"),
                ))
            } @else {
                (data_table(
                    html! {
                        (th(Cell::First, html! { "Name" }))
                        (th(Cell::NoWrap, html! { "Used by" }))
                        (th(Cell::Actions, html! { span class="sr-only" { "Actions" } }))
                    },
                    html! {
                        @for entry in entries { (row(entry, credentials)) }
                    },
                ))
            }
            (minion::panel(
                &minion::choices(&providers),
                &minion::Values::of(minion.as_ref()),
                &FormErrors::default(),
                false,
            ))
        }
    }
}

fn row(entry: &ListEntry, credentials: &[CredentialRef]) -> Markup {
    let input = &entry.record.input;
    let id = entry.record.id;
    let credential = credentials
        .iter()
        .find(|c| c.id.as_uuid() == input.credential_ref_id);
    html! {
        (entry_tr(html! {
            (name_cell(entry_link(&format!("/model-providers/{id}"), &input.name), html! {
                (input.apis.iter().map(|api| api.wire_api.label()).collect::<Vec<_>>().join(", "))
                (separator("·"))
                (input.scheme.label())
                (separator("·"))
                span class="font-mono" {
                    @if let Some(c) = credential { (super::credential_label(c)) } @else { "missing" }
                }
            }))
            // Natural width keeps a short list on one line; the cap wraps a long one (inside a
            // name without spaces, too) instead of widening the table.
            (td(Cell::Text, html! {
                span class="block w-max max-w-60 wrap-anywhere" {
                    @if entry.personas.is_empty() && !entry.minion { span class="text-faint" { "no persona" } }
                    @else { (used_by(entry)) }
                }
            }))
            (actions_cell(html! {
                button type="button" hx-delete={"/model-providers/" (id)} hx-target=(Region::ConfigList.selector()) hx-swap="outerHTML"
                    hx-confirm={"Delete model provider " (input.name) "?"}
                    aria-label={"Delete model provider " (input.name)} title="Delete" class=(ICON_BUTTON_CLASS) {
                    (icon(Icon::Trash))
                }
            }))
        }))
    }
}

/// The personas that use the provider, then "Factory minion" if the minion does.
fn used_by(entry: &ListEntry) -> String {
    let mut users = entry.personas.clone();
    if entry.minion {
        users.push("Factory minion".to_owned());
    }
    users.join(", ")
}

async fn entries(state: &WebState) -> Result<ListData, DbError> {
    let (records, credentials, minion) = tokio::try_join!(
        df_db::model_providers::list_model_providers(&state.pool),
        df_db::catalog::list_credential_refs(&state.pool),
        df_db::minion::get_minion(&state.pool),
    )?;
    let mut entries = Vec::with_capacity(records.len());
    for record in records {
        let personas = df_db::model_providers::personas_using(&state.pool, record.id).await?;
        let uses = minion
            .as_ref()
            .is_some_and(|setting| setting.provider_id == record.id);
        entries.push(ListEntry {
            record,
            personas,
            minion: uses,
        });
    }
    Ok(ListData {
        entries,
        credentials,
        minion,
    })
}

async fn list_markup(state: &WebState, notice: Option<&str>) -> Result<Markup, Box<Response>> {
    let data = entries(state)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(region(&data, notice))
}

async fn list(State(state): State<WebState>, shell: Shell) -> Response {
    match list_markup(&state, None).await {
        Ok(markup) => list_page("Model providers", Nav::ModelProviders, &shell, markup),
        Err(response) => *response,
    }
}

// ---------------------------------------------------------------------------------------------
// Create, edit, delete
// ---------------------------------------------------------------------------------------------

async fn new(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if !crate::htmx::is_htmx(&headers) {
        return Redirect::to("/model-providers").into_response();
    }
    match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(credentials) => wider_modal(
            "New model provider",
            provider_form(
                FormTarget::new("/model-providers", None),
                &ProviderForm::default(),
                &FormErrors::default(),
                &credentials,
                "",
            ),
        ),
        Err(e) => internal_error(&e),
    }
}

#[derive(Deserialize)]
struct PresetQuery {
    preset: String,
    #[serde(default)]
    name: String,
}

/// The create form prefilled with a preset (the fragment that replaces `#form`).
async fn preset_form(State(state): State<WebState>, Query(query): Query<PresetQuery>) -> Response {
    let credentials = match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(credentials) => credentials,
        Err(e) => return internal_error(&e),
    };
    let values = PRESETS
        .iter()
        .find(|preset| preset.id == query.preset)
        .map_or_else(
            || ProviderForm {
                name: query.name.clone(),
                ..ProviderForm::default()
            },
            |preset| ProviderForm::from_preset(preset, &query.name),
        );
    provider_form(
        FormTarget::new("/model-providers", None),
        &values,
        &FormErrors::default(),
        &credentials,
        "",
    )
    .into_response()
}

async fn create(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    form: Form<ProviderForm>,
) -> Response {
    save(state, user, None, form.0.with_models()).await
}

async fn update(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(id): Path<Uuid>,
    form: Form<ProviderForm>,
) -> Response {
    save(state, user, Some(id), form.0.with_models()).await
}

/// "+ Add model" and the trash buttons: the form as typed, rendered again with the row added or
/// removed, on the tab "Models" (the only tab that has them).
async fn refresh(State(state): State<WebState>, Form(form): Form<RefreshForm>) -> Response {
    let credentials = match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(credentials) => credentials,
        Err(e) => return internal_error(&e),
    };
    let mut values = form.provider.with_models();
    match form.op.strip_prefix("remove:").map(str::parse::<usize>) {
        Some(Ok(index)) if index < values.models.len() => {
            values.models.remove(index);
        }
        Some(_) => {}
        None => {
            let api = values.first_api();
            values.models.push(ModelRow::blank(api));
        }
    }
    provider_form(
        FormTarget::posted("/model-providers", &values.entity_id),
        &values,
        &FormErrors::default(),
        &credentials,
        MODELS_TAB,
    )
    .into_response()
}

/// The form of [`refresh`]: the provider form and the operation.
#[derive(Deserialize)]
struct RefreshForm {
    #[serde(default)]
    op: String,
    #[serde(flatten)]
    provider: ProviderForm,
}

/// Errors for personas that could no longer use the provider with `input`.
async fn persona_conflicts(
    state: &WebState,
    id: Uuid,
    input: &ModelProviderInput,
) -> Result<Vec<String>, DbError> {
    let mut problems = Vec::new();
    for persona in df_db::catalog::list_personas(&state.pool)
        .await?
        .into_iter()
        .filter(|persona| persona.model_provider_id == id)
    {
        let Some(model) = input.models.iter().find(|m| m.model_id == persona.model) else {
            // Removing it is refused by the database, naming the persona.
            continue;
        };
        if let Err(error) =
            harness::check_compatible(&persona.harness, model.wire_api, input.scheme)
        {
            problems.push(format!("Persona {}: {error}", persona.display_name));
        }
    }
    Ok(problems)
}

async fn save(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    id: Option<Uuid>,
    form: ProviderForm,
) -> Response {
    let credentials = match df_db::catalog::list_credential_refs(&state.pool).await {
        Ok(credentials) => credentials,
        Err(e) => return internal_error(&e),
    };
    let errors = match validate(&form, &credentials) {
        Ok(input) => match store(&state, &user, id, &input).await {
            Ok(Stored::Refused(errors)) => errors,
            Ok(Stored::Saved(record)) => {
                return if id.is_some() {
                    page::saved(&record, &credentials, &form.tab)
                } else {
                    htmx_location(&format!("/model-providers/{}", record.id))
                };
            }
            Err(response) => return *response,
        },
        Err(errors) => errors,
    };
    invalid(provider_form(
        FormTarget::new("/model-providers", id),
        &form,
        &errors,
        &credentials,
        &form.tab,
    ))
}

/// The outcome of [`store`].
enum Stored {
    Saved(ModelProviderRecord),
    /// A rule of the database or of the personas that use the provider refuses it.
    Refused(FormErrors),
}

/// Stores a valid provider.
async fn store(
    state: &WebState,
    user: &CurrentUser,
    id: Option<Uuid>,
    input: &ModelProviderInput,
) -> Result<Stored, Box<Response>> {
    let mut errors = FormErrors::default();
    if let Some(id) = id {
        let problems = persona_conflicts(state, id, input)
            .await
            .map_err(|e| Box::new(internal_error(&e)))?;
        if !problems.is_empty() {
            errors.add("", problems.join(" "));
            return Ok(Stored::Refused(errors));
        }
    }
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match df_db::model_providers::save_model_provider(&state.pool, actor, id, input).await {
        Ok(record) => Ok(Stored::Saved(record)),
        Err(DbError::NotFound(_)) => Err(Box::new(not_found("The model provider"))),
        Err(DbError::ModelConflict(message)) => {
            errors.add("models", message);
            Ok(Stored::Refused(errors))
        }
        Err(DbError::CredentialKind(message)) => {
            errors.add("credential_ref_id", message);
            Ok(Stored::Refused(errors))
        }
        Err(e) => match conflict(&mut errors, "name", e) {
            Some(response) => Err(Box::new(response)),
            None => Ok(Stored::Refused(errors)),
        },
    }
}

async fn remove(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<Uuid>,
) -> Response {
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    let notice = match df_db::model_providers::delete_model_provider(&state.pool, actor, id).await {
        Ok(()) => None,
        Err(DbError::Conflict(message)) => Some(message),
        Err(DbError::NotFound(_)) => return not_found("The model provider"),
        Err(e) => return internal_error(&e),
    };
    match list_markup(&state, notice.as_deref()).await {
        Ok(markup) => markup.into_response(),
        Err(response) => *response,
    }
}

#[cfg(test)]
mod tests;
