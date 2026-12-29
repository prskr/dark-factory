//! Server-sent events for the task list and the task detail page (design D4).
//!
//! Each message is a bundle of `<hx-partial>` elements that htmx 4 swaps into the page. Transcript
//! messages carry the highest item revision they contain, as `r<revision>`; on reconnect the client
//! sends it as `Last-Event-ID` (the spike in `README.md` shows htmx 4 does), and the first connect
//! of a page passes the revision it was rendered with as `?after=`. A cursor without the `r` (a
//! page from before the items) gets the whole transcript once.
//!
//! Streams end when the session's token is due for refresh: the reconnect passes the auth
//! middleware again, so a removed role or an ended session also ends live updates.

use std::collections::HashMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use df_core::{RequestId, TaskId, TaskKind};
use df_db::Notification;
use df_db::notify::TranscriptDelta;
use df_db::requests::TaskRef;
use df_db::task_views::{ToolCallContent, TranscriptItem};
use df_proto::transcript::v1::item;
use futures::StreamExt;
use maud::{Markup, html};
use serde::Deserialize;
use tokio::sync::broadcast;

use crate::WebState;
use crate::artifacts::details_heading;
use crate::auth::CurrentUser;
use crate::htmx::{Region, partial};
use crate::task_pages::{
    CancelNote, ListQuery, ResumeNote, composer_action, dependencies_region, details_region,
    head_region, interruptible, load_detail, load_list, pending_region, runs_region,
    subtasks_panel, task_rows,
};
use crate::transcript::{
    Change, Delta, Folder, Item, ItemKind, Panel, render_group, render_group_head, render_item,
    render_transcript,
};

/// Chunks of one message that arrive within this window are sent as one update.
const COALESCE: Duration = Duration::from_millis(150);
/// Safety net against lost notifications.
const POLL: Duration = Duration::from_secs(5);
/// Settling time before the task list is re-rendered after a change.
const LIST_DEBOUNCE: Duration = Duration::from_millis(200);
pub(crate) const BATCH: i64 = 500;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct AfterQuery {
    after: Option<String>,
}

/// Where the transcript of a connection starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// The page has every item up to this revision.
    Revision(i64),
    /// The cursor is not a revision (a page from before the transcript items): the page gets the
    /// whole transcript once.
    Legacy,
}

impl Start {
    /// `r<revision>` is a revision, no cursor starts from 0, anything else is [`Self::Legacy`].
    fn parse(cursor: Option<&str>) -> Self {
        match cursor.map(str::trim).filter(|c| !c.is_empty()) {
            None => Self::Revision(0),
            Some(cursor) => cursor
                .strip_prefix('r')
                .and_then(|revision| revision.parse::<i64>().ok())
                .map_or(Self::Legacy, |revision| Self::Revision(revision.max(0))),
        }
    }
}

/// `GET /tasks/{key}/events` and `GET /chats/{key}/events`: the transcript and the regions of the
/// page of a task or chat.
pub(crate) async fn task_events(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    section: crate::task_pages::Section,
    Path(key): Path<String>,
    headers: HeaderMap,
    Query(query): Query<AfterQuery>,
) -> Response {
    let task = match crate::task_pages::content_task_by_key(&state, section, &key).await {
        Ok(task) => task,
        Err(response) => return *response,
    };
    let cursor = last_event_id(&headers).or(query.after);
    let start = Start::parse(cursor.as_deref());
    let folder = Folder::new(crate::task_pages::persona_label(&task))
        .with_hidden_blocks(state.show_hidden_blocks);
    let task_id = TaskId::from_uuid(task.id);
    let stream = DetailStream {
        task_id,
        kind: section.kind,
        task: TaskRef {
            key: task.key.clone(),
            title: task.title.clone(),
        },
        // The path of the task or chat, for the load button of a tool call row (design D2).
        item_path: crate::layout::item_path(&task.key),
        requests: HashMap::new(),
        check_requests: true,
        rx: state.notifier.subscribe(),
        deltas: state.notifier.subscribe_deltas(),
        state,
        start,
        loaded: false,
        cursor: 0,
        folder,
        pending_deltas: Vec::new(),
        reread: Vec::new(),
        check_regions: true,
        regions: Vec::new(),
        settle: None,
    };
    let events = futures::stream::unfold(stream, |mut s| async move {
        let event = s.next_event().await?;
        Some((Ok::<_, Infallible>(event), s))
    });
    Sse::new(events.take_until(tokio::time::sleep(user.until_refresh())))
        .keep_alive(KeepAlive::default())
        .into_response()
}

