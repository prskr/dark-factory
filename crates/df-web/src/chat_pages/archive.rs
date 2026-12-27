//! The archive modal of a project (`specs/chat-ui/spec.md`, "Archive modal"): a searchable list of
//! the archived chats; a selected chat shows its read-only transcript and its artifacts, an
//! opened artifact replaces the cards. Everything the modal does is a request for its body.

use axum::Extension;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use df_core::TaskId;
use df_db::chat_views::ChatListItem;
use df_db::task_views::TaskDetail;
use jiff::Timestamp;
use maud::{Markup, html};
use serde::Deserialize;

use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::{
    DialogStyle, ICON_BUTTON_CLASS, Icon, MarkerInset, TabsStyle, avatar, dialog_with, icon,
    initials, tab_class, tab_marker,
};
use crate::htmx::Region;
use crate::layout::item_path;
use crate::responses::{gone, internal_error, not_found};
use crate::transcript::render_transcript;

/// The query of the modal: what it shows. `part=body` asks for the body alone (a request from
/// inside the modal); without it the answer is the dialog. `view=deleted` lists the deleted
/// chats instead of the archived ones.
#[derive(Debug, Default, Deserialize)]
pub(super) struct ArchiveQuery {
    project: Option<String>,
    q: Option<String>,
    chat: Option<String>,
    tab: Option<String>,
    artifact: Option<String>,
    part: Option<String>,
    view: Option<String>,
}

/// Which list the modal shows: the archived chats or the deleted ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Archived,
    Deleted,
}

impl View {
    fn parse(view: Option<&str>) -> Self {
        if view == Some("deleted") {
            Self::Deleted
        } else {
            Self::Archived
        }
    }

    /// The list filter of the view.
    fn filter(self) -> df_db::chat_views::ChatFilter {
        match self {
            Self::Archived => df_db::chat_views::ChatFilter::Archived,
            Self::Deleted => df_db::chat_views::ChatFilter::Deleted,
        }
    }

    /// The title of the dialog.
    fn title(self) -> &'static str {
        match self {
            Self::Archived => "Archived chats",
            Self::Deleted => "Deleted chats",
        }
    }

    /// The accessible name of the search field.
    fn search_label(self) -> &'static str {
        match self {
            Self::Archived => "Search archived chats",
            Self::Deleted => "Search deleted chats",
        }
    }

    /// The placeholder of the search field: a deleted chat's messages are no longer searched,
    /// its content is no longer served (`task-retention` D9).
    fn search_placeholder(self) -> &'static str {
        match self {
            Self::Archived => "Search topic, persona and messages",
            Self::Deleted => "Search topic and persona",
        }
    }
}

/// Which tab of a selected chat is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Transcript,
    Artifacts,
}

impl Tab {
    fn parse(tab: Option<&str>) -> Self {
        if tab == Some("artifacts") {
            Self::Artifacts
        } else {
            Self::Transcript
        }
    }
}

/// Where the modal stands, as the links inside it keep it.
struct Stand<'a> {
    project: &'a str,
    q: &'a str,
    view: View,
}

impl Stand<'_> {
    fn url(&self, chat: Option<&str>, tab: Option<&str>, artifact: Option<&str>) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("part", "body")
            .append_pair("project", self.project);
        if self.view == View::Deleted {
            query.append_pair("view", "deleted");
        }
        if !self.q.is_empty() {
            query.append_pair("q", self.q);
        }
        for (name, value) in [("chat", chat), ("tab", tab), ("artifact", artifact)] {
            if let Some(value) = value {
                query.append_pair(name, value);
            }
        }
        format!("/chats/archive?{}", query.finish())
    }
}

