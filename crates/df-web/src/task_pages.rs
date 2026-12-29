//! Task pages: the three-column workspace (list, transcript, details), the composer, rename and
//! the message input (`specs/task-ui/spec.md`, design D4 to D8).

mod composer;
pub(crate) mod deleted;
mod dependencies;
mod image_wait;
mod memory_block;
pub(crate) mod menu;
mod resume;
pub(crate) mod retention;
mod sidecars;
mod subtasks;
mod tool_call;
mod tree;
mod view;

use axum::extract::{Form, FromRequestParts, MatchedPath, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, patch, post};
use axum::{Extension, Router};
use df_core::forge::{PullRequestStates, pull_request_states};
use df_core::{
    ExistingBranch, PersonaId, ProjectId, PromptId, TITLE_MAX_CHARS, TaskId, TaskKey, TaskKind,
    sanitize_title, title_too_long,
};
use df_db::requests::TaskRef;
use df_db::task_views::{Dependencies, RunView, TaskDetail};
use df_db::volumes::VolumeError;
use df_db::{NewTask, TaskPlacement};
use df_proto::transcript::v1::ContentBlock;
use maud::{Markup, html};
use serde::Deserialize;

use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::PersonaLabel;
use crate::components::{ButtonKind, EmptyPanel, EmptySize, FormErrors, Icon, action_class, icon};
use crate::htmx::{Region, partial};
use crate::layout::{Shell, View, item_path, workspace_layout};
use crate::responses::{action_error, gone, htmx_redirect, internal_error, invalid, not_found};
use crate::sse;
use crate::transcript::{Folder, item_count, render_transcript_page};
pub(crate) use composer::{Choices, TaskForm};
use composer::{composer_dialog, composer_form};
pub(crate) use dependencies::dependencies_region;
pub(crate) use image_wait::ImageWait;
pub(crate) use memory_block::memory_block;
pub(crate) use resume::ResumeNote;
pub(crate) use subtasks::tab_panel as subtasks_panel;
pub(crate) use tool_call::tool_call_content;
pub(crate) use tree::{load_list, task_rows};
pub(crate) use view::{
    CancelNote, Filters, StatusFilter, composer_action, details_region, head_region, interruptible,
    list_column, message_area, pending_region, runs_region, status_name,
};
use view::{RunsData, details_column};

/// How many transcript rows the detail page renders at once.
const PAGE_BATCH: i64 = 1000;
/// Shown in the details when the provider could not delete the volume.
const RESET_FAILED: &str = "The workspace could not be reset. Try again later.";

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/", get(|| async { Redirect::to("/tasks") }))
        .route("/tasks", get(task_list).post(task_create))
        .route("/tasks/compose", get(composer))
        .route("/tasks/events", get(sse::task_list_events))
        .route("/tasks/{key}", get(task_detail))
        .route("/tasks/{key}/events", get(sse::task_events))
        .route("/tasks/{key}/messages", post(message_create))
        .route(
            "/tasks/{key}/messages/{id}",
            patch(message_edit).delete(message_remove),
        )
        .route("/tasks/{key}/title", post(task_rename))
        .route("/tasks/{key}/done", post(task_done))
        .route("/tasks/{key}/stop", post(task_stop))
        .route("/tasks/{key}/interrupt", post(task_interrupt))
        .route("/tasks/{key}/cancel", post(task_cancel))
        .route("/tasks/{key}/delete", post(task_delete))
        .route("/tasks/{key}/retention-hold", post(task_retention_hold))
        .route("/tasks/{key}/reset-workspace", post(task_reset_workspace))
        .route("/tasks/{key}/runs/{run}/memory-block", get(memory_block))
        .route("/tasks/{key}/tool-calls/{item}", get(tool_call_content))
        .route("/tasks/{key}/sidecars", get(sidecars::section))
        .route(
            "/tasks/{key}/runs/{run}/sidecars/{name}/log",
            get(sidecars::log_modal),
        )
        .merge(crate::artifacts::routes())
}

/// The query of the list pages.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListQuery {
    status: Option<String>,
    project: Option<String>,
    sort: Option<String>,
    open: Option<String>,
    parent: Option<String>,
}

impl ListQuery {
    pub(crate) fn filters(&self) -> Filters {
        Filters::new(
            self.status.as_deref(),
            self.project.as_deref(),
            self.sort.as_deref(),
        )
        .with_tree(self.open.as_deref(), self.parent.as_deref())
    }
}

/// Loads everything the stream and the page render for one task.
pub(crate) struct DetailData {
    pub task: TaskDetail,
    pub dependencies: Dependencies,
    pub runs: Vec<RunView>,
    /// The usage of the factory minion's calls for the task.
    pub minion: df_db::model_usage::MinionTaskUsage,
    /// The factory minion is on.
    pub minion_on: bool,
    pub pending: Vec<df_db::TaskMessageRow>,
    /// The direct subtasks, for the Subtasks tab.
    pub subtasks: Vec<df_db::task_views::SubtaskItem>,
    /// The whole subtree a delete removes, for the delete confirmation (`task-retention` D7).
    pub deletion_subtree: Vec<df_db::task_views::DeletionSubtreeItem>,
    /// What a queued task waits for because its project has no usable image.
    pub image_wait: Option<ImageWait>,
    /// Why the Delete action would be refused, for the task menu (`task-retention` 7.1).
    pub blocker: Option<df_db::task_retention::DeletionBlocker>,
    /// The retention status of the task's tree, for the Retention block (`task-retention` 7.4).
    pub retention: df_db::task_retention::RetentionStatus,
}

