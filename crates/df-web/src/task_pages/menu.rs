//! The task menu of the task header (spec `task-ui`, "Task menu"; change `task-retention`
//! section 7.1): a borderless three-dot button at the right end of the header that opens a menu
//! with "Export", "Reset workspace" and "Delete", each opening its confirmation dialog. "Delete"
//! is disabled with a tooltip naming the blocking task when the task is not deletable. The
//! delete confirmation is shared with the chat pages ([`delete_dialog`]).

use df_core::TaskStatus;
use df_db::task_retention::{DeletePrecondition, DeletionBlocker};
use df_db::task_views::{DeletionSubtreeItem, RunView, TaskDetail};
use maud::{Markup, html};

use crate::components::{
    ButtonKind, Confirm, DIALOG_TEXT_CLASS, DialogFrame, Icon, MENU_ITEM_CLASS, action_class,
    action_menu, confirm_dialog, icon, ref_dialog,
};
use crate::htmx::Region;
use crate::layout::item_path;

/// What the menu and its dialogs know about the task beyond the detail itself.
#[derive(Debug, Default)]
pub(crate) struct TaskMenu {
    /// A run of the task is not terminal: "Reset workspace" is disabled.
    pub active_run: bool,
    /// The whole subtree a delete removes, listed in the delete confirmation.
    pub subtasks: Vec<DeletionSubtreeItem>,
    /// Why Delete is disabled, when the task is not deletable (advisory, `task-retention` 7.1).
    pub blocker: Option<DeletionBlocker>,
}

/// Whether a run of the task is not terminal.
pub(crate) fn active_run(runs: &[RunView]) -> bool {
    runs.iter().any(|run| !run.state.is_terminal())
}

/// The tooltip of a disabled Delete: it names the blocking task ("DF-21 is still running").
pub(crate) fn blocker_tooltip(blocker: &DeletionBlocker) -> String {
    match &blocker.precondition {
        DeletePrecondition::AlreadyDeleted => "This task is already deleted".to_string(),
        DeletePrecondition::OpenTask(key) => match blocker.status {
            Some(TaskStatus::Running) => format!("{key} is still running"),
            _ => format!("{key} is not closed yet"),
        },
        DeletePrecondition::ChatNotArchived(key) => format!("{key} is not archived"),
        DeletePrecondition::ActiveRun(key, number) => {
            format!("Run {number} of {key} is not finished")
        }
    }
}

/// The task menu: the three-dot button, its dropdown and the three dialogs, in one Alpine scope
/// so the menu items open the dialogs through `$refs`.
pub(crate) fn task_menu(task: &TaskDetail, menu: &TaskMenu) -> Markup {
    let key = task.key.as_str();
    let export_url = format!("{}/export", item_path(key));
    let items = html! {
        li {
            button type="button" role="menuitem"
                "x-on:click"="open = false; $refs.exportDialog.showModal()"
                class={(MENU_ITEM_CLASS) " text-text hover:bg-sunk"} {
                (icon(Icon::Download)) "Export"
            }
        }
        @if !task.read_only_workspace {
            li {
                @if menu.active_run {
                    button type="button" role="menuitem" disabled
                        title="Stop the run first"
                        class={(MENU_ITEM_CLASS) " cursor-not-allowed text-faint"} {
                        (icon(Icon::Undo)) "Reset workspace"
                    }
                } @else {
                    button type="button" role="menuitem"
                        "x-on:click"="open = false; $refs.resetDialog.showModal()"
                        class={(MENU_ITEM_CLASS) " text-text hover:bg-sunk"} {
                        (icon(Icon::Undo)) "Reset workspace"
                    }
                }
            }
        }
        li class="group relative" {
            @if let Some(blocker) = &menu.blocker {
                button type="button" role="menuitem" disabled
                    aria-describedby="task-delete-reason"
                    class={(MENU_ITEM_CLASS) " cursor-not-allowed text-faint"} {
                    (icon(Icon::Trash)) "Delete"
                }
                // The dark tooltip of the board sits left of the item; the disabled button
                // names it through aria-describedby.
                span id="task-delete-reason" role="tooltip"
                    class="pointer-events-none absolute top-1/2 right-full z-30 mr-2 hidden -translate-y-1/2 rounded-lg bg-ink px-2 py-1 text-xs whitespace-nowrap text-panel group-hover:block" {
                    (blocker_tooltip(blocker))
                }
            } @else {
                button type="button" role="menuitem"
                    "x-on:click"="open = false; $refs.deleteDialog.showModal()"
                    class={(MENU_ITEM_CLASS) " text-failed hover:bg-sunk"} {
                    (icon(Icon::Trash)) "Delete"
                }
            }
        }
    };
    let tail = html! {
        (export_warning_dialog("exportDialog", "export-title", key, &export_url))
        @if !task.read_only_workspace && !menu.active_run {
            (reset_dialog(task))
        }
        (task_delete_dialog(task, &menu.subtasks))
    };
    action_menu("Task menu", items, tail)
}

