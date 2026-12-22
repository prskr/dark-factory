//! The three-dot menus of the chat pages (`task-retention` 7.5, spec `chat-ui`, "Export a chat"
//! and "Archive modal"): the chat header's menu with the single item "Export", and the archive
//! modal's menu with "Unarchive", "Export" and "Delete", each opening its dialog. Both use the
//! shared [`action_menu`] and the shared delete confirmation of `task_pages::menu`.

use df_db::task_retention::DeletionBlocker;
use df_db::task_views::{DeletionSubtreeItem, TaskDetail};
use maud::{Markup, html};

use crate::components::{Icon, MENU_ITEM_CLASS, action_menu, icon};
use crate::task_pages::menu::{
    DeleteDialog, blocker_tooltip, delete_dialog, deleted_with_block, export_warning_dialog,
};

/// The menu of the chat header: a borderless three-dot button at the end of the header with the
/// single item "Export". A chat that is not archived offers no Delete; it must be archived
/// first, and Delete lives in the archive modal.
pub(super) fn chat_menu(task: &TaskDetail) -> Markup {
    let key = task.key.as_str();
    let export_url = format!("/chats/{key}/export");
    let items = html! {
        li {
            button type="button" role="menuitem"
                "x-on:click"="open = false; $refs.chatExportDialog.showModal()"
                class={(MENU_ITEM_CLASS) " text-text hover:bg-sunk"} {
                (icon(Icon::Download)) "Export"
            }
        }
    };
    let tail = html! {
        (export_warning_dialog("chatExportDialog", "chat-export-title", key, &export_url))
    };
    action_menu("Chat menu", items, tail)
}

/// The menu of a selected chat in the archive modal: "Unarchive", "Export" and "Delete" (danger
/// tone), each opening its dialog. Delete is offered on every instance, whether or not a
/// retention period is set, and disabled with the reason when the chat is not deletable (like
/// the task menu, spec `chat-ui`, "Delete an archived chat"). The delete confirmation lists the
/// chat's subtree like the task dialog does: the delete removes it (`task-retention` D7).
pub(super) fn archive_menu(
    chat: &TaskDetail,
    blocker: Option<&DeletionBlocker>,
    subtasks: &[DeletionSubtreeItem],
) -> Markup {
    let key = chat.key.as_str();
    let export_url = format!("/chats/{key}/export");
    let items = html! {
        li {
            button type="button" role="menuitem" hx-post={"/chats/" (key) "/unarchive"} hx-swap="none"
                class={(MENU_ITEM_CLASS) " text-text hover:bg-sunk"} {
                (icon(Icon::Archive)) "Unarchive"
            }
        }
        li {
            button type="button" role="menuitem"
                "x-on:click"="open = false; $refs.archiveExportDialog.showModal()"
                class={(MENU_ITEM_CLASS) " text-text hover:bg-sunk"} {
                (icon(Icon::Download)) "Export"
            }
        }
        li class="group relative" {
            @if let Some(blocker) = blocker {
                button type="button" role="menuitem" disabled
                    aria-describedby="chat-delete-reason"
                    class={(MENU_ITEM_CLASS) " cursor-not-allowed text-faint"} {
                    (icon(Icon::Trash)) "Delete"
                }
                // The dark tooltip of the board sits left of the item; the disabled button
                // names it through aria-describedby.
                span id="chat-delete-reason" role="tooltip"
                    class="pointer-events-none absolute top-1/2 right-full z-30 mr-2 hidden -translate-y-1/2 rounded-lg bg-ink px-2 py-1 text-xs whitespace-nowrap text-panel group-hover:block" {
                    (blocker_tooltip(blocker))
                }
            } @else {
                button type="button" role="menuitem"
                    "x-on:click"="open = false; $refs.archiveDeleteDialog.showModal()"
                    class={(MENU_ITEM_CLASS) " text-failed hover:bg-sunk"} {
                    (icon(Icon::Trash)) "Delete"
                }
            }
        }
    };
    let tail = html! {
        (export_warning_dialog("archiveExportDialog", "archive-export-title", key, &export_url))
        (delete_dialog(key, &DeleteDialog {
            x_ref: "archiveDeleteDialog",
            title_id: "archive-delete-title",
            body_text: if subtasks.is_empty() {
                format!("Deletes {key}. This cannot be undone.")
            } else {
                format!("Deletes {key} and its subtasks. This cannot be undone.")
            },
            removed: "Transcript, messages, artifacts, workspace, and each run's detail text and summary.",
            stays: "Topic, persona, key, run numbers, outcomes and times, and usage.",
            deleted_with: deleted_with_block(subtasks),
            hint: format!("“Export first” downloads {key}.zip before you delete."),
            delete_url: format!("/chats/{key}/delete"),
            export_url: format!("/chats/{key}/export"),
        }))
    };
    action_menu("Chat menu", items, tail)
}