pub(crate) async fn load_detail(
    state: &WebState,
    task: TaskDetail,
) -> Result<DetailData, df_db::DbError> {
    let id = TaskId::from_uuid(task.id);
    let key: TaskKey = task
        .key
        .parse()
        .map_err(|error| df_db::DbError::InvalidData(format!("invalid task key: {error}")))?;
    let (
        runs,
        minion,
        pending,
        dependencies,
        subtasks,
        deletion_subtree,
        image_wait,
        blocker,
        retention,
    ) = tokio::try_join!(
        df_db::task_views::list_runs(&state.pool, id),
        df_db::model_usage::minion_usage_of_task(&state.pool, id),
        df_db::list_undelivered_messages(&state.pool, id),
        df_db::task_views::list_dependencies(&state.pool, id),
        df_db::task_views::list_subtasks(&state.pool, id),
        df_db::task_views::deletion_subtree(&state.pool, &key),
        ImageWait::load(state, &task),
        df_db::task_retention::deletion_blocker(&state.pool, &key),
        df_db::task_retention::retention_status(&state.pool, id)
    )?;
    Ok(DetailData {
        image_wait,
        task,
        dependencies,
        runs,
        minion,
        minion_on: crate::minion_pages::is_on(state).await,
        pending,
        subtasks,
        deletion_subtree,
        blocker,
        retention,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct TitleForm {
    title: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct MessageForm {
    message: String,
}

/// Everything the transcript and details columns render for one task.
struct Selected {
    detail: TaskDetail,
    dependencies: Dependencies,
    runs: Vec<RunView>,
    minion: df_db::model_usage::MinionTaskUsage,
    /// The factory minion is on (the state of the 🪄 button of the rename).
    minion_on: bool,
    pending: Vec<df_db::TaskMessageRow>,
    folder: Folder,
    show_hidden: bool,
    max_auto_resumes: u32,
    requests: Vec<crate::components::request_card::CardData>,
    artifacts: Vec<crate::artifacts::ArtifactCard>,
    subtasks: Vec<df_db::task_views::SubtaskItem>,
    /// The whole subtree a delete removes, for the delete confirmation.
    deletion_subtree: Vec<df_db::task_views::DeletionSubtreeItem>,
    image_wait: Option<ImageWait>,
    /// Why the Delete action would be refused, for the task menu.
    blocker: Option<df_db::task_retention::DeletionBlocker>,
    /// The retention status of the task's tree, for the Retention block.
    retention: df_db::task_retention::RetentionStatus,
}

/// The pane of the workspace: a live task with its transcript, or a deleted task's tombstone
/// page (`task-retention` 7.1).
enum Pane {
    Live(Box<Selected>),
    Deleted(Box<deleted::DeletedSelected>),
}

impl Pane {
    fn key(&self) -> &str {
        match self {
            Self::Live(s) => &s.detail.key,
            Self::Deleted(s) => &s.detail.key,
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Live(s) => format!("{} {}", s.detail.key, s.detail.title),
            Self::Deleted(s) => format!("{} {}", s.detail.key, s.detail.title),
        }
    }
}

/// Renders the workspace page; the transcript and details columns exist only for a selected task.
async fn workspace(
    state: &WebState,
    user: &CurrentUser,
    filters: &Filters,
    selected: Option<Pane>,
) -> Response {
    let list = load_list(&state.pool, filters);
    let projects =
        df_db::task_views::list_project_filter_items(&state.pool, filters.status.group());
    let (list, projects) = match tokio::try_join!(list, projects) {
        Ok(loaded) => loaded,
        Err(e) => return internal_error(&e),
    };
    let current = selected.as_ref().map(Pane::key);
    let compose = filters.compose_href();
    let shell = Shell::new(user, state).await;
    let (title, view) = match &selected {
        Some(s) => (s.title(), View::Task),
        None => ("Tasks".to_string(), View::List),
    };
    let body = html! {
        // `collapsed` (the details column of 1280 px and more) is remembered in this browser.
        div class="ws" ":data-collapsed"="collapsed" ":data-list-collapsed"="listCollapsed" "x-on:keydown.escape.window"="details = false"
            x-data="workspace" {
            (list_column(&list, &projects, filters, current, &shell))
            div id=(Region::WsDetail.id()) x-data=[selected.as_ref().map(|s| crate::artifacts::split_args(s.key()))] {
                @match &selected {
                    Some(Pane::Live(s)) => (selected_columns(s)),
                    Some(Pane::Deleted(s)) => (deleted::deleted_columns(s)),
                    None => section class="ws-main items-center justify-center" aria-label="Task" {
                        (EmptyPanel {
                            size: EmptySize::Workspace,
                            icon: Some(icon(Icon::Tasks)),
                            title: "No task selected",
                            text: "Pick a task from the list, or describe a new one and a persona starts on it.",
                            phone_hint: None,
                            action: html! {
                                button type="button" hx-get=(compose) hx-target=(Region::ComposerSlot.selector()) hx-swap="innerHTML"
                                    class={(action_class(ButtonKind::Primary)) " mt-1.5"} { (icon(Icon::Plus)) "New task" }
                            },
                        }.render())
                    },
                }
            }
        }
    };
    workspace_layout(&title, view, &compose, &shell, body).into_response()
}

fn selected_columns(s: &Selected) -> Markup {
    let key = s.detail.key.as_str();
    let events_url = format!("/tasks/{key}/events?after=r{}", s.folder.last_revision());
    let menu = menu::TaskMenu {
        active_run: menu::active_run(&s.runs),
        subtasks: s.deletion_subtree.clone(),
        blocker: s.blocker.clone(),
    };
    html! {
        div hx-sse:connect=(events_url) hx-swap="none" {}
        // The scrim closes the details panel where it floats over the transcript.
        div x-show="details" x-cloak "x-on:click"="details = false" class="fixed inset-0 z-30 bg-black/40 xl:hidden" {}
        section class="ws-main" aria-label="Task" {
            (head_region(&s.detail, None, s.minion_on, &menu))
            div class="flex min-h-0 flex-1" {
                div class="flex min-w-0 flex-1 flex-col" {
                    (transcript_scroll(render_transcript_page(s.folder.items(), &timeline_cards(&s.requests), &item_path(key))))
                    (message_area(key, &s.detail.persona_display_name, s.detail.status, &s.runs, &s.pending, s.show_hidden))
                }
                (crate::artifacts::split_pane())
            }
        }
        (details_column(
            &s.detail,
            &s.dependencies,
            RunsData {
                runs: &s.runs,
                minion: &s.minion,
            },
            &CancelNote::new(&s.runs, &s.pending),
            &ResumeNote::new(&s.detail, &s.runs, s.max_auto_resumes)
                .with_image_wait(s.image_wait.clone()),
            view::Panels {
                subtasks: &s.subtasks,
                artifacts: &s.artifacts,
                retention: Some(&s.retention),
            },
        ))
        // The container of the "Mark done" confirmation dialog, outside the live regions: an
        // update swaps `#task-details` and its siblings and must not remove an open dialog
        // (design D8).
        div id=(Region::TaskDoneDialog.id()) x-data="{}" {}
    }
}

/// The scrolling container of the transcript.
///
/// Follows new and growing items (DOM mutations) and a changed viewport or content height (queued
/// messages, loaded images) while the reader is within 48 px of the bottom; a swapped-in container
/// re-runs `init()` of `transcriptScroll` (`scripts/transcriptScroll.ts`), so opening another task
/// lands at the bottom too.
pub(crate) fn transcript_scroll(transcript: Markup) -> Markup {
    html! {
        // `relative`: the screen-reader-only text of a card (an absolutely positioned legend or
        // "chosen") then lies in this container and is clipped with it. Without it a card far
        // down the transcript made the page itself taller than the window.
        div id="transcript-scroll" class="relative min-h-0 flex-1 overflow-y-auto p-4"
            x-data="transcriptScroll" "x-on:scroll"="onScroll()" {
            (transcript)
        }
    }
}

/// The request cards of a task with the time they were raised, for the timeline.
pub(crate) fn timeline_cards(
    requests: &[crate::components::request_card::CardData],
) -> Vec<(jiff::Timestamp, Markup)> {
    requests
        .iter()
        .map(|card| {
            (
                card.row.created_at,
                crate::components::request_card::request_card(card, None),
            )
        })
        .collect()
}

async fn task_list(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Query(query): Query<ListQuery>,
) -> Response {
    workspace(&state, &user, &query.filters(), None).await
}

/// The persona of `task` as the author of its agent messages, as it is now: a renamed persona
/// also renames its old transcripts.
pub(crate) fn persona_label(task: &TaskDetail) -> PersonaLabel {
    PersonaLabel {
        id: Some(task.persona_id),
        display_name: task.persona_display_name.clone(),
        handle: task.persona_handle.clone(),
    }
}

/// The transcript of a task or chat as the page shows it: every stored item folded. The revision
/// of the folder is the cursor the page's stream starts from: an item that changes while the
/// items are read is read again, so no change falls between the page and its stream. The page
/// shows every tool call row without its content (the button loads it), so the read leaves the
/// content of all of them out; a `create_task` call keeps its own, for the title of the task it
/// created.
pub(crate) async fn load_folder(
    state: &WebState,
    id: TaskId,
    persona: PersonaLabel,
) -> Result<Folder, df_db::DbError> {
    use tracing::Instrument as _;

    let span = tracing::info_span!("transcript.load", transcript.items = tracing::field::Empty);
    let folder = async {
        let mut folder = Folder::new(persona).with_hidden_blocks(state.show_hidden_blocks);
        df_db::task_views::read_transcript(
            &state.pool,
            id,
            PAGE_BATCH,
            df_db::task_views::ToolCallContent::LeftOut,
            |item| {
                folder.apply(item);
            },
        )
        .await?;
        Ok::<Folder, df_db::DbError>(folder)
    }
    .instrument(span.clone())
    .await?;
    span.record("transcript.items", item_count(folder.items()) as u64);
    Ok(folder)
}

async fn task_detail(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
    Query(query): Query<ListQuery>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    // A deleted task renders its tombstone page instead of the transcript (`task-retention` 7.1);
    // its content endpoints keep answering 410 Gone.
    if task.deleted {
        let data = match load_detail(&state, task).await {
            Ok(data) => data,
            Err(e) => return internal_error(&e),
        };
        let selected = deleted::DeletedSelected {
            detail: data.task,
            runs: data.runs,
            minion: data.minion,
        };
        return workspace(
            &state,
            &user,
            &query.filters(),
            Some(Pane::Deleted(Box::new(selected))),
        )
        .await;
    }
    let id = TaskId::from_uuid(task.id);
    let folder = match load_folder(&state, id, persona_label(&task)).await {
        Ok(folder) => folder,
        Err(e) => return internal_error(&e),
    };
    let data = match load_detail(&state, task).await {
        Ok(data) => data,
        Err(e) => return internal_error(&e),
    };
    let task = TaskRef {
        key: data.task.key.clone(),
        title: data.task.title.clone(),
    };
    let requests = match crate::requests::task_cards(&state, id, &task).await {
        Ok(requests) => requests,
        Err(e) => return internal_error(&e),
    };
    let artifacts = match crate::artifacts::load_cards(&state, id).await {
        Ok(artifacts) => artifacts,
        Err(e) => return internal_error(&e),
    };
    let selected = Selected {
        detail: data.task,
        dependencies: data.dependencies,
        runs: data.runs,
        minion: data.minion,
        minion_on: data.minion_on,
        pending: data.pending,
        folder,
        show_hidden: state.show_hidden_blocks,
        max_auto_resumes: state.max_auto_resumes,
        requests,
        artifacts,
        subtasks: data.subtasks,
        deletion_subtree: data.deletion_subtree,
        image_wait: data.image_wait,
        blocker: data.blocker,
        retention: data.retention,
    };
    workspace(
        &state,
        &user,
        &query.filters(),
        Some(Pane::Live(Box::new(selected))),
    )
    .await
}

async fn choices(state: &WebState) -> Result<(Choices, Vec<(String, String)>), df_db::DbError> {
    let (projects, personas) = tokio::try_join!(
        df_db::catalog::list_projects(&state.pool),
        df_db::catalog::list_personas(&state.pool)
    )?;
    let keys = projects
        .iter()
        .map(|p| (p.key.clone(), p.id.to_string()))
        .collect();
    Ok((
        Choices {
            projects: projects
                .into_iter()
                .map(|p| (p.id.to_string(), format!("{} - {}", p.key, p.name)))
                .collect(),
            personas: personas
                .into_iter()
                .map(|p| (p.id.to_string(), p.display_name))
                .collect(),
        },
        keys,
    ))
}

#[derive(Debug, Default, Deserialize)]
struct ComposeQuery {
    project: Option<String>,
}

/// `GET /tasks/compose?project=KEY`: the composer, with the project of the current filter as
/// default.
async fn composer(State(state): State<WebState>, Query(query): Query<ComposeQuery>) -> Response {
    let (choices, keys) = match choices(&state).await {
        Ok(c) => c,
        Err(e) => return internal_error(&e),
    };
    let project = query
        .project
        .and_then(|key| keys.into_iter().find(|(k, _)| *k == key))
        .map_or_default(|(_, id)| id);
    let values = TaskForm {
        project,
        ..TaskForm::default()
    };
    composer_dialog(&values, &FormErrors::default(), &choices).into_response()
}

async fn task_create(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Form(form): Form<TaskForm>,
) -> Response {
    let (choices, _) = match choices(&state).await {
        Ok(c) => c,
        Err(e) => return internal_error(&e),
    };
    let mut errors = FormErrors::default();
    let description = form.description.trim().to_string();
    if description.is_empty() {
        errors.add("description", "Describe what the agent should do.");
    }
    let project = form
        .project
        .parse::<uuid::Uuid>()
        .ok()
        .filter(|id| has_choice(&choices.projects, id));
    if project.is_none() {
        errors.add("project", "Choose a project.");
    }
    let persona = form
        .persona
        .parse::<uuid::Uuid>()
        .ok()
        .filter(|id| has_choice(&choices.personas, id));
    if persona.is_none() {
        errors.add("persona", "Choose an assignee.");
    }
    let issue_number = match form.issue_number.trim() {
        "" => None,
        n => match n.parse::<i64>() {
            Ok(n) if n >= 1 => Some(n),
            _ => {
                errors.add("issue_number", "Must be a positive number.");
                None
            }
        },
    };
    let (Some(project), Some(persona), true) = (project, persona, errors.is_empty()) else {
        return invalid(composer_form(&form, &errors, &choices));
    };
    let placement = match branch_placement(&state, project, form.branch.trim()).await {
        Ok(placement) => placement,
        Err(BranchProblem::Shown(problem)) => {
            errors.add("branch", problem);
            return invalid(composer_form(&form, &errors, &choices));
        }
        Err(BranchProblem::Db(e)) => return internal_error(&e),
    };
    let created = df_db::create_task_on(
        &state.pool,
        NewTask {
            project_id: ProjectId::from_uuid(project),
            persona_id: PersonaId::from_uuid(persona),
            title: None,
            description,
            issue_number,
            created_by: user.principal(),
            parent_id: None,
            depends_on: Vec::new(),
        },
        placement,
    )
    .await;
    let (task, _) = match created {
        Ok(created) => created,
        Err(df_db::DbError::BranchHeld { task }) => {
            let held = branch_held_message(form.branch.trim(), task);
            errors.add("branch", format!("{held}, or pick another branch."));
            return invalid(composer_form(&form, &errors, &choices));
        }
        Err(e) => return internal_error(&e),
    };
    let entry = df_db::NewAuditEntry::new(
        user.principal(),
        user.roles.clone(),
        "task.create",
        "task",
        task.key.to_string(),
    )
    .with_details(&serde_json::json!({ "title": task.title }));
    // Best effort: the task exists already, so a failed audit entry is logged, not reported.
    let audited = match entry {
        Ok(entry) => df_db::write_audit_entry(&state.pool, &entry).await,
        Err(e) => Err(e),
    };
    if let Err(error) = audited {
        tracing::warn!(%error, task = %task.key, "audit entry for task creation failed");
    }
    htmx_redirect(&format!("/tasks/{}", task.key))
}

/// The placement of the composer's existing `branch` (empty: the task's own branch): validated
/// against the project's base branch and attached to its one open PR. Unlike an agent's
/// `create_task`, the project's agent branches don't apply to a board member.
async fn branch_placement(
    state: &WebState,
    project: uuid::Uuid,
    branch: &str,
) -> Result<TaskPlacement, BranchProblem> {
    if branch.is_empty() {
        return Ok(TaskPlacement::default());
    }
    let Some(record) = df_db::catalog::get_project(&state.pool, project).await? else {
        return Err(BranchProblem::Shown("Choose a project.".to_owned()));
    };
    let branch = ExistingBranch::parse(branch, &record.base_branch)
        .map_err(|problem| BranchProblem::Shown(format!("{problem}.")))?;
    df_db::place_on_branch(&*state.forge, &ProjectId::from_uuid(project), branch)
        .await
        .map_err(|problem| BranchProblem::Shown(problem.to_string()))
}

/// Why the composer's branch can't be placed: a message for the composer, or a failure.
enum BranchProblem {
    Shown(String),
    Db(df_db::DbError),
}

impl From<df_db::DbError> for BranchProblem {
    fn from(error: df_db::DbError) -> Self {
        Self::Db(error)
    }
}

/// "`branch` is held by DF-13. Finish or cancel DF-13 first": the start of every message about a
/// branch another open task holds; the caller adds what to do instead.
fn branch_held_message(branch: &str, holder: Option<TaskKey>) -> String {
    match holder {
        Some(holder) => format!("{branch} is held by {holder}. Finish or cancel {holder} first"),
        None => format!("{branch} is held by another task. Finish or cancel it first"),
    }
}

/// Which pages a handler serves: the `/tasks` routes or the `/chats` routes, which share the
/// handlers of messages, stop and interrupt. A key of the other kind is not found.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Section {
    pub kind: TaskKind,
}

impl<S: Send + Sync> FromRequestParts<S> for Section {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let route = MatchedPath::from_request_parts(parts, state)
            .await
            .map_err(|_unrouted| StatusCode::INTERNAL_SERVER_ERROR)?;
        let kind = if route.as_str().starts_with("/chats") {
            TaskKind::Chat
        } else {
            TaskKind::Task
        };
        Ok(Self { kind })
    }
}

impl Section {
    /// The not-found label of an entry of this section.
    pub(crate) fn what(self) -> &'static str {
        match self.kind {
            TaskKind::Chat => "The chat",
            TaskKind::Task => "The task",
        }
    }

    /// Whether `key` is of the kind this section serves.
    pub(crate) fn serves(self, key: &str) -> bool {
        df_core::is_chat_key(key) == (self.kind == TaskKind::Chat)
    }
}

/// Loads a task or chat by key; the error is the response to send. The key must be of the
/// section's kind.
pub(crate) async fn task_by_key(
    state: &WebState,
    section: Section,
    key: &str,
) -> Result<TaskDetail, Box<Response>> {
    if !section.serves(key) {
        return Err(Box::new(not_found(section.what())));
    }
    match df_db::task_views::get_task_detail_by_key(&state.pool, key).await {
        Ok(Some(task)) => Ok(task),
        Ok(None) => Err(Box::new(not_found(section.what()))),
        Err(e) => Err(Box::new(internal_error(&e))),
    }
}

/// Loads a task or chat by key for an endpoint that serves its content; a deleted task or chat
/// answers `410 Gone` (`task-retention` D9): its transcript, messages and artifacts are no
/// longer served, also before the purge removed them.
pub(crate) async fn content_task_by_key(
    state: &WebState,
    section: Section,
    key: &str,
) -> Result<TaskDetail, Box<Response>> {
    let task = task_by_key(state, section, key).await?;
    if task.deleted {
        return Err(Box::new(gone(section.what())));
    }
    Ok(task)
}

fn has_choice(options: &[(String, String)], id: &uuid::Uuid) -> bool {
    options.iter().any(|(value, _)| *value == id.to_string())
}

/// The task menu data of a task: whether a run is active, the subtree a delete removes and why
/// Delete would be refused (`task-retention` 7.1).
async fn load_menu(state: &WebState, task: &TaskDetail) -> Result<menu::TaskMenu, df_db::DbError> {
    let id = TaskId::from_uuid(task.id);
    let key: TaskKey = task
        .key
        .parse()
        .map_err(|error| df_db::DbError::InvalidData(format!("invalid task key: {error}")))?;
    let (runs, subtasks, blocker) = tokio::try_join!(
        df_db::task_views::list_runs(&state.pool, id),
        df_db::task_views::deletion_subtree(&state.pool, &key),
        df_db::task_retention::deletion_blocker(&state.pool, &key)
    )?;
    Ok(menu::TaskMenu {
        active_run: menu::active_run(&runs),
        subtasks,
        blocker,
    })
}

/// `POST /tasks/{key}/title`: a board member renames the task; the title is locked afterwards.
async fn task_rename(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
    Form(form): Form<TitleForm>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let minion = crate::minion_pages::is_on(&state).await;
    let menu = match load_menu(&state, &task).await {
        Ok(menu) => menu,
        Err(e) => return internal_error(&e),
    };
    if sanitize_title(&form.title).is_none() {
        return invalid(head_region(&task, Some("Enter a title."), minion, &menu));
    }
    if title_too_long(&form.title) {
        return invalid(head_region(
            &task,
            Some(&format!("At most {TITLE_MAX_CHARS} characters.")),
            minion,
            &menu,
        ));
    }
    let id = TaskId::from_uuid(task.id);
    if let Err(e) = df_db::rename_task(&state.pool, id, user.principal(), &form.title).await {
        return action_error(&e, section.what());
    }
    let task = match df_db::task_views::get_task_detail(&state.pool, id).await {
        Ok(Some(task)) => task,
        Ok(None) => return not_found("The task"),
        Err(e) => return internal_error(&e),
    };
    let mut response = head_region(&task, None, minion, &menu).into_response();
    response
        .headers_mut()
        .insert("HX-Trigger", HeaderValue::from_static("title-saved"));
    response
}

/// The posted form of "Mark done": `confirmed` is set only by the confirmation dialog, which
/// posts the same URL and nothing else; the server then closes by the current state and never
/// asks a second time (design D8).
#[derive(Debug, Default, Deserialize)]
pub(crate) struct DoneForm {
    #[serde(default)]
    confirmed: bool,
}

/// `POST /tasks/{key}/done`: a board member marks the task done; the PR, if any, is marked ready
/// for review by an outbox job. Before the transaction the route asks the forge for the state of
/// the pull requests of the subtasks (design D7, steps 1 and 2). When the closing would cancel
/// subtasks or the forge gave no answer about one, nothing is written and the answer is the
/// confirmation dialog in its own container (409, design D8). The answer is otherwise the details
/// region as the task is now, also when the task could not be marked done (409).
async fn task_done(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
    Form(form): Form<DoneForm>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let id = TaskId::from_uuid(task.id);
    // A task that can't be marked done is refused before the forge is asked (design D8): no
    // forge call and no confirmation. The status is checked again under the locks.
    if task.deleted {
        return gone(section.what());
    }
    if !task.status.can_mark_done() {
        return details_answer(&state, id, StatusCode::CONFLICT, None).await;
    }
    // The forge's answers about the pull requests of the subtasks, read before the transaction
    // (design D7, steps 1 and 2); a closing without one makes no call.
    let numbers = match df_db::tasks::pr_numbers_to_ask(&state.pool, id).await {
        Ok(numbers) => numbers,
        Err(e) => return action_error(&e, section.what()),
    };
    let states = if numbers.is_empty() {
        PullRequestStates::new()
    } else {
        let project = match df_db::get_task(&state.pool, id).await {
            Ok(Some(row)) => row.project_id,
            Ok(None) => return not_found(section.what()),
            Err(e) => return action_error(&e, section.what()),
        };
        let deadline = tokio::time::Instant::now() + df_core::forge::FORGE_READ_WAIT;
        pull_request_states(&*state.forge, &project, &numbers, deadline).await
    };
    match df_db::mark_task_done(&state.pool, id, &states, form.confirmed, user.principal()).await {
        Ok(()) => details_answer(&state, id, StatusCode::OK, None).await,
        Err(df_db::DbError::Conflict(_)) => {
            details_answer(&state, id, StatusCode::CONFLICT, None).await
        }
        Err(df_db::DbError::ConfirmClosing { cancelled, unknown }) => {
            done_confirm_answer(&task, &cancelled, &unknown)
        }
        Err(e) => action_error(&e, section.what()),
    }
}

/// The 409 answer of a "Mark done" that needs the confirmation (design D8): the dialog, already
/// open, in its own container; `HX-Reswap: none` keeps the request's own target untouched. The
/// swap goes inside the container, so the container keeps its id and its Alpine scope after
/// every answer: an outer swap would replace it with the bare dialog, and a second confirmation
/// would find no target.
fn done_confirm_answer(
    task: &TaskDetail,
    cancelled: &[df_db::ClosingCancel],
    unknown: &[TaskKey],
) -> Response {
    let dialog = view::done_confirm_dialog(&task.key, cancelled, unknown);
    let mut response = (
        StatusCode::CONFLICT,
        partial(Region::TaskDoneDialog.selector(), "innerHTML", dialog),
    )
        .into_response();
    response
        .headers_mut()
        .insert("HX-Reswap", HeaderValue::from_static("none"));
    response
}

/// `POST /tasks/{key}/stop`: a board member stops the active run. The page follows through the
/// live events, so the answer has no content (409 if there is no run to stop).
pub(crate) async fn task_stop(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    match df_db::stop_run(&state.pool, TaskId::from_uuid(task.id), user.principal()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(df_db::DbError::Conflict(_)) => StatusCode::CONFLICT.into_response(),
        Err(e) => action_error(&e, section.what()),
    }
}

/// `POST /tasks/{key}/interrupt`: a board member interrupts the running turn. The page follows
/// through the live events, so the answer has no content. Without a running turn nothing
/// happens and the answer is the pending region with the notice (409).
pub(crate) async fn task_interrupt(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    match df_db::interrupt_turn(&state.pool, TaskId::from_uuid(task.id), user.principal()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(df_db::DbError::NoTurnRunning) => {
            match stack(&state, &task, Some("No turn is running")).await {
                Ok(body) => (StatusCode::CONFLICT, body).into_response(),
                Err(response) => *response,
            }
        }
        Err(e) => internal_error(&e),
    }
}

/// `POST /tasks/{key}/cancel`: a board member cancels the task (the dialog asked before). The
/// answer is the details region as the task is now, also when it could not be cancelled (409).
async fn task_cancel(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let id = TaskId::from_uuid(task.id);
    let status = match df_db::cancel_task(&state.pool, id, user.principal()).await {
        Ok(()) => StatusCode::OK,
        Err(df_db::DbError::Conflict(_)) => StatusCode::CONFLICT,
        Err(e) => return action_error(&e, section.what()),
    };
    details_answer(&state, id, status, None).await
}

/// `POST /tasks/{key}/delete` and `POST /chats/{key}/delete`: a board member deletes the task or
/// chat and its whole subtree in one transaction (spec `task-retention`, "Manual delete";
/// design D9). The answer redirects to the deleted page; a task that is not deletable answers
/// 409 with the reason as a toast, and nothing is deleted.
pub(crate) async fn task_delete(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
) -> Response {
    if !section.serves(&key) {
        return not_found(section.what());
    }
    let Ok(task_key) = key.parse::<TaskKey>() else {
        return not_found(section.what());
    };
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(e) => return internal_error(&e),
    };
    let deleted = df_db::task_retention::delete_task(
        &mut tx,
        &task_key,
        &user.principal(),
        df_db::task_retention::DeletePolicy::Manual,
    )
    .await;
    match deleted {
        Ok(_) => match tx.commit().await {
            Ok(()) => htmx_redirect(&item_path(&key)),
            Err(e) => internal_error(&e),
        },
        Err(df_db::DbError::NotDeletable { reason, .. }) => crate::components::toast_answer(
            StatusCode::CONFLICT,
            crate::components::error_toast("Not deletable", &reason.to_string()),
        ),
        Err(df_db::DbError::NotFound(_)) => not_found(section.what()),
        Err(e) => internal_error(&e),
    }
}