/// The export warning (spec `task-export`, "Export warning"): the archive may contain secrets
/// and no import is promised. Shared with the chat pages. `x_ref` and `title_id` name the dialog
/// in the caller's Alpine scope.
pub(crate) fn export_warning_dialog(
    x_ref: &str,
    title_id: &str,
    key: &str,
    export_url: &str,
) -> Markup {
    ref_dialog(
        &DialogFrame {
            x_ref,
            title_id,
            title: html! { "Export " (key) "?" },
            open_on_load: false,
        },
        html! {
            p class=(DIALOG_TEXT_CLASS) {
                "The archive contains everything the transcript and artifacts contain, including secrets that were pasted or printed. No import is promised: the format is versioned, but there is no way to read an archive back into Dark Factory."
            }
            div class="mt-5 flex flex-col-reverse gap-2 md:flex-row md:justify-end" {
                button type="button" "x-on:click"=(format!("$refs.{x_ref}.close()"))
                    class=(action_class(ButtonKind::Secondary)) { "Cancel" }
                a href=(export_url) "x-on:click"=(format!("$refs.{x_ref}.close()"))
                    class=(action_class(ButtonKind::Primary)) {
                    (icon(Icon::Download)) "Download"
                }
            }
        },
    )
}

/// The confirmation of "Reset workspace", moved from the status select to the task menu (spec
/// `task-ui`, "Reset workspace action"); it names what is lost (design D2).
fn reset_dialog(task: &TaskDetail) -> Markup {
    let action = format!("{}/reset-workspace", item_path(&task.key));
    confirm_dialog(&Confirm {
        frame: DialogFrame {
            x_ref: "resetDialog",
            title_id: "reset-title",
            title: html! { "Reset workspace of " (task.key) "?" },
            open_on_load: false,
        },
        body: html! {
            p class=(DIALOG_TEXT_CLASS) {
                "This deletes the task's volume with its clone and build caches. The next run clones the repository again and restores the WIP snapshot if there is one."
            }
            p class=(DIALOG_TEXT_CLASS) {
                "Lost for good: commits that were not pushed and uncommitted changes without a WIP snapshot."
            }
        },
        keep_label: "Keep workspace",
        confirm: html! {
            button type="button" hx-post=(action) hx-target=(Region::TaskDetails.selector()) hx-swap="outerMorph"
                "x-on:click"="$refs.resetDialog.close()" class=(action_class(ButtonKind::Danger)) { "Reset workspace" }
        },
    })
}

/// What the shared delete confirmation of a task or chat shows beyond the key.
pub(crate) struct DeleteDialog<'a> {
    /// The `x-ref` of the dialog in the caller's Alpine scope.
    pub x_ref: &'a str,
    /// The id of the dialog title.
    pub title_id: &'a str,
    /// The sentence under the title ("Deletes DF-1 and its subtasks. This cannot be undone.").
    pub body_text: String,
    /// The text of the "Removed" block.
    pub removed: &'a str,
    /// The text of the "Stays" block.
    pub stays: &'a str,
    /// The "Deleted with it" block ([`deleted_with_block`]): the subtree the delete removes,
    /// empty when the task or chat has no subtasks.
    pub deleted_with: Markup,
    /// The hint under the blocks.
    pub hint: String,
    /// The delete endpoint.
    pub delete_url: String,
    /// The export endpoint of "Export first".
    pub export_url: String,
}

