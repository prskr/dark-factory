//! Agent requests in the UI: the `/requests` inbox, request cards (shared with the task
//! timeline), decisions and the live pending count (`specs/request-inbox/spec.md`).
//!
//! Everything an agent wrote (question text, reasons, payload values) is untrusted: it is
//! escaped, Markdown renders without raw HTML.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Form, Router};
use df_core::{RequestId, TaskId};
use df_db::Notification;
use df_db::network_access::deny_always as deny_host_always;
use df_db::requests::{Decision, DecisionInput, RequestError, RequestRow, Scope, TaskRef};
use futures::StreamExt;
use maud::{Markup, html};
use serde::Deserialize;
use tokio::sync::broadcast;

use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::request_card::{
    CardData, Rejection, Submitted, card_id, request_card, request_card_with,
};
use crate::components::shell::count_badge;
use crate::components::{EmptyPanel, EmptySize, page_header};
use crate::htmx::partial;
use crate::layout::{Nav, Shell, layout};
use crate::responses::{internal_error, not_found};

/// Safety net against lost notifications.
const POLL: Duration = Duration::from_secs(5);
/// Settling time before the page is re-rendered after a change.
const DEBOUNCE: Duration = Duration::from_millis(100);

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/requests", get(inbox))
        .route("/requests/events", get(events))
        .route("/requests/{id}/answer", post(answer))
        .route("/requests/{id}/approve", post(approve))
        .route("/requests/{id}/deny", post(deny))
        .route("/requests/{id}/deny-always", post(deny_always))
}

/// Cards of the requests of a task (the timeline).
pub(crate) async fn task_cards(
    state: &WebState,
    task_id: TaskId,
    task: &TaskRef,
) -> Result<Vec<CardData>, df_db::DbError> {
    Ok(df_db::requests::list_for_task(&state.pool, task_id)
        .await?
        .into_iter()
        .map(|row| CardData::new(&state.approval_types, row, task.clone()))
        .collect())
}

/// The pending requests, or the empty state.
pub(crate) fn request_list(cards: &[CardData]) -> Markup {
    html! {
        div id="request-list" class="mx-auto max-w-3xl space-y-3" {
            @if cards.is_empty() { (empty_state()) }
            @for card in cards { (request_card(card, None)) }
        }
    }
}

/// What the inbox list shows while nothing is pending; `requestCards.ts` removes it when a card
/// arrives.
fn empty_state() -> Markup {
    html! {
        div data-empty-state { (EmptyPanel {
            size: EmptySize::Page,
            icon: None,
            title: "Nothing waits for you",
            text: "Questions and approval requests of the agents show up here.",
            phone_hint: None,
            action: html! {},
        }.render()) }
    }
}

async fn pending_cards(state: &WebState) -> Result<Vec<CardData>, df_db::DbError> {
    Ok(df_db::requests::list_pending(&state.pool)
        .await?
        .into_iter()
        .map(|(row, task)| CardData::new(&state.approval_types, row, task))
        .collect())
}