/// `GET /chats/archive?project=KEY[&view=deleted][&q=..][&chat=KEY[&tab=artifacts[&artifact=NAME]]]`.
pub(super) async fn archive_modal(
    State(state): State<WebState>,
    Extension(_user): Extension<CurrentUser>,
    Query(query): Query<ArchiveQuery>,
) -> Response {
    let project_key = query.project.clone().unwrap_or_default();
    let projects = match df_db::chat_views::list_chat_projects(&state.pool).await {
        Ok(projects) => projects,
        Err(e) => return internal_error(&e),
    };
    let Some(project) = projects.into_iter().find(|p| p.key == project_key) else {
        return not_found("The project");
    };
    let view = View::parse(query.view.as_deref());
    let q = query.q.clone().unwrap_or_default();
    let chats =
        match df_db::chat_views::list_chats(&state.pool, &project.key, view.filter(), Some(&q))
            .await
        {
            Ok(chats) => chats,
            Err(e) => return internal_error(&e),
        };
    let stand = Stand {
        project: &project.key,
        q: &q,
        view,
    };
    // A selected chat is an archived chat of the project; the deleted list opens the deleted
    // chat page instead of a pane.
    let selected = match view {
        View::Archived => match selected_chat(&state, &query, &project.key).await {
            Ok(selected) => selected,
            Err(response) => return *response,
        },
        View::Deleted => None,
    };
    let total = match view {
        View::Archived => project.archived,
        View::Deleted => project.deleted,
    };
    let body = body(&state, &stand, &chats, total, selected, &query).await;
    let body = match body {
        Ok(body) => body,
        Err(response) => return *response,
    };
    if query.part.as_deref() == Some("body") {
        return body.into_response();
    }
    dialog_with("archive", view.title(), DialogStyle::Wider, body).into_response()
}

/// The chat the modal shows, if one is selected: an archived chat of the project. A deleted
/// chat answers `410 Gone` like every other content route (`task-retention` D9): its transcript
/// and artifacts are no longer served, also before the purge removed them.
async fn selected_chat(
    state: &WebState,
    query: &ArchiveQuery,
    project: &str,
) -> Result<Option<TaskDetail>, Box<Response>> {
    let Some(key) = query
        .chat
        .as_deref()
        .filter(|key| df_core::is_chat_key(key))
    else {
        return Ok(None);
    };
    match df_db::task_views::get_task_detail_by_key(&state.pool, key).await {
        Ok(Some(chat)) if chat.deleted => Err(Box::new(gone("The chat"))),
        Ok(Some(chat)) if chat.archived_at.is_some() && chat.project_key == project => {
            Ok(Some(chat))
        }
        Ok(_) => Err(Box::new(not_found("The archived chat"))),
        Err(e) => Err(Box::new(internal_error(&e))),
    }
}

async fn body(
    state: &WebState,
    stand: &Stand<'_>,
    chats: &[ChatListItem],
    total: i64,
    selected: Option<TaskDetail>,
    query: &ArchiveQuery,
) -> Result<Markup, Box<Response>> {
    let current = selected.as_ref().map(|chat| chat.key.as_str());
    let pane = match &selected {
        Some(chat) => Some(chat_pane(state, stand, chat, query).await?),
        None => None,
    };
    let count = match stand.view {
        View::Archived => format!("{} of {total} archived", chats.len()),
        View::Deleted => format!("{total} deleted"),
    };
    Ok(html! {
        div id=(Region::ArchiveBody.id()) x-data=(format!("archiveModal({})", serde_json::json!({ "selected": selected.is_some() })))
            class="flex h-[calc(100dvh-4.625rem)] min-h-0 md:h-[75dvh]" {
            aside ":class"="chat ? 'max-md:hidden' : ''"
                class={"flex min-h-0 flex-col border-r border-border " (if selected.is_some() { "w-full md:w-80 md:shrink-0" } else { "w-full" })} {
                div class="border-b border-border p-3" {
                    div class="flex items-center gap-2" {
                        label class="sr-only" for="archive-search" { (stand.view.search_label()) }
                        input id="archive-search" name="q" type="search" value=(stand.q) placeholder=(stand.view.search_placeholder())
                            hx-get=(Stand { project: stand.project, q: "", view: stand.view }.url(current, None, None))
                            hx-trigger="input changed delay:250ms, search" hx-target=(Region::ArchiveBody.selector()) hx-swap="outerHTML"
                            class="min-h-11 w-full rounded-control border border-border-strong bg-transparent px-3 text-sm lg:min-h-9";
                    }
                    // The toggle sits next to the count (design boards, "Archive modal").
                    div class="mt-1 flex items-center gap-2" {
                        p class="text-xs text-faint" { (count) }
                        (view_toggle(stand))
                    }
                }
                ul class="min-h-0 flex-1 overflow-y-auto" {
                    @for chat in chats {
                        @if stand.view == View::Deleted {
                            (deleted_row(chat))
                        } @else {
                            @let url = stand.url(Some(&chat.key), None, None);
                            li {
                                a href=(url) hx-get=(url) hx-target=(Region::ArchiveBody.selector()) hx-swap="outerHTML"
                                    "x-on:click"="chat = true"
                                    aria-current=[(current == Some(chat.key.as_str())).then_some("true")]
                                    class="block border-b border-border px-4 py-3 hover:bg-sunk aria-[current=true]:bg-accent-soft" {
                                    div class="flex items-center gap-2" {
                                        (avatar(&initials(&chat.persona_display_name)))
                                        span class="min-w-0 truncate text-sm font-medium" { (chat.persona_display_name) }
                                        span class="ml-auto shrink-0 font-mono text-xs text-faint" { (chat.key) }
                                    }
                                    div class="mt-1 truncate text-lead font-medium" { (chat.title) }
                                    @if !chat.last_message.is_empty() { div class="truncate text-xs text-muted" { (chat.last_message) } }
                                    div class="mt-1 flex items-center gap-2 text-xs text-faint" {
                                        span { (chat.artifacts) " artifacts" }
                                        @if let Some(at) = chat.archived_at { (archived_label(at)) }
                                    }
                                }
                            }
                        }
                    }
                    @if chats.is_empty() {
                        li class="px-4 py-8 text-center text-sm text-faint" {
                            @if stand.q.is_empty() {
                                @if stand.view == View::Deleted { "No deleted chats." } @else { "No archived chats." }
                            } @else {
                                @if stand.view == View::Deleted { "No deleted chat matches." } @else { "No archived chat matches." }
                            }
                        }
                    }
                }
            }
            @if let Some(pane) = pane { (pane) }
        }
    })
}

