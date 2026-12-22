//! The deleted task page (spec `task-ui`, "Deleted task page"; change `task-retention` section
//! 7.1): a tombstone's page shows its key, title, final status, PR link, parent, creator, runs
//! and usage, and a banner that says when and by whom it was deleted. No transcript, no message
//! input, no artifacts, no task menu and no actions; the run cards show no detail text.

use df_db::model_usage::MinionTaskUsage;
use df_db::task_views::{RunView, TaskDetail};
use maud::{Markup, html};

use crate::components::lists::SMALL_HEADING_CLASS;
use crate::components::{
    ICON_BUTTON_CLASS, Icon, definition_list, detail_head, icon, section, status_badge,
};
use crate::htmx::Region;

/// What the deleted page renders beyond the detail itself.
pub(crate) struct DeletedSelected {
    pub detail: TaskDetail,
    pub runs: Vec<RunView>,
    pub minion: MinionTaskUsage,
}

/// The plain header of a deleted task: key, title and the final status, without the rename
/// button, the status select or the task menu.
pub(crate) fn deleted_head(task: &TaskDetail) -> Markup {
    detail_head(
        Region::TaskHead,
        &task.key,
        &task.title,
        html! {
            div class="flex items-center gap-2" {
                a href="/tasks" aria-label="Back to tasks" class={(ICON_BUTTON_CLASS) " md:hidden"} {
                    (icon(Icon::ChevronLeft))
                }
                span class="shrink-0 font-mono text-sm text-faint" { (task.key) }
                span class="min-w-0 flex-1 truncate text-base font-semibold" { (task.title) }
                (status_badge(task.status))
            }
        },
    )
}

/// The banner on top of the transcript column: when and by whom the task was deleted, and that
/// its content was removed. Shared with the deleted chat page.
pub(crate) fn banner(task: &TaskDetail) -> Markup {
    let date = task
        .deleted_at
        .map_or_else(String::new, |at| at.strftime("%Y-%m-%d").to_string());
    let by = task.deleted_by_name.as_deref().unwrap_or("unknown");
    html! {
        div class="m-4 rounded-xl border border-border bg-sunk p-4 text-sm font-medium" role="status" {
            "Deleted on " (date) " by " (by) "; transcript, messages and artifacts were removed."
        }
    }
}

/// The main column and the details column of a deleted task.
pub(crate) fn deleted_columns(selected: &DeletedSelected) -> Markup {
    let task = &selected.detail;
    html! {
        section class="ws-main" aria-label="Task" {
            (deleted_head(task))
            div class="flex min-h-0 flex-1 flex-col" {
                (banner(task))
            }
        }
        (deleted_details_column(selected))
    }
}

/// The details column of a deleted task: the properties (with the plain status instead of the
/// select), the links and the runs with their usage. No actions, no run detail text.
fn deleted_details_column(selected: &DeletedSelected) -> Markup {
    let task = &selected.detail;
    let mut properties: Vec<(&'static str, Markup)> = vec![
        (
            "Status",
            html! { span { (super::view::status_name(task.status)) } },
        ),
        (
            "Project",
            html! { a href={"/projects/" (task.project_key)} class="text-accent-strong underline" { (task.project_name) } },
        ),
        ("Persona", html! { span { (task.persona_display_name) } }),
    ];
    properties.extend(super::view::shared_properties(task));
    html! {
        (crate::components::details_panel_with_heading(
            "Details",
            html! { h2 class=(SMALL_HEADING_CLASS) { "Details" } },
            html! {
                div class="border-b border-border px-5 py-4" {
                    (definition_list(&properties))
                }
                (section("Links", html! {
                    @if let Some(url) = &task.pr_url {
                        a href=(url) rel="noopener noreferrer" target="_blank"
                            class="text-accent-strong underline" {
                            "Pull request" @if let Some(number) = task.pr_number { " #" (number) }
                        }
                    } @else {
                        p class="text-sm text-muted" { "No pull request." }
                    }
                }))
                (super::view::runs_region(
                    &task.key,
                    &selected.runs,
                    task.persona_model.as_deref(),
                    &selected.minion,
                    true,
                ))
            },
        ))
    }
}
