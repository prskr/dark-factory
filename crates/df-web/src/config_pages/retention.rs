//! The "Task retention" group of the project settings (General tab) and its endpoint
//! (`task-retention` 7.4, spec `task-ui`, "Retention settings of a project"; design D8): the
//! select "Delete closed tasks after" (admin only, `403` for others), the trees due in the next
//! 7 days with their Keep action (every board member), and the save confirmation that names how
//! many tasks become due and when.
//!
//! The group sits inside the project form, so its controls belong to the empty anchor form
//! ([`form_anchor`]) next to it, like the subscription editor's.

use axum::Extension;
use axum::Router;
use axum::extract::{Form, Path, State};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use df_core::TaskId;
use df_db::task_retention::{DueSoonTree, ProjectRetention};
use jiff::Timestamp;
use maud::{Markup, html};
use serde::Deserialize;

use crate::WebState;
use crate::auth::{ADMIN_ROLE, CurrentUser};
use crate::components::forms::{INPUT_CLASS, SELECT_CLASS, field_error, select_chevron};
use crate::components::lists::SMALL_HEADING_CLASS;
use crate::components::{
    BUTTON_ROW_CLASS, ButtonKind, DIALOG_TEXT_CLASS, DialogStyle, FormErrors, action_class,
    dialog_with,
};
use crate::htmx::Region;
use crate::responses::{gone, internal_error, not_found};

/// The id of the group region the endpoint re-renders.
const GROUP_ID: &str = "project-retention";
/// The id of the empty form the group's controls are associated with.
const FORM_ID: &str = "retention-form";

/// The retention facts and the due list of a project, as the settings page shows them.
pub(super) struct View {
    pub facts: ProjectRetention,
    pub due: Vec<DueSoonTree>,
}

/// Loads the retention view of the project `key`.
pub(super) async fn load(state: &WebState, key: &str) -> Result<View, Response> {
    let now = Timestamp::now();
    match tokio::try_join!(
        df_db::task_retention::project_retention(&state.pool, key),
        df_db::task_retention::due_soon_trees(&state.pool, key, now)
    ) {
        Ok((facts, due)) => Ok(View { facts, due }),
        Err(df_db::DbError::NotFound(_)) => Err(not_found("The project")),
        Err(e) => Err(internal_error(&e)),
    }
}

/// The empty form the group's inputs and buttons are associated with. It sits next to the
/// project form, because forms cannot be nested.
pub(super) fn form_anchor() -> Markup {
    html! { form id=(FORM_ID) {} }
}

pub(super) fn routes() -> Router<WebState> {
    Router::new().route("/projects/{key}/retention", post(update))
}

/// The "Task retention" group below "Agent runs": the period select (an admin) or its read-only
/// state, the hint, and the trees due in the next 7 days with their Keep action.
pub(super) fn group(key: &str, view: &View, admin: bool, errors: &FormErrors) -> Markup {
    let instance_hint = instance_hint(view.facts.instance_days);
    html! {
        section id=(GROUP_ID) aria-labelledby="group-task-retention"
            class="space-y-4 border-t border-border pt-5" {
            h3 id="group-task-retention" class="text-lead font-semibold" { "Task retention" }
            @if admin {
                (period_form(key, &view.facts, errors, &instance_hint))
            } @else {
                (period_readonly(&view.facts, &instance_hint))
            }
            (due_list(key, &view.due))
        }
    }
}

/// The hint part that names the instance period.
fn instance_hint(instance_days: u32) -> String {
    if instance_days == 0 {
        "Instance default: off.".to_string()
    } else {
        format!("Instance default: {instance_days} days.")
    }
}