struct DetailStream {
    state: WebState,
    task_id: TaskId,
    /// A chat's page has other regions than a task's.
    kind: TaskKind,
    task: TaskRef,
    /// The path of the task or chat, for the load button of a tool call row (design D2).
    item_path: String,
    /// Last sent markup of every request card of the task; absent until the connection sent it.
    requests: HashMap<RequestId, String>,
    /// Re-render the request cards at the next opportunity.
    check_requests: bool,
    rx: broadcast::Receiver<Notification>,
    /// Live text of streaming items (design D6), from its own listener.
    deltas: broadcast::Receiver<TranscriptDelta>,
    /// What the client has: items up to this revision are folded silently.
    start: Start,
    /// The items were read once (design D5); from then on they are read by revision.
    loaded: bool,
    /// Newest revision read.
    cursor: i64,
    folder: Folder,
    /// Deltas received for this task, applied at the next step.
    pending_deltas: Vec<TranscriptDelta>,
    /// Items to read again: a delta was missed or the receiver lagged.
    reread: Vec<i64>,
    /// Re-render the regions at the next opportunity.
    check_regions: bool,
    /// Last sent markup of every region of [`Self::rendered_regions`], in its order.
    regions: Vec<String>,
    /// Pause before the next read to coalesce chunks.
    settle: Option<Duration>,
}

impl DetailStream {
    /// The next message; `None` ends the stream.
    async fn next_event(&mut self) -> Option<Event> {
        loop {
            if let Some(pause) = self.settle.take() {
                tokio::time::sleep(pause).await;
            }
            match self.step().await {
                Ok(Some(event)) => return Some(event),
                Ok(None) => {
                    if !self.wait_for_change().await {
                        return None;
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, task = %self.task_id, "task event stream failed");
                    return None;
                }
            }
        }
    }

    /// Reads new items, live text and regions; `Some` if there is something to send.
    async fn step(&mut self) -> Result<Option<Event>, df_db::DbError> {
        let mut touched: Vec<Change> = Vec::new();
        let mut streamed = false;
        let mut full = false;
        let mut whole = None;
        if self.loaded {
            let items = df_db::task_views::transcript_items_after_revision(
                &self.state.pool,
                self.task_id,
                self.cursor,
                BATCH,
            )
            .await?;
            full = i64::try_from(items.len()).is_ok_and(|n| n >= BATCH);
            for item in &items {
                self.cursor = self.cursor.max(item.revision);
                let changes = self.folder.apply(item);
                self.note(item, changes, &mut touched, &mut streamed);
            }
        } else {
            self.loaded = true;
            self.load(&mut touched, &mut streamed).await?;
            if self.start == Start::Legacy {
                whole = Some(partial(
                    Region::Transcript.selector(),
                    "outerMorph",
                    render_transcript(self.folder.items(), &[], &self.item_path),
                ));
            }
        }
        self.apply_deltas(&mut touched, &mut streamed).await?;
        let mut partials = match whole {
            Some(whole) => {
                touched.clear();
                vec![whole]
            }
            None => self.transcript_partials(&touched),
        };
        if self.check_regions {
            self.check_regions = false;
            partials.extend(self.changed_regions().await?);
        }
        // Cards are placed among the items, so wait until the fold has caught up.
        if self.check_requests && !full {
            self.check_requests = false;
            partials.extend(self.changed_requests().await?);
        }
        if partials.is_empty() {
            return if full {
                Box::pin(self.step()).await
            } else {
                Ok(None)
            };
        }
        if streamed {
            self.settle = Some(COALESCE);
        }
        let mut event = Event::default().data(html! { @for p in &partials { (p) } }.into_string());
        if !touched.is_empty() || self.start == Start::Legacy {
            // The cursor of a connection that sent the whole transcript is a revision from now on.
            self.start = Start::Revision(self.cursor);
            event = event.id(format!("r{}", self.cursor));
        }
        Ok(Some(event))
    }