/// The form of the Keep action: `hold` is `on` or `off` (design D9).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Hold {
    On,
    Off,
}

/// The posted form of the Keep action.
#[derive(Debug, Deserialize)]
pub(crate) struct HoldForm {
    hold: Hold,
}

/// `POST /tasks/{key}/retention-hold`: a board member keeps the task's tree from automatic
/// deletion or removes the exemption (spec `task-retention`, "Keep a task"; design D8, D9). The
/// answer is the details region as it is now; a deleted task answers 410 Gone.
pub(crate) async fn task_retention_hold(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
    Form(form): Form<HoldForm>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let hold = match form.hold {
        Hold::On => true,
        Hold::Off => false,
    };
    let id = TaskId::from_uuid(task.id);
    match df_db::task_retention::set_retention_hold(&state.pool, id, hold, &user.principal()).await
    {
        Ok(()) => details_answer(&state, id, StatusCode::OK, None).await,
        Err(e) => action_error(&e, section.what()),
    }
}

/// `POST /tasks/{key}/reset-workspace`: a board member deletes the task's volume (the dialog asked
/// before). The answer is the details region, also when a run is active (409) or the provider
/// failed (503, with an inline error).
async fn task_reset_workspace(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
) -> Response {
    let task = match task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let id = TaskId::from_uuid(task.id);
    let reset = df_db::volumes::reset_workspace(
        &state.pool,
        state.provider.as_ref(),
        &state.events,
        id,
        user.principal(),
        df_db::volumes::DELETE_TIMEOUT,
    )
    .await;
    let (status, error) = match reset {
        Ok(()) => (StatusCode::OK, None),
        Err(VolumeError::Db(df_db::DbError::Conflict(_))) => (StatusCode::CONFLICT, None),
        Err(VolumeError::Db(error)) => return action_error(&error, section.what()),
        Err(VolumeError::Provider(error)) => {
            tracing::error!(%error, task = %task.key, "resetting the workspace failed");
            (StatusCode::SERVICE_UNAVAILABLE, Some(RESET_FAILED))
        }
    };
    details_answer(&state, id, status, error).await
}