/// The delete confirmation of a task or chat (spec `task-ui`, "Delete action"; spec `chat-ui`,
/// "Delete an archived chat"): what is removed and what stays, and "Export first", which
/// downloads the archive while the dialog stays open (the `deleteDialog` component,
/// `scripts/deleteDialog.ts`).
pub(crate) fn delete_dialog(key: &str, dialog: &DeleteDialog<'_>) -> Markup {
    let args = serde_json::json!({
        "exportUrl": dialog.export_url,
        "filename": format!("{key}.zip"),
    });
    html! {
        dialog x-ref=(dialog.x_ref) aria-labelledby=(dialog.title_id)
            "x-on:click"="$event.target === $el && $el.close()"
            class=(crate::components::DIALOG_CLASS) {
            div class="rounded-2xl border border-border bg-panel p-5 shadow-lg"
                x-data=(format!("deleteDialog({args})")) {
                h2 id=(dialog.title_id) class="text-lg font-semibold" { "Delete " (key) "?" }
                p class=(DIALOG_TEXT_CLASS) { (dialog.body_text) }
                div class="mt-3 space-y-2 text-sm font-normal" {
                    div {
                        p class="font-medium" { "Removed" }
                        p class="text-muted" { (dialog.removed) }
                    }
                    div {
                        p class="font-medium" { "Stays" }
                        p class="text-muted" { (dialog.stays) }
                    }
                    (dialog.deleted_with)
                }
                p x-show="!exporting && !failed" class=(DIALOG_TEXT_CLASS) { (dialog.hint) }
                p x-show="exporting" x-cloak class=(DIALOG_TEXT_CLASS) {
                    "Preparing " (key) ".zip. Delete is enabled when the download is complete."
                }
                p x-show="failed" x-cloak class={(DIALOG_TEXT_CLASS) " text-failed"} {
                    "Export failed. Nothing was deleted. Press “Export first” to try again."
                }
                div class="mt-5 flex flex-col-reverse gap-2 md:flex-row md:items-center" {
                    button type="button" "x-on:click"="exportFirst()" ":disabled"="exporting"
                        class=(action_class(ButtonKind::Secondary)) {
                        (icon(Icon::Download))
                        span x-show="!exporting" { "Export first" }
                        span x-show="exporting" x-cloak { "Exporting…" }
                    }
                    button type="button" "x-on:click"="$el.closest('dialog').close()"
                        class={(action_class(ButtonKind::Secondary)) " md:ml-auto"} { "Cancel" }
                    button type="button" hx-post=(dialog.delete_url) hx-swap="none" ":disabled"="exporting"
                        "x-on:click"="$el.closest('dialog').close()"
                        class=(action_class(ButtonKind::Danger)) { "Delete" }
                }
            }
        }
    }
}

/// The "Deleted with it" block of the delete confirmation: the whole subtree a delete removes,
/// at any depth (`task-retention` D7), each row linking to its page and its export. Empty when
/// the task has no subtasks. Shared by the task and the chat delete confirmations.
pub(crate) fn deleted_with_block(subtasks: &[DeletionSubtreeItem]) -> Markup {
    if subtasks.is_empty() {
        html! {}
    } else {
        html! {
            div {
                p class="font-medium" { "Deleted with it" }
                ul class="mt-1 space-y-1" {
                    @for subtask in subtasks {
                        li {
                            // Phone: the row is one link to the subtask page.
                            a href=(item_path(&subtask.key)) class="flex items-center gap-2 text-accent-strong md:hidden" {
                                span class="font-mono text-xs" { (subtask.key) }
                                span class="truncate" { (subtask.title) }
                            }
                            div class="hidden items-center gap-2 md:flex" {
                                span class="font-mono text-xs" { (subtask.key) }
                                span class="min-w-0 flex-1 truncate" { (subtask.title) }
                                a href=(item_path(&subtask.key)) class="text-accent-strong hover:underline" { "Open" }
                                a href=(format!("{}/export", item_path(&subtask.key))) class="text-accent-strong hover:underline" { "Export" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The delete confirmation of a task (spec `task-ui`, "Delete action"): the whole subtree
/// deleted with the task, at any depth (`task-retention` D7).
fn task_delete_dialog(task: &TaskDetail, subtasks: &[DeletionSubtreeItem]) -> Markup {
    let key = task.key.as_str();
    let deleted_with = deleted_with_block(subtasks);
    let body_text = if subtasks.is_empty() {
        format!("Deletes {key}. This cannot be undone.")
    } else {
        format!("Deletes {key} and its subtasks. This cannot be undone.")
    };
    let hint = if subtasks.is_empty() {
        format!("“Export first” downloads {key}.zip before you delete.")
    } else {
        format!("“Export first” exports {key} only, not its subtasks.")
    };
    delete_dialog(
        key,
        &DeleteDialog {
            x_ref: "deleteDialog",
            title_id: "delete-title",
            body_text,
            removed: "Transcript, messages, artifacts, workspace, description, completion summary, status line, PR body, and each run's detail text and summary.",
            stays: "Title, status, PR link, run numbers, outcomes and times, and usage.",
            deleted_with,
            hint,
            delete_url: format!("{}/delete", item_path(key)),
            export_url: format!("{}/export", item_path(key)),
        },
    )
}