    /// Reads the items once, when the connection starts (design D5): the whole transcript, in
    /// pieces, then what changed while it was read. The folder knows every item afterwards; the
    /// ones the client lacks or has outdated are touched. The read leaves the content of the
    /// tool calls up to the client's revision out: the client has those rows, and a row new
    /// since then renders without its content. What changed while the items were read keeps
    /// its content, and so do the live changes afterwards.
    async fn load(
        &mut self,
        touched: &mut Vec<Change>,
        streamed: &mut bool,
    ) -> Result<(), df_db::DbError> {
        let pool = self.state.pool.clone();
        let content = match self.start {
            Start::Revision(after) => ToolCallContent::LeftOutUpTo(after),
            Start::Legacy => ToolCallContent::LeftOut,
        };
        // The indices of the visible items the page has: the non-divider changes of the items
        // created at or before its cursor, collected before `since_start` filters them.
        let mut seen = Vec::new();
        df_db::task_views::read_transcript(&pool, self.task_id, BATCH, content, |item| {
            let changes = self.folder.apply(item);
            if let Start::Revision(after) = self.start
                && item.created_revision <= after
            {
                seen.extend(
                    changes
                        .iter()
                        .filter(|change| !is_run_start(self.folder.items(), change.index))
                        .map(|change| change.index),
                );
            }
            let changes = self.since_start(item, changes);
            self.note(item, changes, touched, streamed);
        })
        .await?;
        // A run divider goes with the first visible item of its run. A page that already has a
        // visible item of the run has the divider, so a reconnect does not append it again: drop
        // every added divider whose run (the items after it up to the next divider) has one.
        if matches!(self.start, Start::Revision(_)) {
            let items = self.folder.items();
            touched.retain(|change| {
                let Some(item) = items.get(change.index) else {
                    return true;
                };
                if !change.added || !matches!(item.kind, ItemKind::RunStart { .. }) {
                    return true;
                }
                !items
                    .get(change.index + 1..)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                    .take_while(|(_, item)| !matches!(item.kind, ItemKind::RunStart { .. }))
                    .any(|(offset, _)| seen.contains(&(change.index + 1 + offset)))
            });
        }
        self.cursor = self.folder.last_revision();
        Ok(())
    }

    /// The changes of `item` the client lacks, judged by the revision it has: an item it has not
    /// seen is appended, one it has seen and that changed since is morphed, one it has up to date
    /// is not sent. A run divider goes with the first item of its run.
    fn since_start(&self, item: &TranscriptItem, changes: Vec<Change>) -> Vec<Change> {
        let Start::Revision(after) = self.start else {
            return Vec::new();
        };
        if item.revision <= after {
            return Vec::new();
        }
        let new = item.created_revision > after;
        changes
            .into_iter()
            .filter_map(|change| {
                if is_run_start(self.folder.items(), change.index) {
                    new.then_some(change)
                } else {
                    Some(Change {
                        added: new,
                        ..change
                    })
                }
            })
            .collect()
    }

    /// Applies the live text of the streaming items; a delta that skips text reads the item
    /// again (design D6).
    async fn apply_deltas(
        &mut self,
        touched: &mut Vec<Change>,
        streamed: &mut bool,
    ) -> Result<(), df_db::DbError> {
        for delta in std::mem::take(&mut self.pending_deltas) {
            match self
                .folder
                .apply_delta(delta.item_id, delta.offset, &delta.delta)
            {
                Delta::Applied(change) => {
                    *streamed = true;
                    push_touched(touched, change);
                }
                Delta::Ignored => {}
                Delta::Missed => self.reread.push(delta.item_id),
            }
        }
        for id in std::mem::take(&mut self.reread) {
            if let Some(item) =
                df_db::task_views::transcript_item(&self.state.pool, self.task_id, id).await?
            {
                let changes = self.folder.apply(&item);
                self.note(&item, changes, touched, streamed);
            }
        }
        Ok(())
    }