/// The details region of the task as it is now, with `status` and an optional inline `error`.
async fn details_answer(
    state: &WebState,
    id: TaskId,
    status: StatusCode,
    error: Option<&str>,
) -> Response {
    let task = match df_db::task_views::get_task_detail(&state.pool, id).await {
        Ok(Some(task)) => task,
        Ok(None) => return not_found("The task"),
        Err(e) => return internal_error(&e),
    };
    match load_detail(state, task).await {
        Ok(data) => (
            status,
            details_region(
                &data.task,
                &CancelNote::new(&data.runs, &data.pending),
                &ResumeNote::new(&data.task, &data.runs, state.max_auto_resumes)
                    .with_image_wait(data.image_wait.clone()),
                error,
                Some(&data.retention),
            ),
        )
            .into_response(),
        Err(e) => internal_error(&e),
    }
}

pub(crate) async fn message_create(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path(key): Path<String>,
    Form(form): Form<MessageForm>,
) -> Response {
    let Ok(task_key) = key.parse::<TaskKey>() else {
        return not_found(section.what());
    };
    let task = match content_task_by_key(&state, section, &task_key.to_string()).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let id = TaskId::from_uuid(task.id);
    let text = form.message.trim();
    let error = if task.archived_at.is_some() {
        // An archived chat takes no messages from board members; its subtasks' messages still queue.
        "This chat is archived. Unarchive it to write to it.".to_string()
    } else if text.is_empty() {
        "Write a message first.".to_string()
    } else {
        let content = vec![ContentBlock::text(text)];
        match df_db::queue_message(&state.pool, id, user.principal(), content).await {
            Ok(_) => return stream_renders_stack(Some("message-queued")),
            // Another open task holds the branch of this final task: nothing is queued.
            Err(df_db::DbError::BranchHeld { task: holder }) => {
                format!(
                    "Can't reopen: {}.",
                    branch_held_message(&task.branch, holder)
                )
            }
            Err(e) => return internal_error(&e),
        }
    };
    match stack(&state, &task, Some(&error)).await {
        Ok(body) if task.archived_at.is_some() => (StatusCode::CONFLICT, body).into_response(),
        Ok(body) => invalid(body),
        Err(response) => *response,
    }
}

