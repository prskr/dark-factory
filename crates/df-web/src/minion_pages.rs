//! The 🪄 calls of the factory minion (`specs/task-ui` "Generate a task title",
//! `specs/configuration-management` "Generate a persona description"): the handlers run one
//! minion call and answer with its sanitized text as plain text, or with the error text. Nothing is
//! stored; the board member saves the suggestion with the form it landed in.

use axum::Router;
use axum::extract::{Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use df_core::TaskId;
use df_minion::{About, MinionError, ModelCallError};
use maud::{Markup, html};
use serde::Deserialize;
use uuid::Uuid;

use crate::WebState;
use crate::components::forms::INPUT_CLASS;
use crate::components::{Icon, icon};
use crate::responses::{internal_error, not_found};

/// Tooltip of a 🪄 button while the minion is off.
pub(crate) const OFF_TOOLTIP: &str =
    "The factory minion is off. Turn it on in Settings → Model providers.";
/// Tooltip of the title button of a task without description.
pub(crate) const NO_DESCRIPTION_TOOLTIP: &str = "The task has no description to make a title from.";
/// Tooltip of the description button without a system prompt.
pub(crate) const NO_PROMPT_TOOLTIP: &str =
    "Write a system prompt first: the description is made from it.";
/// Tooltip of the description button of a skill without content.
pub(crate) const NO_SKILL_CONTENT_TOOLTIP: &str =
    "Write the skill content first: the description is made from it.";
pub(crate) const TITLE_ERROR: &str = "The factory minion could not write a title. Try again.";
pub(crate) const TOPIC_ERROR: &str = "The factory minion could not write a topic. Try again.";
pub(crate) const DESCRIPTION_ERROR: &str =
    "The factory minion could not write a description. Try again.";

/// What a 🪄 button does, for the Alpine component `minionSuggest` (`scripts/minionSuggest.ts`).
pub(crate) struct Suggest<'a> {
    /// The endpoint of the call.
    pub url: &'a str,
    /// The field that gets the answer.
    pub field: &'a str,
    /// The form fields posted with the call.
    pub send: &'a [&'a str],
    /// Shown when the call fails without an error text.
    pub error: &'a str,
    /// Why the button is disabled from the start; empty if it is not.
    pub reason: &'a str,
    /// The button is disabled while this field of the form is empty (empty: never) ...
    pub empty_field: &'a str,
    /// ... with this tooltip.
    pub empty_reason: &'a str,
    /// Values posted with the call that are not form fields.
    pub extra: &'a [(&'a str, &'a str)],
}

impl<'a> Suggest<'a> {
    /// The 🪄 button of a rename (task title, chat topic): fills the `title` field from the task
    /// at `url`; `reason` is why the button is disabled from the start (empty if it is not).
    pub(crate) fn title(url: &'a str, error: &'a str, reason: &'a str) -> Self {
        Self {
            url,
            field: "title",
            send: &[],
            error,
            reason,
            empty_field: "",
            empty_reason: "",
            extra: &[],
        }
    }

    /// The `x-data` of the element around the field, the button and its error.
    pub(crate) fn x_data(&self) -> String {
        let config = serde_json::json!({
            "url": self.url,
            "field": self.field,
            "send": self.send,
            "error": self.error,
            "reason": self.reason,
            "emptyField": self.empty_field,
            "emptyReason": self.empty_reason,
            "extra": self.extra.iter().copied().collect::<std::collections::BTreeMap<_, _>>(),
        });
        format!("minionSuggest({config})")
    }

    /// The icon button: the wand, a spinner while the call runs, disabled with its reason as
    /// tooltip (on the wrapper: a disabled button shows no tooltip in some browsers).
    pub(crate) fn button(&self, label: &str, extra_class: &str) -> Markup {
        html! {
            span ":title"="reason()" title=[(!self.reason.is_empty()).then_some(self.reason)]
                "x-on:pointerenter"="tick++" "x-on:focusin"="tick++" class={"shrink-0 " (extra_class)} {
                button type="button" aria-label=(label) "x-on:click"="generate()"
                    ":disabled"="running || reason() !== ''" disabled[!self.reason.is_empty()]
                    class="inline-flex size-10 items-center justify-center rounded-lg text-muted hover:bg-sunk hover:text-text md:size-7.5 disabled:text-faint disabled:opacity-50" {
                    span x-show="!running" { (icon(Icon::WandSparkles)) }
                    span x-show="running" x-cloak class="animate-spin [&>svg]:size-3.5" { (icon(Icon::Loader)) }
                }
            }
        }
    }

    /// The error under the field.
    pub(crate) fn error_text() -> Markup {
        html! { p x-show="error" x-cloak x-text="error" role="alert" class="text-sm text-failed" {} }
    }