    /// Records what an applied item means for the page: its changes, whether text streams, which
    /// regions to check again.
    fn note(
        &mut self,
        item: &TranscriptItem,
        changes: Vec<Change>,
        touched: &mut Vec<Change>,
        streamed: &mut bool,
    ) {
        // The run's token usage changes with a turn end, which adds no transcript item.
        if matches!(
            item.item.as_ref().and_then(|i| i.kind.as_ref()),
            Some(item::Kind::TurnEnded(_))
        ) {
            self.check_regions = true;
        }
        for change in changes {
            push_touched(touched, change);
            match self.folder.items().get(change.index).map(|item| &item.kind) {
                Some(ItemKind::Agent {
                    complete: false, ..
                }) => *streamed = true,
                Some(ItemKind::User { .. }) => self.check_regions = true,
                _ => {}
            }
        }
    }

    /// The partials for the touched items (design D3). An item outside a tool call group is
    /// appended to the transcript or morphed. The first call of a streak appends the whole group.
    /// A later call goes `beforeend` into the items of its group and a changed member is morphed,
    /// and the head of every touched group is replaced once. The wrapper of a group is never
    /// morphed, so its open state survives. A new row arrives without its content (the button
    /// that loads it), a changed row with it (design D3 of `lazy-tool-call-content`).
    fn transcript_partials(&self, touched: &[Change]) -> Vec<Markup> {
        let items = self.folder.items();
        let mut partials = Vec::new();
        let mut created: Vec<&str> = Vec::new();
        let mut dirty: Vec<(&str, usize)> = Vec::new();
        for change in touched {
            let Some(item) = items.get(change.index) else {
                continue;
            };
            let Some(group) = item.group.as_deref() else {
                partials.push(item_partial(
                    item,
                    change.added,
                    Region::Transcript.selector(),
                    &self.item_path,
                ));
                continue;
            };
            if created.contains(&group) {
                continue;
            }
            let members = self.folder.group_members(change.index);
            if change.added && members.first().is_some_and(|m| m.dom_id == item.dom_id) {
                created.push(group);
                partials.push(partial(
                    Region::Transcript.selector(),
                    "beforeend",
                    render_group(members, &self.item_path),
                ));
                continue;
            }
            partials.push(item_partial(
                item,
                change.added,
                &format!("#{group}-items"),
                &self.item_path,
            ));
            if !dirty.iter().any(|(g, _)| *g == group) {
                dirty.push((group, change.index));
            }
        }
        for (group, index) in dirty {
            if !created.contains(&group) {
                let head = render_group_head(self.folder.group_members(index));
                partials.push(partial(&format!("#{group}-head"), "outerMorph", &head));
            }
        }
        partials
    }

    async fn changed_regions(&mut self) -> Result<Vec<Markup>, df_db::DbError> {
        let Some(task) = df_db::task_views::get_task_detail(&self.state.pool, self.task_id).await?
        else {
            return Ok(Vec::new());
        };
        // The cards show the title of the task: a rename sends them again (an upsert keeps drafts).
        if task.title != self.task.title {
            self.task.title.clone_from(&task.title);
            self.check_requests = true;
        }
        let mut data = load_detail(&self.state, task).await?;
        let artifacts = df_db::artifacts::list_artifacts(&self.state.pool, self.task_id)
            .await?
            .len();
        // A message the transcript already shows is delivered, whether or not `delivered_at` is
        // committed yet.
        data.pending.retain(|m| {
            let id = m.id.to_string();
            !self.folder.items().iter().any(
                |item| matches!(&item.kind, ItemKind::User { prompt_id, .. } if *prompt_id == id),
            )
        });
        let rendered = self.rendered_regions(&data, artifacts).await?;
        self.regions.resize(rendered.len(), String::new());
        let mut changed = Vec::new();
        for (slot, (id, markup)) in self.regions.iter_mut().zip(rendered) {
            let html = markup.0;
            if *slot != html {
                changed.push(partial(
                    id.selector(),
                    "outerMorph",
                    maud::PreEscaped(html.clone()),
                ));
                *slot = html;
            }
        }
        Ok(changed)
    }

