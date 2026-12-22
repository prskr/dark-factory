//! The Retention block of the task details and the Keep exemption (`task-retention` 7.4, spec
//! `task-ui`, "Deletion date on the task page"; design D8): the due date of the task's tree when
//! it is at most 7 days away, and the Keep / Remove exemption action. The exemption belongs to
//! the task that holds it: another task of a kept tree names the holder and offers Keep, which
//! sets its own exemption.

use df_db::task_retention::RetentionStatus;
use df_db::task_views::TaskDetail;
use jiff::Timestamp;
use maud::{Markup, html};

use crate::components::lists::SMALL_HEADING_CLASS;
use crate::htmx::Region;
use crate::layout::item_path;

/// The Retention block below the properties: the state text and the Keep action on one row.
/// Absent when automatic retention does not apply to the task's tree. The due date shows from
/// 7 days before it ([`df_core::task_retention::DUE_SOON_WINDOW`]).
pub(crate) fn retention_block(
    task: &TaskDetail,
    status: &RetentionStatus,
    now: Timestamp,
) -> Markup {
    if !status.applies {
        return html! {};
    }
    let hold_url = format!("{}/retention-hold", item_path(&task.key));
    let due_soon = status
        .due_at
        .is_some_and(|due| due <= now + df_core::task_retention::DUE_SOON_WINDOW);
    // The 32 px outline button of the board.
    let button = "inline-flex min-h-11 shrink-0 items-center rounded-control border border-border bg-panel px-3 text-sm font-medium text-text hover:bg-sunk lg:min-h-8";
    html! {
        div class="border-b border-border px-5 py-4" {
            p class=(SMALL_HEADING_CLASS) { "Retention" }
            div class="mt-2 flex items-center gap-3" {
                span class="min-w-0 flex-1 text-sm" {
                    @if status.held {
                        "Kept; not deleted automatically"
                    } @else if let Some(holder) = &status.held_by {
                        // The tree is kept, but this task does not hold the exemption.
                        "Kept by "
                        a href=(item_path(&holder.to_string())) class="text-accent-strong hover:underline" { (holder) }
                        "; not deleted automatically"
                    } @else if due_soon {
                        @if let Some(due) = status.due_at {
                            span class="text-status-limited-fg" {
                                "Will be deleted on " (due.strftime("%Y-%m-%d").to_string())
                            }
                        }
                    }
                }
                @if status.held {
                    button type="button" hx-post=(hold_url) hx-vals=(r#"{"hold": "off"}"#)
                        hx-target=(Region::TaskDetails.selector()) hx-swap="outerMorph"
                        class=(button) { "Remove exemption" }
                } @else {
                    // Keep on every task retention applies to (spec `task-ui`, "Deletion date
                    // on the task page"): on a task of a tree kept elsewhere it sets the task's
                    // own exemption.
                    button type="button" hx-post=(hold_url) hx-vals=(r#"{"hold": "on"}"#)
                        hx-target=(Region::TaskDetails.selector()) hx-swap="outerMorph"
                        class=(button) { "Keep" }
                }
            }
        }
    }
}