/// The period select of an admin: "Delete closed tasks after" with the days field of "Own
/// period" (shown while it is chosen) and the Save button. The controls belong to the anchor
/// form, so saving the project form leaves them out.
fn period_form(
    key: &str,
    facts: &ProjectRetention,
    errors: &FormErrors,
    instance_hint: &str,
) -> Markup {
    let mode = match facts.project_days {
        None => "instance",
        Some(0) => "never",
        Some(_) => "own",
    };
    let days = facts
        .project_days
        .filter(|days| *days > 0)
        .map_or_default(|days| days.to_string());
    let hint = format!(
        "Closed tasks and archived chats are deleted this many days after they were closed. {instance_hint} A shorter period never deletes earlier than 7 days after saving."
    );
    html! {
        div x-data={"{ own: " (mode == "own") " }"} class="space-y-3" {
            div class="flex flex-wrap items-end gap-3" {
                div {
                    label for="retention-mode" class="text-meta font-medium text-muted" { "Delete closed tasks after" }
                    div class="relative mt-1.5" {
                        select id="retention-mode" name="mode" form=(FORM_ID)
                            class={(INPUT_CLASS) " " (SELECT_CLASS)}
                            "x-on:change"="own = $el.value === 'own'" {
                            option value="instance" selected[mode == "instance"] { "Instance default" }
                            option value="own" selected[mode == "own"] { "Own period" }
                            option value="never" selected[mode == "never"] { "Never" }
                        }
                        (select_chevron())
                    }
                }
                div x-show="own" x-cloak {
                    label for="retention-days" class="text-meta font-medium text-muted" { "Days" }
                    input id="retention-days" name="days" type="number" min="1" step="1"
                        value=(days) form=(FORM_ID) class=(INPUT_CLASS) " mt-1.5";
                }
                button type="submit" form=(FORM_ID)
                    hx-post={"/projects/" (key) "/retention"}
                    hx-vals=(r#"{"action": "save"}"#)
                    hx-include={"#" (FORM_ID)}
                    hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML"
                    class=(action_class(ButtonKind::Secondary)) { "Save" }
            }
            (field_error(errors.get("days")))
            p class="text-xs text-muted" { (hint) }
        }
    }
}

/// The read-only state of a board member without the admin role: the current period dimmed, no
/// chevron, no days field, and the hint that only an admin can change it.
fn period_readonly(facts: &ProjectRetention, instance_hint: &str) -> Markup {
    let label = match facts.project_days {
        None => format!(
            "Instance default{}",
            if facts.instance_days == 0 {
                " · off".to_string()
            } else {
                format!(" · {} days", facts.instance_days)
            }
        ),
        Some(0) => "Never".to_string(),
        Some(days) => format!("Own period · {days} days"),
    };
    html! {
        div class="space-y-3" {
            div {
                label for="retention-mode" class="text-meta font-medium text-muted" { "Delete closed tasks after" }
                div class="relative mt-1.5 opacity-60" {
                    select id="retention-mode" name="mode" disabled
                        class={(INPUT_CLASS) " " (SELECT_CLASS) " cursor-default"} {
                        option selected { (label) }
                    }
                }
            }
            p class="text-xs text-muted" {
                "Only an admin can change the period. " (instance_hint)
            }
        }
    }
}

/// The trees due in the next 7 days: a bordered row per tree with its key, its title as a link,
/// the due date and the Keep action. Nothing when no tree is due soon.
fn due_list(key: &str, due: &[DueSoonTree]) -> Markup {
    html! {
        @if !due.is_empty() {
            div {
                h4 class=(SMALL_HEADING_CLASS) { "Due in the next 7 days" }
                ul class="mt-2 space-y-2" {
                    @for tree in due {
                        li class="flex flex-wrap items-center gap-3 rounded-lg border border-border px-3 py-2" {
                            span class="font-mono text-xs text-muted" { (tree.key) }
                            a href=(tree_path(tree)) class="min-w-0 flex-1 truncate text-sm text-accent-strong" { (tree.title) }
                            span class="text-xs text-status-limited-fg" {
                                (tree.due_at.strftime("%Y-%m-%d").to_string())
                            }
                            button type="button"
                                hx-post={"/projects/" (key) "/retention"}
                                hx-vals=(serde_json::json!({ "action": "keep", "task": tree.key }).to_string())
                                hx-target={"#" (GROUP_ID)} hx-swap="outerHTML"
                                class="inline-flex min-h-11 shrink-0 items-center rounded-control border border-border bg-panel px-3 text-sm font-medium text-text hover:bg-sunk lg:min-h-8" {
                                "Keep"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The page of a due tree: the chat page for a chat, the task page otherwise.
fn tree_path(tree: &DueSoonTree) -> String {
    if tree.is_chat {
        format!("/chats/{}", tree.key)
    } else {
        format!("/tasks/{}", tree.key)
    }
}

/// The action of the posted form: a period save or a Keep of a due tree.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum RetentionAction {
    Keep,
    Save,
}

/// The period chosen in the select.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum RetentionMode {
    Instance,
    Own,
    Never,
}

/// The posted form of the group: a period save (`action=save`) or a Keep (`action=keep`).
#[derive(Debug, Deserialize)]
pub(super) struct RetentionForm {
    action: RetentionAction,
    /// The chosen period (save).
    mode: Option<RetentionMode>,
    /// The days of "Own period" (save).
    days: Option<String>,
    /// Set when the save confirmation was accepted (save).
    confirm: Option<bool>,
    /// The key of the tree to keep (keep).
    task: Option<String>,
}

/// `POST /projects/{key}/retention`: a board member keeps a tree of the due list, an admin saves
/// the period (spec `task-ui`, "Retention settings of a project"; design D8, D9). The answer
/// re-renders the group; a save that makes tasks due answers with the confirmation first.
async fn update(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(key): Path<String>,
    Form(form): Form<RetentionForm>,
) -> Response {
    match form.action {
        RetentionAction::Keep => keep(&state, &user, &key, form.task.as_deref()).await,
        RetentionAction::Save => save(&state, &user, &key, &form).await,
    }
}

/// The Keep action of a due row: every board member may exempt a tree of the project.
async fn keep(state: &WebState, user: &CurrentUser, key: &str, task: Option<&str>) -> Response {
    let admin = user.has_role(ADMIN_ROLE);
    let Some(task_key) = task else {
        return not_found("The task");
    };
    let task = match df_db::task_views::get_task_detail_by_key(&state.pool, task_key).await {
        Ok(Some(task)) => task,
        Ok(None) => return not_found("The task"),
        Err(e) => return internal_error(&e),
    };
    if task.project_key != key {
        return not_found("The task");
    }
    match df_db::task_retention::set_retention_hold(
        &state.pool,
        TaskId::from_uuid(task.id),
        true,
        &user.principal(),
    )
    .await
    {
        Ok(()) => group_response(state, key, admin, &FormErrors::default(), StatusCode::OK).await,
        Err(df_db::DbError::TaskDeleted(_)) => gone("The task"),
        Err(df_db::DbError::NotFound(_)) => not_found("The task"),
        Err(e) => internal_error(&e),
    }
}

/// The period save: admins only. A change that turns retention on or shortens the effective
/// period and makes tasks due asks for confirmation first, naming how many tasks become due and
/// when (design D8).
async fn save(state: &WebState, user: &CurrentUser, key: &str, form: &RetentionForm) -> Response {
    if !user.has_role(ADMIN_ROLE) {
        return crate::auth::error_page(
            StatusCode::FORBIDDEN,
            "Forbidden",
            &format!("Your account lacks the role `{ADMIN_ROLE}`."),
        );
    }
    let days = match parse_period(form) {
        Ok(days) => days,
        Err(message) => {
            let mut errors = FormErrors::default();
            errors.add("days", message);
            return group_response(state, key, true, &errors, StatusCode::UNPROCESSABLE_ENTITY)
                .await;
        }
    };
    let facts = match df_db::task_retention::project_retention(&state.pool, key).await {
        Ok(facts) => facts,
        Err(df_db::DbError::NotFound(_)) => return not_found("The project"),
        Err(e) => return internal_error(&e),
    };
    let before = facts.effective.map(|(days, _source)| days);
    let after = df_core::task_retention::effective_period_days(days, facts.instance_days);
    let confirmed = form.confirm.unwrap_or(false);
    if !confirmed
        && df_core::task_retention::change_starts_grace(before, after)
        && let Some(new_days) = after
    {
        let now = Timestamp::now();
        match df_db::task_retention::count_newly_due(&state.pool, key, days, now).await {
            Ok(count) if count > 0 => {
                return confirmation(key, new_days, count, now + df_core::task_retention::GRACE);
            }
            Ok(_) => {}
            Err(e) => return internal_error(&e),
        }
    }
    match df_db::task_retention::set_project_period(&state.pool, key, days, &user.principal()).await
    {
        Ok(_) => group_response(state, key, true, &FormErrors::default(), StatusCode::OK).await,
        Err(df_db::DbError::NotFound(_)) => not_found("The project"),
        Err(e) => internal_error(&e),
    }
}

/// The posted period as the stored value: `None` = the instance default, `Some(0)` = never.
fn parse_period(form: &RetentionForm) -> Result<Option<u32>, &'static str> {
    match form.mode {
        Some(RetentionMode::Instance) => Ok(None),
        Some(RetentionMode::Never) => Ok(Some(0)),
        Some(RetentionMode::Own) => match form
            .days
            .as_deref()
            .unwrap_or_default()
            .trim()
            .parse::<u32>()
        {
            Ok(days) if days > 0 => Ok(Some(days)),
            _ => Err("Own period needs a number of days above 0."),
        },
        None => Err("Unknown retention period."),
    }
}

/// The save confirmation of a shorter period (design D8): how many tasks become due and when.
/// The Save button posts the same form with `confirm=true`; Cancel closes the dialog.
fn confirmation(key: &str, new_days: u32, count: usize, due: Timestamp) -> Response {
    let sentence = if count == 1 {
        format!(
            "1 task of project {key} becomes due on {}, 7 days from now.",
            due.strftime("%Y-%m-%d")
        )
    } else {
        format!(
            "{count} tasks of project {key} become due on {}, 7 days from now.",
            due.strftime("%Y-%m-%d")
        )
    };
    let body = html! {
        p class=(DIALOG_TEXT_CLASS) {
            (sentence) " Nothing is deleted earlier. Tasks you keep are not deleted."
        }
        div class=(BUTTON_ROW_CLASS) {
            button type="button" "x-on:click"="$el.closest('dialog').close()"
                class=(action_class(ButtonKind::Secondary)) { "Cancel" }
            button type="submit" form=(FORM_ID)
                hx-post={"/projects/" (key) "/retention"}
                hx-vals=(r#"{"action": "save", "confirm": "true"}"#)
                hx-include={"#" (FORM_ID)}
                hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML"
                class=(action_class(ButtonKind::Primary)) { "Save" }
        }
    };
    dialog_with(
        "retention-confirm",
        &format!("Delete after {new_days} days?"),
        DialogStyle::Sheet,
        body,
    )
    .into_response()
}

/// The answer that re-renders the group: retargeted from the composer slot the buttons post to,
/// and closing a confirmation dialog that may be open.
async fn group_response(
    state: &WebState,
    key: &str,
    admin: bool,
    errors: &FormErrors,
    status: StatusCode,
) -> Response {
    match load(state, key).await {
        Ok(view) => {
            let mut response = group(key, &view, admin, errors).into_response();
            *response.status_mut() = status;
            let headers = response.headers_mut();
            headers.insert(
                "HX-Retarget",
                HeaderValue::from_static("#project-retention"),
            );
            headers.insert("HX-Reswap", HeaderValue::from_static("outerHTML"));
            headers.insert("HX-Trigger", HeaderValue::from_static("modal-close"));
            response
        }
        Err(response) => response,
    }
}