    /// The regions of the page as they are now, with their target: head, details,
    /// dependencies, runs, pending list, composer action, the details heading (tabs) and the
    /// Subtasks tab of a task; of a chat the same without dependencies, and with the overview.
    async fn rendered_regions(
        &self,
        data: &crate::task_pages::DetailData,
        artifacts: usize,
    ) -> Result<Vec<(Region, Markup)>, df_db::DbError> {
        let task = &data.task;
        let runs = runs_region(
            &task.key,
            &data.runs,
            task.persona_model.as_deref(),
            &data.minion,
            task.deleted,
        );
        let pending = pending_region(
            &task.key,
            &task.persona_display_name,
            task.status,
            &data.pending,
            self.state.show_hidden_blocks,
            None,
        );
        let composer = composer_action(&task.key, interruptible(&data.runs));
        let subtasks = subtasks_panel(&data.subtasks);
        if self.kind == TaskKind::Chat {
            let base = df_db::base_branch(&self.state.pool, self.task_id).await?;
            return Ok(vec![
                (Region::ChatHead, crate::chat_pages::head_region(task)),
                (
                    Region::ChatOverview,
                    crate::chat_pages::overview_region(task, &base, None, data.minion_on),
                ),
                (Region::Runs, runs),
                (Region::Pending, pending),
                (Region::ComposerAction, composer),
                (
                    Region::WsDetailsHeading,
                    crate::artifacts::chat_details_heading(&data.subtasks, artifacts, false),
                ),
                (Region::PanelSubtasks, subtasks),
            ]);
        }
        Ok(vec![
            (
                Region::TaskHead,
                head_region(
                    task,
                    None,
                    data.minion_on,
                    &crate::task_pages::menu::TaskMenu {
                        active_run: crate::task_pages::menu::active_run(&data.runs),
                        subtasks: data.deletion_subtree.clone(),
                        blocker: data.blocker.clone(),
                    },
                ),
            ),
            (
                Region::TaskDetails,
                details_region(
                    task,
                    &CancelNote::new(&data.runs, &data.pending),
                    &ResumeNote::new(task, &data.runs, self.state.max_auto_resumes)
                        .with_image_wait(data.image_wait.clone()),
                    None,
                    Some(&data.retention),
                ),
            ),
            (
                Region::Dependencies,
                dependencies_region(&data.dependencies, task.status),
            ),
            (Region::Runs, runs),
            (Region::Pending, pending),
            (Region::ComposerAction, composer),
            (
                Region::WsDetailsHeading,
                details_heading(&data.subtasks, artifacts, false),
            ),
            (Region::PanelSubtasks, subtasks),
        ])
    }

    /// The request cards that changed. The first send of a card by this connection removes the
    /// card (the page may show it already) and inserts it by time, as `render_transcript` does:
    /// before the first item it goes before (`Folder::card_anchor`; after the group for a card
    /// inside a tool call group), else at the end. That is idempotent, so a reconnect
    /// or a card the page raced with cannot duplicate or misplace it. It runs once the fold has
    /// caught up with the transcript (events up to `start` are folded silently), so every
    /// neighbour is known. Later changes morph the card in place.
    async fn changed_requests(&mut self) -> Result<Vec<Markup>, df_db::DbError> {
        let cards = crate::requests::task_cards(&self.state, self.task_id, &self.task).await?;
        let mut changed = Vec::new();
        for card in &cards {
            let markup = crate::components::request_card::request_card(card, None);
            let html = markup.0.clone();
            if self.requests.insert(card.row.id, html.clone()).as_ref() == Some(&html) {
                continue;
            }
            // An upsert for the first send too: the page may show the card already, and a draft
            // in its form stays (`requestCards.ts`).
            let anchor = self.folder.card_anchor(card.row.created_at);
            changed.push(crate::requests::upsert_partial(
                &markup,
                anchor.as_deref(),
                Region::Transcript.selector(),
            ));
        }
        Ok(changed)
    }

