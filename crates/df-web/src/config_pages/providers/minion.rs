//! The "Factory minion" section of the model providers list (`specs/configuration-management`,
//! "Factory minion setting"): which model the minion calls, and its reasoning effort.

use axum::Extension;
use axum::extract::{Form, State};
use axum::response::{IntoResponse, Response};
use df_core::model_provider::WireApi;
use df_db::DbError;
use df_db::catalog::Actor;
use df_db::minion::{MinionSetting, is_valid_reasoning_effort};
use df_db::model_providers::ModelProviderRecord;
use maud::{Markup, html};
use serde::Deserialize;
use uuid::Uuid;

use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::forms::{INPUT_CLASS, SELECT_CLASS, field_error, select_chevron};
use crate::components::{ButtonKind, FormErrors, Icon, field_label, icon, submit_button};
use crate::responses::{internal_error, invalid};

const EXPLANATION: &str = "Writes task titles and fills empty persona descriptions with one short model call. Calls go through the gateway and count as usage. A small, fast model is enough.";
const EFFORT_HINT: &str = "Reasoning effort is optional. Accepted values depend on the model.";
const EFFORT_ERROR: &str =
    "Reasoning effort: use one lowercase word (a–z, 0–9, - or _) of at most 32 characters.";
const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const OPENAI_EFFORTS: [&str; 5] = ["none", "minimal", "low", "medium", "high"];

/// A model the minion can use: the value of the select, its label and its wire API.
pub(super) struct Choice {
    value: String,
    label: String,
    wire_api: WireApi,
}

/// Every model of every provider, as "Provider · model".
pub(super) fn choices(providers: &[ModelProviderRecord]) -> Vec<Choice> {
    providers
        .iter()
        .flat_map(|provider| {
            provider.input.models.iter().map(|model| Choice {
                value: format!("{}/{}", provider.id, model.model_id),
                label: format!("{} · {}", provider.input.name, model.model_id),
                wire_api: model.wire_api,
            })
        })
        .collect()
}

/// What the panel shows: the stored setting, or the form as it was posted.
#[derive(Default)]
pub(super) struct Values {
    model: String,
    effort: String,
}

impl Values {
    pub(super) fn of(setting: Option<&MinionSetting>) -> Self {
        setting.map_or_else(Self::default, |setting| Self {
            model: format!("{}/{}", setting.provider_id, setting.model_id),
            effort: setting.reasoning_effort.clone().unwrap_or_default(),
        })
    }
}

/// The panel below the providers table. `saved` shows "Factory minion saved".
pub(super) fn panel(
    choices: &[Choice],
    values: &Values,
    errors: &FormErrors,
    saved: bool,
) -> Markup {
    let options: Vec<(String, String)> = choices
        .iter()
        .map(|choice| (choice.value.clone(), choice.label.clone()))
        .collect();
    let apis: serde_json::Map<String, serde_json::Value> = choices
        .iter()
        .map(|choice| {
            (
                choice.value.clone(),
                serde_json::Value::from(choice.wire_api.as_str()),
            )
        })
        .collect();
    let state = serde_json::json!({ "model": values.model, "apis": apis }).to_string();
    let off = values.model.is_empty();
    html! {
        section id="minion-panel" class="mt-3 rounded-xl border border-border bg-panel p-4 md:px-6 md:py-5" {
            h2 class="text-base font-semibold" { "Factory minion" }
            p class="mt-1 max-w-3xl text-sm text-muted" { (EXPLANATION) }
            form hx-post="/model-providers/minion" hx-target="#minion-panel" hx-swap="outerHTML"
                x-data=(state) class="mt-4 space-y-2" {
                // Phone: the hint follows its input and Save has its row; desktop: the error and the
                // hint go under the row (`md:order-last`).
                div class="flex flex-col items-end gap-3 md:flex-row md:flex-wrap" {
                    div class="w-full space-y-1 md:w-83" {
                        (field_label("minion-model", "Model"))
                        div class="relative" {
                            select id="minion-model" name="model" x-model="model" class={(INPUT_CLASS) " " (SELECT_CLASS)} {
                                option value="" selected[values.model.is_empty()] { "Off" }
                                @for (value, label) in &options {
                                    option value=(value) selected[*value == values.model] { (label) }
                                }
                            }
                            (select_chevron())
                        }
                        (field_error(errors.get("model")))
                    }
                    div id="minion-effort" hidden[off] ":hidden"="model === ''" class="w-full space-y-1 md:w-50" {
                        (field_label("reasoning_effort", "Reasoning effort"))
                        input id="reasoning_effort" name="reasoning_effort" type="text" value=(values.effort)
                            list="minion-efforts-openai"
                            ":list"="apis[model] === 'anthropic-messages' ? 'minion-efforts-anthropic-messages' : 'minion-efforts-openai'"
                            autocomplete="off" aria-describedby="minion-effort-hint"
                            aria-invalid=[errors.get("reasoning_effort").map(|_| "true")]
                            class={(INPUT_CLASS) " font-mono"};
                    }
                    div class="w-full md:order-last" { (field_error(errors.get("reasoning_effort"))) }
                    p id="minion-effort-hint" hidden[off] ":hidden"="model === ''" class="w-full text-xs text-faint md:order-last" { (EFFORT_HINT) }
                    (submit_button(ButtonKind::Secondary, "Save"))
                    span id="minion-saved" role="status" class="text-sm" {
                        @if saved {
                            span class="inline-flex items-center gap-1.5 text-accent-strong" {
                                (icon(Icon::Check)) "Factory minion saved"
                            }
                        }
                    }
                }
                datalist id="minion-efforts-anthropic-messages" {
                    @for effort in CLAUDE_EFFORTS { option value=(effort) {} }
                }
                datalist id="minion-efforts-openai" {
                    @for effort in OPENAI_EFFORTS { option value=(effort) {} }
                }
            }
        }
    }
}