/// The toggle next to the count: "Archived" / "Deleted" pills, the active one filled dark.
fn view_toggle(stand: &Stand<'_>) -> Markup {
    let pill = |view: View, label: &str| {
        let url = Stand {
            project: stand.project,
            q: stand.q,
            view,
        }
        .url(None, None, None);
        let active = stand.view == view;
        html! {
            a href=(url) hx-get=(url) hx-target=(Region::ArchiveBody.selector()) hx-swap="outerHTML"
                aria-current=[active.then_some("true")]
                class={"inline-flex min-h-7 shrink-0 items-center rounded-full px-3 text-xs font-medium " (if active { "bg-ink text-panel" } else { "text-muted hover:bg-sunk" })} {
                (label)
            }
        }
    };
    html! {
        div class="flex shrink-0 gap-1" role="group" aria-label="Chat list" {
            (pill(View::Archived, "Archived"))
            (pill(View::Deleted, "Deleted"))
        }
    }
}

/// A row of the deleted list: persona, key and deletion date; the row opens the deleted chat
/// page.
fn deleted_row(chat: &ChatListItem) -> Markup {
    html! {
        li {
            a href={"/chats/" (chat.key)} class="block border-b border-border px-4 py-3 hover:bg-sunk" {
                div class="flex items-center gap-2" {
                    (avatar(&initials(&chat.persona_display_name)))
                    span class="min-w-0 truncate text-sm font-medium" { (chat.persona_display_name) }
                    span class="ml-auto shrink-0 font-mono text-xs text-faint" { (chat.key) }
                }
                div class="mt-1 truncate text-lead font-medium" { (chat.title) }
                @if let Some(at) = chat.deleted_at {
                    div class="mt-1 text-xs text-faint" {
                        "deleted " time datetime=(at.to_string()) { (at.strftime("%b %d").to_string()) }
                    }
                }
            }
        }
    }
}