/// `PATCH /tasks/{key}/messages/{id}`: replaces the text of a queued message that the agent has
/// not received yet.
pub(crate) async fn message_edit(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path((key, id)): Path<(String, String)>,
    Form(form): Form<MessageForm>,
) -> Response {
    let (task, prompt) = match queued_target(&state, section, &key, &id).await {
        Ok(target) => target,
        Err(response) => return *response,
    };
    let result = df_db::edit_queued_message(
        &state.pool,
        TaskId::from_uuid(task.id),
        prompt,
        &form.message,
        user.principal(),
    )
    .await;
    queued_change(&state, &task, result, Some("message-saved")).await
}

/// `DELETE /tasks/{key}/messages/{id}`: removes a queued message that the agent has not received
/// yet.
pub(crate) async fn message_remove(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: Section,
    Path((key, id)): Path<(String, String)>,
) -> Response {
    let (task, prompt) = match queued_target(&state, section, &key, &id).await {
        Ok(target) => target,
        Err(response) => return *response,
    };
    let result = df_db::remove_queued_message(
        &state.pool,
        TaskId::from_uuid(task.id),
        prompt,
        user.principal(),
    )
    .await;
    queued_change(&state, &task, result, None).await
}

/// The task and prompt of a request; the error is the response to send.
async fn queued_target(
    state: &WebState,
    section: Section,
    key: &str,
    id: &str,
) -> Result<(TaskDetail, PromptId), Box<Response>> {
    let task = content_task_by_key(state, section, key).await?;
    let prompt = id
        .parse::<PromptId>()
        .map_err(|_invalid_id| Box::new(not_found("The message")))?;
    Ok((task, prompt))
}