#[derive(Deserialize)]
pub(super) struct MinionForm {
    #[serde(default)]
    model: String,
    #[serde(default)]
    reasoning_effort: String,
}

/// Saves the setting and answers with the panel again.
pub(super) async fn save(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Form(form): Form<MinionForm>,
) -> Response {
    let providers = match df_db::model_providers::list_model_providers(&state.pool).await {
        Ok(providers) => providers,
        Err(e) => return internal_error(&e),
    };
    let choices = choices(&providers);
    let posted = Values {
        model: form.model.trim().to_owned(),
        effort: form.reasoning_effort.trim().to_owned(),
    };
    let mut errors = FormErrors::default();
    let setting = match selected(&posted, &mut errors) {
        Selection::Off => None,
        Selection::On(setting) => Some(setting),
        Selection::Invalid => return invalid(panel(&choices, &posted, &errors, false)),
    };
    let principal = user.principal();
    let actor = Actor {
        principal: &principal,
        roles: &user.roles,
    };
    match df_db::minion::set_minion(&state.pool, actor, setting.as_ref()).await {
        Ok(()) => {}
        Err(DbError::NotFound(_)) => {
            errors.add("model", "Choose a model of a model provider.");
            return invalid(panel(&choices, &posted, &errors, false));
        }
        Err(DbError::Conflict(_)) => {
            errors.add("reasoning_effort", EFFORT_ERROR);
            return invalid(panel(&choices, &posted, &errors, false));
        }
        Err(e) => return internal_error(&e),
    }
    let stored = Values::of(setting.as_ref());
    panel(&choices, &stored, &FormErrors::default(), true).into_response()
}

/// What the posted form asks for.
enum Selection {
    Off,
    On(MinionSetting),
    /// The form is invalid; the errors say why.
    Invalid,
}

fn selected(values: &Values, errors: &mut FormErrors) -> Selection {
    if values.model.is_empty() {
        return Selection::Off;
    }
    let parsed = values
        .model
        .split_once('/')
        .and_then(|(provider, model)| Some((Uuid::parse_str(provider).ok()?, model)));
    let Some((provider_id, model_id)) = parsed else {
        errors.add("model", "Choose a model of a model provider.");
        return Selection::Invalid;
    };
    if !values.effort.is_empty() && !is_valid_reasoning_effort(&values.effort) {
        errors.add("reasoning_effort", EFFORT_ERROR);
        return Selection::Invalid;
    }
    Selection::On(MinionSetting {
        provider_id,
        model_id: model_id.to_owned(),
        reasoning_effort: Some(values.effort.clone()).filter(|effort| !effort.is_empty()),
    })
}