/// The right side: header with the chat menu and the tabs, then the transcript or the artifacts.
async fn chat_pane(
    state: &WebState,
    stand: &Stand<'_>,
    chat: &TaskDetail,
    query: &ArchiveQuery,
) -> Result<Markup, Box<Response>> {
    let id = TaskId::from_uuid(chat.id);
    let tab = Tab::parse(query.tab.as_deref());
    // Why Delete would be refused and what it removes, for the menu (like the task menu). An
    // unparsable key is a broken row, not a chat without blockers: Delete must not be enabled.
    let key = match chat.key.parse::<df_core::TaskKey>() {
        Ok(key) => key,
        Err(error) => return Err(Box::new(internal_error(&error))),
    };
    let (subtasks, blocker) = tokio::try_join!(
        df_db::task_views::deletion_subtree(&state.pool, &key),
        df_db::task_retention::deletion_blocker(&state.pool, &key)
    )
    .map_err(|e| Box::new(internal_error(&e)))?;
    let content = match tab {
        Tab::Transcript => {
            let folder =
                crate::task_pages::load_folder(state, id, crate::task_pages::persona_label(chat))
                    .await
                    .map_err(|e| Box::new(internal_error(&e)))?;
            // Read-only: the transcript without its message box. Tool call rows carry the button
            // that loads their content from this chat (design D2).
            html! { div class="min-h-0 flex-1 overflow-y-auto p-4" { (render_transcript(folder.items(), &[], &item_path(&chat.key))) } }
        }
        Tab::Artifacts => {
            artifacts_content(state, stand, chat, id, query.artifact.as_deref()).await?
        }
    };
    let tab_link = |label: &str, target: Tab, name: &str| {
        let url = stand.url(Some(&chat.key), Some(name), None);
        html! {
            a href=(url) hx-get=(url) hx-target=(Region::ArchiveBody.selector()) hx-swap="outerHTML" role="tab" aria-selected=(tab == target)
                class=(tab_class(TabsStyle::Underline)) { (tab_marker(MarkerInset::Narrow)) (label) }
        }
    };
    Ok(html! {
        section class="flex min-h-0 min-w-0 flex-1 flex-col" aria-label="Archived chat" {
            header class="flex items-center gap-2 border-b border-border px-3 py-2" {
                button type="button" aria-label="Back to the archived chats" "x-on:click"="chat = false" class={(ICON_BUTTON_CLASS) " md:hidden"} { (icon(Icon::ChevronLeft)) }
                div class="min-w-0 flex-1" {
                    div class="truncate font-semibold" { (chat.title) }
                    div class="truncate text-xs text-muted" { (chat.persona_display_name) " · " span class="font-mono" { (chat.key) } }
                }
                (super::menu::archive_menu(chat, blocker.as_ref(), &subtasks))
            }
            div role="tablist" aria-label="Archived chat" class="flex gap-4 border-b border-border px-4" {
                (tab_link("Transcript", Tab::Transcript, "transcript"))
                (tab_link("Artifacts", Tab::Artifacts, "artifacts"))
            }
            (content)
        }
    })
}

/// The Artifacts tab: the cards, or the opened artifact with the way back to them.
async fn artifacts_content(
    state: &WebState,
    stand: &Stand<'_>,
    chat: &TaskDetail,
    id: TaskId,
    artifact: Option<&str>,
) -> Result<Markup, Box<Response>> {
    if let Some(name) = artifact {
        let (_meta, rendered) = crate::artifacts::rendered_artifact(
            state,
            id,
            &chat.key,
            name,
            crate::artifacts::Place::Page,
        )
        .await
        .map_err(|e| Box::new(internal_error(&e)))?
        .ok_or_else(|| Box::new(not_found("The artifact")))?;
        let back = stand.url(Some(&chat.key), Some("artifacts"), None);
        return Ok(html! {
            div class="flex min-h-0 flex-1 flex-col" {
                a href=(back) hx-get=(back) hx-target=(Region::ArchiveBody.selector()) hx-swap="outerHTML"
                    class="flex min-h-11 items-center gap-1 border-b border-border px-4 text-sm font-medium text-accent-strong" {
                    (icon(Icon::ArrowLeft)) "Artifacts"
                }
                (rendered)
            }
        });
    }
    let cards = crate::artifacts::load_cards(state, id)
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(html! {
        div class="min-h-0 flex-1 overflow-y-auto" {
            @if cards.is_empty() {
                p class="px-4 py-8 text-center text-sm text-faint" { "This chat has no artifacts." }
            } @else {
                (crate::artifacts::card_grid(&chat.key, &cards, |name| stand.url(Some(&chat.key), Some("artifacts"), Some(name))))
            }
        }
    })
}

/// "archived" and the day a chat was archived.
fn archived_label(at: Timestamp) -> Markup {
    html! { span class="ml-auto" { "archived " time datetime=(at.to_string()) { (at.strftime("%b %d").to_string()) } } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archived_label_shows_the_day_and_an_rfc3339_datetime() {
        let at: Timestamp = "2026-10-03T04:05:06Z".parse().unwrap();
        assert_eq!(
            archived_label(at).into_string(),
            "<span class=\"ml-auto\">archived <time datetime=\"2026-10-03T04:05:06Z\">Oct 03</time></span>"
        );
    }
}