/// Answers a successful edit or removal without a body (the stream re-renders the stack), a
/// failed one with the stack and the error: 409 when the agent has the message already, 422 for
/// an empty text.
async fn queued_change(
    state: &WebState,
    task: &TaskDetail,
    result: Result<(), df_db::DbError>,
    saved: Option<&'static str>,
) -> Response {
    let (status, error) = match result {
        Ok(()) => return stream_renders_stack(saved),
        Err(df_db::DbError::Conflict(_)) => (
            StatusCode::CONFLICT,
            "The agent has already received this message.",
        ),
        Err(df_db::DbError::InvalidData(_)) => {
            (StatusCode::UNPROCESSABLE_ENTITY, "Write a message first.")
        }
        Err(e) => return internal_error(&e),
    };
    match stack(state, task, Some(error)).await {
        Ok(body) => (status, body).into_response(),
        Err(response) => *response,
    }
}

/// The answer to a successful queue change. The event stream is the only writer of `#pending`
/// on success: it renders the stack after the change's notification, and a response that
/// arrived after a newer stream update would otherwise put back a stale stack that the stream,
/// which only sends changed regions, never corrects.
fn stream_renders_stack(trigger: Option<&'static str>) -> Response {
    let mut response = StatusCode::OK.into_response();
    response
        .headers_mut()
        .insert("HX-Reswap", HeaderValue::from_static("none"));
    match trigger {
        Some(name) => with_header(response, name),
        None => response,
    }
}

/// The queued stack of a task as it is now.
async fn stack(
    state: &WebState,
    task: &TaskDetail,
    error: Option<&str>,
) -> Result<Markup, Box<Response>> {
    let pending = df_db::list_undelivered_messages(&state.pool, TaskId::from_uuid(task.id))
        .await
        .map_err(|e| Box::new(internal_error(&e)))?;
    Ok(pending_region(
        &task.key,
        &task.persona_display_name,
        task.status,
        &pending,
        state.show_hidden_blocks,
        error,
    ))
}

fn with_header(mut response: Response, trigger: &'static str) -> Response {
    response
        .headers_mut()
        .insert("HX-Trigger", HeaderValue::from_static(trigger));
    response
}

#[cfg(test)]
mod tests;