async fn inbox(State(state): State<WebState>, shell: Shell) -> Response {
    let cards = match pending_cards(&state).await {
        Ok(cards) => cards,
        Err(e) => return internal_error(&e),
    };
    layout(
        "Requests",
        Nav::Requests,
        &shell,
        html! {
            (page_header("Requests", None, html! {}))
            (updates_sink())
            (request_list(&cards))
        },
    )
    .into_response()
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ApproveForm {
    scope: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DenyForm {
    comment: String,
}

#[derive(Debug, Default, Deserialize)]
struct EventsQuery {
    /// Also stream the list of the inbox page.
    list: Option<String>,
}

async fn answer(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(id): Path<String>,
    // `selected` repeats: only a list of pairs reads it.
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    let Ok(request_id) = id.parse::<RequestId>() else {
        return not_found("The request");
    };
    let row = match df_db::requests::get_request(&state.pool, request_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return not_found("The request"),
        Err(e) => return internal_error(&e),
    };
    let submitted = Submitted::from_form(&pairs);
    let answer = submitted.answer(row.question().kind);
    let result = df_db::requests::decide(DecisionInput {
        pool: &state.pool,
        types: &state.approval_types,
        request_id,
        decider: &user.principal(),
        roles: &user.roles,
        decision: Decision::Answer(answer),
        addressee: None,
    })
    .await;
    let rejection = match &result {
        Err(RequestError::InvalidAnswer(error)) => Some(Rejection {
            submitted,
            error: error.clone(),
        }),
        _ => None,
    };
    respond(&state, request_id, result, rejection.as_ref()).await
}

async fn approve(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(id): Path<String>,
    Form(form): Form<ApproveForm>,
) -> Response {
    let scope = form.scope.parse::<Scope>().map(Decision::Approve);
    decide(state.0, user.0, &id, scope).await
}

async fn deny(
    state: State<WebState>,
    user: Extension<CurrentUser>,
    Path(id): Path<String>,
    Form(form): Form<DenyForm>,
) -> Response {
    let comment = Some(form.comment).filter(|c| !c.trim().is_empty());
    decide(state.0, user.0, &id, Ok(Decision::Deny(comment))).await
}

/// "Deny always": denies a `network-access` request and creates a deny rule for its exact host.
async fn deny_always(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Form(form): Form<DenyForm>,
) -> Response {
    let Ok(request_id) = id.parse::<RequestId>() else {
        return not_found("The request");
    };
    let comment = Some(form.comment.as_str()).filter(|c| !c.trim().is_empty());
    let result = deny_host_always(
        &state.pool,
        request_id,
        &user.principal(),
        &user.roles,
        comment,
    )
    .await;
    respond(&state, request_id, result, None).await
}

/// Stores the decision and answers with the card as it is now. A failed decision answers with
/// the card and the reason (htmx swaps 409 and 422 too).
async fn decide(
    state: WebState,
    user: CurrentUser,
    id: &str,
    decision: Result<Decision, RequestError>,
) -> Response {
    let Ok(request_id) = id.parse::<RequestId>() else {
        return not_found("The request");
    };
    let result = match decision {
        Ok(decision) => {
            df_db::requests::decide(DecisionInput {
                pool: &state.pool,
                types: &state.approval_types,
                request_id,
                decider: &user.principal(),
                roles: &user.roles,
                decision,
                addressee: None,
            })
            .await
        }
        Err(e) => Err(e),
    };
    respond(&state, request_id, result, None).await
}

/// The card after a decision attempt. A failed one answers with the card and the reason; a
/// refused answer shows `rejection` under its input instead of the card-wide line.
async fn respond(
    state: &WebState,
    request_id: RequestId,
    result: Result<RequestRow, RequestError>,
    rejection: Option<&Rejection>,
) -> Response {
    let (status, error) = match &result {
        Ok(_) => (StatusCode::OK, None),
        Err(RequestError::InvalidAnswer(_)) if rejection.is_some() => {
            (StatusCode::UNPROCESSABLE_ENTITY, None)
        }
        Err(RequestError::NotFound) => return not_found("The request"),
        Err(RequestError::AlreadyDecided) => (
            StatusCode::CONFLICT,
            Some(RequestError::AlreadyDecided.to_string()),
        ),
        Err(
            e @ (RequestError::Invalid(_)
            | RequestError::ScopeNotOffered(_)
            | RequestError::ApplyFailed(_)
            | RequestError::UnknownType(_)
            | RequestError::Refused(_)
            | RequestError::InvalidAnswer(_)
            | RequestError::NoParent
            | RequestError::NotAddressed
            | RequestError::TooManyPending),
        ) => (StatusCode::UNPROCESSABLE_ENTITY, Some(e.to_string())),
        Err(RequestError::Db(e)) => return internal_error(e),
    };
    let row = match result {
        Ok(row) => row,
        Err(_) => match df_db::requests::get_request(&state.pool, request_id).await {
            Ok(Some(row)) => row,
            Ok(None) => return not_found("The request"),
            Err(e) => return internal_error(&e),
        },
    };
    let task = match df_db::get_task(&state.pool, row.task_id).await {
        Ok(Some(task)) => task,
        Ok(None) => return not_found("The task"),
        Err(e) => return internal_error(&e),
    };
    let task = TaskRef {
        key: task.key.to_string(),
        title: task.title,
    };
    let card = CardData::new(&state.approval_types, row, task);
    (
        status,
        request_card_with(&card, error.as_deref(), rejection),
    )
        .into_response()
}

/// `GET /requests/events`: the pending count of the navigation, and with `?list=1` the inbox
/// list, whenever a request changes.
async fn events(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Query(query): Query<EventsQuery>,
) -> Response {
    struct Stream {
        state: WebState,
        rx: broadcast::Receiver<Notification>,
        list: bool,
        first: bool,
        last_count: Option<i64>,
        /// The markup of every card sent by this connection.
        sent: BTreeMap<RequestId, String>,
        first_list: bool,
    }
    let stream = Stream {
        rx: state.notifier.subscribe(),
        state,
        list: query.list.is_some(),
        first: true,
        last_count: None,
        sent: BTreeMap::new(),
        first_list: true,
    };
    let events = futures::stream::unfold(stream, |mut s| async move {
        loop {
            if !std::mem::take(&mut s.first) {
                match tokio::time::timeout(POLL, s.rx.recv()).await {
                    Ok(Err(broadcast::error::RecvError::Closed)) => return None,
                    Ok(Ok(Notification::RequestChanged { .. } | Notification::Reconnected)) => {
                        tokio::time::sleep(DEBOUNCE).await;
                    }
                    Ok(Ok(_)) => continue,
                    Ok(Err(broadcast::error::RecvError::Lagged(_))) | Err(_) => {}
                }
            }
            let (cards, count) = match load(&s.state, s.list).await {
                Ok(loaded) => loaded,
                Err(error) => {
                    tracing::warn!(%error, "request event stream failed");
                    return None;
                }
            };
            let mut partials = Vec::new();
            if s.last_count != Some(count) {
                s.last_count = Some(count);
                for id in ["request-count-rail", "request-count-bar"] {
                    partials.push(partial(
                        &format!("#{id}"),
                        "outerMorph",
                        count_badge(id, count),
                    ));
                }
            }
            if s.list {
                partials.extend(list_updates(&mut s.sent, &cards, s.first_list));
                s.first_list = false;
            }
            if !partials.is_empty() {
                let body = html! { @for p in &partials { (p) } }.into_string();
                return Some((Ok::<_, Infallible>(Event::default().data(body)), s));
            }
        }
    });
    Sse::new(events.take_until(tokio::time::sleep(user.until_refresh())))
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn load(state: &WebState, list: bool) -> Result<(Vec<CardData>, i64), df_db::DbError> {
    if list {
        let cards = pending_cards(state).await?;
        let count = i64::try_from(cards.len()).unwrap_or(i64::MAX);
        Ok((cards, count))
    } else {
        Ok((
            Vec::new(),
            df_db::requests::pending_count(&state.pool).await?,
        ))
    }
}

/// The hidden sink the live card updates are appended to; `requestCards.ts` applies them.
pub(crate) fn updates_sink() -> Markup {
    html! { div id="request-updates" hidden x-data="requestCards" {} }
}

/// A card for the sink: replaces the card with its id, else goes before `before` (a DOM id), else
/// to the end of `into`.
pub(crate) fn upsert_partial(card: &Markup, before: Option<&str>, into: &str) -> Markup {
    html! {
        hx-partial hx-target="#request-updates" hx-swap="beforeend" {
            template data-request-card data-before=[before] data-into=(into) { (card) }
        }
    }
}

/// The removal of the card `card_id` for the sink.
fn delete_partial(card_id: &str) -> Markup {
    html! {
        hx-partial hx-target="#request-updates" hx-swap="beforeend" {
            template data-request-delete=(card_id) {}
        }
    }
}

/// The pending cards of the inbox list for the sink: it removes every other card of the list.
fn keep_partial(cards: &[CardData]) -> Markup {
    let ids = cards
        .iter()
        .map(|c| card_id(c.row.id))
        .collect::<Vec<_>>()
        .join(" ");
    html! {
        hx-partial hx-target="#request-updates" hx-swap="beforeend" {
            template data-request-keep=(ids) data-into="#request-list" {}
        }
    }
}

/// What the inbox list needs to match `cards` after `sent` (the cards this connection sent): a
/// delete for each card that left, an upsert for each new or changed card, and the empty state
/// after the last card left. A first send that finds none sends the whole (empty) list. The first
/// send also names the pending cards, so cards decided while the page was offline leave.
/// Unchanged cards send nothing, so a draft in the form of a card is never touched. A card
/// decided on this page ignores its delete and keeps its answer, also beside the empty state.
fn list_updates(
    sent: &mut BTreeMap<RequestId, String>,
    cards: &[CardData],
    first: bool,
) -> Vec<Markup> {
    if cards.is_empty() && first {
        sent.clear();
        return vec![partial("#request-list", "outerMorph", request_list(cards))];
    }
    let mut updates: Vec<Markup> = sent
        .keys()
        .filter(|id| cards.iter().all(|c| c.row.id != **id))
        .map(|id| delete_partial(&card_id(*id)))
        .collect();
    if first {
        // A reconnect: the page may still show cards decided while it was offline.
        updates.push(keep_partial(cards));
    }
    if cards.is_empty() && !sent.is_empty() {
        updates.push(partial("#request-list", "beforeend", empty_state()));
    }
    sent.retain(|id, _| cards.iter().any(|c| c.row.id == *id));
    // Last first: each card's anchor is then on the page or sent before it.
    for (i, card) in cards.iter().enumerate().rev() {
        let markup = request_card(card, None);
        if sent.get(&card.row.id) == Some(&markup.0) {
            continue;
        }
        sent.insert(card.row.id, markup.0.clone());
        let before = cards.get(i + 1).map(|next| card_id(next.row.id));
        updates.push(upsert_partial(&markup, before.as_deref(), "#request-list"));
    }
    updates
}

#[cfg(test)]
mod tests;