    /// The title input with the button inside at its right end (30 px, 40 px on phones; the title
    /// truncates before it) and the error under it. The element around it has the `x-data` of
    /// [`Self::x_data`] and an `x-ref` named `title` on the input is the one of the rename.
    pub(crate) fn title_input(&self, value: &str, max_chars: usize, label: &str) -> Markup {
        html! {
            div class="relative" {
                input id="title" name="title" type="text" value=(value) maxlength=(max_chars) required x-ref="title"
                    class={(INPUT_CLASS) " min-w-0 pr-12 md:pr-9 read-only:border-strong read-only:bg-sunk"};
                (self.button(label, "absolute right-0.5 top-1/2 -translate-y-1/2"))
            }
            (Self::error_text())
        }
    }
}

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/minion/tasks/{key}/title-suggestion", post(title))
        .route("/minion/description-suggestion", post(description))
        .route(
            "/minion/skill-description-suggestion",
            post(skill_description),
        )
}

/// Marks the `502` of a failed call, so that the client appends only the hint of this handler to
/// its error and not the text of a proxy's `502` (`scripts/minionSuggest.ts`).
const CALL_FAILED_HEADER: &str = "x-factory-minion-call-failed";

/// The answer to a failed call. A failed call answers `502` with only the hint, which is empty
/// unless the gateway said the model rejected the reasoning effort: the field's own generic error
/// ("could not write a title/topic/description") is the caller's (`Suggest::error`), shown first.
fn failure(error: &MinionError) -> Response {
    match error {
        MinionError::Off => (StatusCode::CONFLICT, OFF_TOOLTIP.to_owned()).into_response(),
        MinionError::Db(e) => internal_error(e),
        MinionError::Call(_) | MinionError::Rejected(_) => {
            let hint = if matches!(error, MinionError::Call(ModelCallError::EffortRejected(_))) {
                " Check the minion's reasoning effort."
            } else {
                ""
            };
            (StatusCode::BAD_GATEWAY, [(CALL_FAILED_HEADER, "1")], hint).into_response()
        }
    }
}

/// `POST /minion/tasks/{key}/title-suggestion`: a title for the task from its description.
async fn title(State(state): State<WebState>, Path(key): Path<String>) -> Response {
    let task = match df_db::task_views::get_task_detail_by_key(&state.pool, &key).await {
        Ok(Some(task)) => task,
        Ok(None) => return not_found("The task"),
        Err(e) => return internal_error(&e),
    };
    if task.description.trim().is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            NO_DESCRIPTION_TOOLTIP.to_owned(),
        )
            .into_response();
    }
    // The usage record names the project of the task, like the background job's.
    let project_id = match df_db::get_task(&state.pool, TaskId::from_uuid(task.id)).await {
        Ok(row) => row.map(|row| row.project_id.as_uuid()),
        Err(e) => return internal_error(&e),
    };
    let about = About {
        project_id,
        task_id: Some(task.id),
        persona_id: None,
    };
    match state.minion.task_title(about, &task.description).await {
        Ok(title) => title.into_response(),
        Err(error) => failure(&error),
    }
}

#[derive(Deserialize)]
struct DescriptionForm {
    #[serde(default)]
    system_prompt: String,
    #[serde(default)]
    persona_id: String,
}

/// `POST /minion/description-suggestion`: a description for the system prompt of the form,
/// saved or not. The persona ID, if any, is only for the usage record.
async fn description(State(state): State<WebState>, Form(form): Form<DescriptionForm>) -> Response {
    if form.system_prompt.trim().is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            NO_PROMPT_TOOLTIP.to_owned(),
        )
            .into_response();
    }
    let about = About {
        persona_id: Uuid::parse_str(form.persona_id.trim()).ok(),
        ..About::default()
    };
    match state
        .minion
        .persona_description(about, &form.system_prompt)
        .await
    {
        Ok(text) => text.into_response(),
        Err(error) => failure(&error),
    }
}

#[derive(Deserialize)]
struct SkillDescriptionForm {
    #[serde(default)]
    body: String,
}

/// `POST /minion/skill-description-suggestion`: a description for the skill content of the form,
/// saved or not.
async fn skill_description(
    State(state): State<WebState>,
    Form(form): Form<SkillDescriptionForm>,
) -> Response {
    if form.body.trim().is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            NO_SKILL_CONTENT_TOOLTIP.to_owned(),
        )
            .into_response();
    }
    match state
        .minion
        .skill_description(About::default(), &form.body)
        .await
    {
        Ok(text) => text.into_response(),
        Err(error) => failure(&error),
    }
}

/// Whether the minion is on, for the state of the buttons. A failed read counts as off.
pub(crate) async fn is_on(state: &WebState) -> bool {
    match state.minion.is_on().await {
        Ok(on) => on,
        Err(e) => {
            tracing::warn!(error = %e, "could not read the factory minion setting");
            false
        }
    }
}

#[cfg(test)]
mod tests;