    /// Waits for a notification about this task, the poll interval, or a lost connection.
    /// Returns `false` if the notifier is gone.
    async fn wait_for_change(&mut self) -> bool {
        loop {
            let received = tokio::select! {
                () = tokio::time::sleep(POLL) => None,
                note = self.rx.recv() => Some(note),
                delta = self.deltas.recv() => {
                    match delta {
                        Ok(delta) if delta.task_id == self.task_id => {
                            self.pending_deltas.push(delta);
                            return true;
                        }
                        Ok(_) => {}
                        // Live text was missed: the streaming items are read again.
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            self.reread.extend(self.folder.streaming_item_ids());
                            return true;
                        }
                        Err(broadcast::error::RecvError::Closed) => return false,
                    }
                    continue;
                }
            };
            match received {
                None => {
                    // Safety net: a lost task notification must not leave the regions stale.
                    self.check_regions = true;
                    self.check_requests = true;
                    return true;
                }
                Some(Ok(notification)) => match notification {
                    Notification::TranscriptItem { task_id, .. } if task_id == self.task_id => {
                        return true;
                    }
                    Notification::TaskChanged { task_id }
                    | Notification::RunChanged { task_id, .. }
                    | Notification::TaskMessageQueued { task_id }
                    | Notification::TaskMessageChanged { task_id }
                        if task_id == self.task_id =>
                    {
                        self.check_regions = true;
                        return true;
                    }
                    Notification::RequestChanged { task_id, .. } if task_id == self.task_id => {
                        self.check_requests = true;
                        return true;
                    }
                    // A build that ends releases or keeps the tasks that wait for the image.
                    Notification::ImageBuildChanged { .. } => {
                        self.check_regions = true;
                        return true;
                    }
                    Notification::Reconnected => {
                        self.check_regions = true;
                        self.check_requests = true;
                        return true;
                    }
                    _ => {}
                },
                Some(Err(broadcast::error::RecvError::Lagged(_))) => {
                    self.check_regions = true;
                    self.check_requests = true;
                    return true;
                }
                Some(Err(broadcast::error::RecvError::Closed)) => return false,
            }
        }
    }
}

/// Whether the folder item at `index` is a run divider.
fn is_run_start(items: &[Item], index: usize) -> bool {
    matches!(
        items.get(index).map(|item| &item.kind),
        Some(ItemKind::RunStart { .. })
    )
}

/// Adds `change` to the touched items; an item added in this batch stays added, now with its
/// latest content.
fn push_touched(touched: &mut Vec<Change>, change: Change) {
    if !touched.iter().any(|t| t.index == change.index) {
        touched.push(change);
    }
}

/// `GET /tasks/events?status=..&project=..`: re-renders the rows of the filtered list when a task
/// changes, so a task that no longer matches the filter leaves it.
pub(crate) async fn task_list_events(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Query(query): Query<ListQuery>,
) -> Response {
    let filters = query.filters();
    list_events(
        state,
        &user,
        Region::TaskRows.selector(),
        |n| {
            matches!(
                n,
                Notification::TaskChanged { .. } | Notification::Reconnected
            )
        },
        move |state| {
            let filters = filters.clone();
            async move {
                let list = load_list(&state.pool, &filters)
                    .await
                    .inspect_err(|error| tracing::warn!(%error, "task list stream failed"))
                    .ok()?;
                Some(task_rows(&list, None, &filters).into_string())
            }
        },
    )
}

/// An SSE stream of a list: `render` makes the markup of the list on connect and after every
/// notification `relevant` accepts (a burst settles first), and the stream sends it as a morph of
/// `target` when it changed. `render` returns `None` to end the stream.
fn list_events<R, Fut>(
    state: WebState,
    user: &CurrentUser,
    target: &'static str,
    relevant: fn(&Notification) -> bool,
    render: R,
) -> Response
where
    R: Fn(WebState) -> Fut + Send + 'static,
    Fut: Future<Output = Option<String>> + Send,
{
    struct ListStream<R> {
        state: WebState,
        rx: broadcast::Receiver<Notification>,
        render: R,
        last: String,
        first: bool,
    }
    let stream = ListStream {
        rx: state.notifier.subscribe(),
        state,
        render,
        last: String::new(),
        first: true,
    };
    let events = futures::stream::unfold(stream, move |mut s| async move {
        loop {
            if !std::mem::take(&mut s.first) {
                // Wait for a change, then let a burst of changes settle.
                match tokio::time::timeout(POLL, s.rx.recv()).await {
                    Ok(Err(broadcast::error::RecvError::Closed)) => return None,
                    Ok(Ok(notification)) if relevant(&notification) => {
                        tokio::time::sleep(LIST_DEBOUNCE).await;
                    }
                    Ok(Ok(_)) => continue,
                    Ok(Err(broadcast::error::RecvError::Lagged(_))) | Err(_) => {}
                }
            }
            let html = (s.render)(s.state.clone()).await?;
            if html != s.last {
                let body =
                    partial(target, "outerMorph", maud::PreEscaped(html.clone())).into_string();
                s.last = html;
                return Some((Ok::<_, Infallible>(Event::default().data(body)), s));
            }
        }
    });
    Sse::new(events.take_until(tokio::time::sleep(user.until_refresh())))
        .keep_alive(KeepAlive::default())
        .into_response()
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ProjectQuery {
    project: Option<String>,
}

/// `GET /chats/events?project=KEY`: re-renders the chat list of the project when a chat changes,
/// so a new reply, a status or a request that needs you reorders it.
pub(crate) async fn chat_list_events(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Query(query): Query<ProjectQuery>,
) -> Response {
    let project = query.project.unwrap_or_default();
    list_events(
        state,
        &user,
        Region::ChatRows.selector(),
        |n| {
            matches!(
                n,
                Notification::TaskChanged { .. }
                    | Notification::RequestChanged { .. }
                    | Notification::TranscriptItem { .. }
                    | Notification::Reconnected
            )
        },
        move |state| {
            let project = project.clone();
            async move {
                let (projects, chats) = tokio::try_join!(
                    df_db::chat_views::list_chat_projects(&state.pool),
                    df_db::chat_views::list_chats(
                        &state.pool,
                        &project,
                        df_db::chat_views::ChatFilter::Active,
                        None,
                    )
                )
                .inspect_err(|error| tracing::warn!(%error, "chat list stream failed"))
                .ok()?;
                let project = projects.iter().find(|p| p.key == project)?;
                Some(crate::chat_pages::chat_rows(&chats, project, None).into_string())
            }
        },
    )
}

/// The partial of one item: a new item goes `beforeend` into `container`, a changed one replaces
/// itself in place. A new tool call row arrives without its content (the button that loads it
/// from `item_path`), a changed one with its new content (design D3 of
/// `lazy-tool-call-content`).
fn item_partial(item: &Item, added: bool, container: &str, item_path: &str) -> Markup {
    let panel = if added {
        Panel::Load(item_path)
    } else {
        Panel::Content
    };
    let rendered = render_item(item, panel);
    if added {
        partial(container, "beforeend", &rendered)
    } else {
        partial(&format!("#{}", item.dom_id), "outerMorph", &rendered)
    }
}

fn last_event_id(headers: &HeaderMap) -> Option<String> {
    Some(
        headers
            .get("last-event-id")?
            .to_str()
            .ok()?
            .trim()
            .to_owned(),
    )
}

#[cfg(test)]
mod tests;
