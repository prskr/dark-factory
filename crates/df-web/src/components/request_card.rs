//! The request card (`PenPot`: `Request card`): a question or an approval request of an agent,
//! shared by the `/requests` inbox and the task timeline. The routes, the loading and the live
//! stream stay in the page module `requests`.
//!
//! Everything an agent wrote (question text, reasons, payload values) is untrusted: it is
//! escaped, Markdown renders without raw HTML.

use df_core::RequestId;
use df_db::create_issue::CREATE_ISSUE;
use df_db::network_access::NETWORK_ACCESS;
use df_db::push_checks::{ExceptionFinding, PUSH_CHECK_EXCEPTION, PushCheck, request_findings};
use df_db::requests::{
    ApprovalTypes, RequestKind, RequestRow, RequestState, Scope, TaskLabel, TaskRef,
};
use maud::{Markup, html};

use super::forms::INPUT_CLASS;
use super::short_time;
use super::{ButtonKind, Icon, Tone, action_class, chip, icon, tone_badge};
use crate::markdown;

mod create_issue;
mod question;

pub(crate) use question::{Rejection, Submitted};

/// A request with what its card shows besides the row.
#[derive(Debug, Clone)]
pub(crate) struct CardData {
    pub row: RequestRow,
    pub task: TaskRef,
    /// What an approval offers, narrowest first; empty for questions.
    pub scopes: Vec<Scope>,
    /// What the approval type says the request is about.
    pub summary: String,
}

impl CardData {
    pub(crate) fn new(types: &ApprovalTypes, row: RequestRow, task: TaskRef) -> Self {
        let approval_type = row
            .approval_type
            .as_deref()
            .and_then(|name| types.get(name));
        Self {
            scopes: approval_type.map_or_default(|t| t.scopes().to_vec()),
            summary: approval_type.map_or_default(|t| t.describe(&row)),
            row,
            task,
        }
    }
}

/// The card's DOM id.
pub(crate) fn card_id(id: RequestId) -> String {
    format!("request-{id}")
}

/// One request: what it asks, its state and, while pending, the ways to decide it. `error`
/// is the reason the last decision failed.
pub(crate) fn request_card(card: &CardData, error: Option<&str>) -> Markup {
    request_card_with(card, error, None)
}

/// [`request_card`] for a question whose last answer the server refused: the form shows
/// `rejection` again.
pub(crate) fn request_card_with(
    card: &CardData,
    error: Option<&str>,
    rejection: Option<&Rejection>,
) -> Markup {
    let row = &card.row;
    let id = card_id(row.id);
    let target = format!("#{id}");
    let pending = row.state.is_pending();
    let is_issue = row.approval_type.as_deref() == Some(CREATE_ISSUE);
    let kind_label = match row.kind {
        RequestKind::Question => format!("Question · {}", row.question().kind.label()),
        RequestKind::Approval => row.approval_type.clone().unwrap_or_default(),
    };
    html! {
        article id=(id) data-state=(row.state.as_str())
            class="min-w-0 space-y-3 rounded-xl border border-border-strong bg-sunk p-4" {
            div class="flex flex-wrap items-center gap-2 text-xs text-faint" {
                (chip(&kind_label))
                @if row.blocking && pending { (tone_badge(Tone::Waiting, "Blocking")) }
                @if !pending { (tone_badge(state_tone(row.state), row.state.as_str())) }
                a href=(crate::layout::item_path(&card.task.key)) class="font-medium text-accent-strong hover:underline" { (card.task.key) }
                span class="min-w-0 truncate" { (card.task.title) }
            }
            @if is_issue {
                (create_issue::body(card, &id))
            } @else {
                div id={(id) "-question"} class="md-body md-request min-w-0 break-words text-sm [&_p]:my-1" {
                    @match row.kind {
                        RequestKind::Question => (markdown::render(row.question_text())),
                        RequestKind::Approval => {
                            @if !card.summary.is_empty() { p class="font-medium" { (card.summary) } }
                            @if !row.reason.is_empty() { (markdown::render(&row.reason)) }
                        }
                    }
                }
            }
            @if let Some(until) = waiting_until(row) {
                (waiting_hint(until))
            }
            @if row.approval_type.as_deref() == Some(PUSH_CHECK_EXCEPTION) {
                (finding_list(&request_findings(&row.payload)))
            }
            @if pending && row.kind == RequestKind::Question {
                (question::input(row, &id, rejection))
            } @else if pending {
                (actions(card, &target))
            } @else if is_issue {
                p class="text-sm text-muted" { (create_issue::outcome(row)) }
            } @else if row.state == RequestState::Answered {
                (question::answered(row))
            } @else {
                p class="text-sm text-muted" { (outcome(row)) }
            }
            @if let Some(error) = error {
                p role="alert" class="text-sm text-failed" { (error) }
            }
            p class="text-2xs text-faint" {
                @if pending && row.kind == RequestKind::Question { (asked(row)) " · " }
                time datetime=(row.created_at.to_string()) { (short_time(row.created_at)) }
            }
        }
    }
}

/// A task named in a card: its key linking to its page, and its persona's handle.
fn task_link(task: &TaskLabel) -> Markup {
    html! {
        (task_key_link(&task.key))
        " (" (task.handle) ")"
    }
}

/// The key of a task, linking to its page.
fn task_key_link(key: &str) -> Markup {
    html! {
        a href=(crate::layout::item_path(key)) class="font-medium text-accent-strong hover:underline" { (key) }
    }
}

/// Who a pending question is addressed to, for the meta line: the parent task, humans, or humans
/// because the parent ended.
fn asked(row: &RequestRow) -> Markup {
    html! {
        @match (&row.addressee, row.addressed_to_humans()) {
            (Some(parent), true) => {
                "Asked humans, parent "
                (task_key_link(&parent.key))
                " ended"
            }
            (Some(parent), false) => { "Asked " (task_link(parent)) }
            (None, _) => { "Asked humans" }
        }
    }
}

/// When the gateway stops holding a connection for the pending `network-access` request `row`;
/// `None` unless that is still ahead.
fn waiting_until(row: &RequestRow) -> Option<jiff::Timestamp> {
    let pending_network_access =
        row.state.is_pending() && row.approval_type.as_deref() == Some(NETWORK_ACCESS);
    row.held_until
        .filter(|until| pending_network_access && *until > jiff::Timestamp::now())
}

/// "The agent is waiting · 0:47": the component `heldCountdown.ts` counts down to `until`. The
/// server sends the deadline only, so a poll renders the same card until it changes.
fn waiting_hint(until: jiff::Timestamp) -> Markup {
    let args = serde_json::json!({ "until": until.to_string() });
    html! {
        p x-data={"heldCountdown(" (args.to_string()) ")"} x-show="visible"
            class="inline-flex items-center gap-2 text-xs font-medium text-muted [&_svg]:size-3.5" {
            (icon(Icon::Hourglass))
            span {
                "The agent is waiting · "
                span class="tabular-nums" x-text="remaining" {}
            }
        }
    }
}

const fn state_tone(state: RequestState) -> Tone {
    match state {
        RequestState::Answered | RequestState::Approved => Tone::Completed,
        RequestState::Denied => Tone::Failed,
        RequestState::Closed | RequestState::Pending => Tone::Queued,
    }
}

const fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::Run => "This run",
        Scope::Task => "This task",
        Scope::Project => "This project",
        Scope::Instance => "Everywhere",
    }
}

/// The approve button: it names the scope when the type offers only one.
const fn approve_label(scopes: &[Scope]) -> &'static str {
    match scopes {
        [Scope::Run] => "Approve for this run",
        [Scope::Task] => "Approve for this task",
        [Scope::Project] => "Approve for this project",
        [Scope::Instance] => "Approve everywhere",
        _ => "Approve",
    }
}

const fn check_label(check: PushCheck) -> &'static str {
    match check {
        PushCheck::SecretScan => "Secret scan",
        PushCheck::Identity => "Identity",
        PushCheck::ProtectedPath => "Protected path",
        PushCheck::BlobTooLarge => "Size limit",
        PushCheck::MergeCommit => "Merge commit",
        PushCheck::HiddenPath => "Hidden path",
        PushCheck::Signature => "Signature",
    }
}

/// The findings of a `push-check-exception` request, one row each: check, path and line, the
/// rule of a secret and the masked match or blob size. Desktop: one line per row; phone: check
/// and rule above path and preview.
fn finding_list(findings: &[ExceptionFinding]) -> Markup {
    html! {
        ul class="divide-y divide-border rounded-lg border border-border bg-panel" {
            @for finding in findings {
                li class="flex flex-col items-start gap-1 px-3 py-2 lg:flex-row lg:items-center lg:gap-2" {
                    div class="flex items-center gap-2 lg:contents" {
                        span class="shrink-0 rounded-md bg-sunk px-2 py-px text-xs text-muted" { (check_label(finding.check)) }
                        @if let Some(rule) = &finding.rule {
                            span class="text-xs text-faint lg:order-1" { (rule) }
                        }
                    }
                    div class="flex min-w-0 max-w-full items-center gap-2 lg:contents" {
                        span class="min-w-0 break-all font-mono text-meta text-text" {
                            (finding.path)
                            @if let Some(line) = finding.line { ":" (line) }
                        }
                        @if !finding.preview.is_empty() {
                            span class="shrink-0 font-mono text-xs text-muted lg:order-2 lg:ml-auto" { (finding.preview) }
                        }
                    }
                }
            }
        }
    }
}

fn actions(card: &CardData, target: &str) -> Markup {
    let row = &card.row;
    let post = |action: &str| format!("/requests/{}/{action}", row.id);
    let button_class = action_class(ButtonKind::Secondary);
    match row.kind {
        // A question has its own form (`question::input`).
        RequestKind::Question => html! {},
        // `data-approval` lets `requestCards.ts` keep a draft when a live update replaces the card.
        RequestKind::Approval => html! {
            form data-approval=(row.id) class="space-y-3" {
                @if let [only] = card.scopes.as_slice() {
                    input type="hidden" name="scope" value=(only.as_str());
                } @else if !card.scopes.is_empty() {
                    fieldset class="flex flex-wrap gap-x-4 gap-y-1" {
                        legend class="sr-only" { "Scope" }
                        @for (i, scope) in card.scopes.iter().enumerate() {
                            label class="flex min-h-11 items-center gap-2 text-sm lg:min-h-9" {
                                input type="radio" name="scope" value=(scope.as_str()) checked[i == 0];
                                (scope_label(*scope))
                            }
                        }
                    }
                }
                @let placeholder = if row.approval_type.as_deref() == Some(CREATE_ISSUE) {
                    create_issue::COMMENT_PLACEHOLDER
                } else {
                    "Comment (optional)"
                };
                input type="text" name="comment" maxlength="4000" autocomplete="off"
                    aria-label=(placeholder) placeholder=(placeholder)
                    class=(INPUT_CLASS);
                div class="flex flex-wrap gap-2" {
                    // htmx 4 does not inherit target and swap from the form.
                    button type="submit" hx-post=(post("approve")) hx-target=(target) hx-swap="outerHTML"
                        class=(action_class(ButtonKind::Primary)) { (approve_label(&card.scopes)) }
                    button type="submit" hx-post=(post("deny")) hx-target=(target) hx-swap="outerHTML"
                        class=(button_class) { "Deny" }
                    // Denies the request and the exact host for good (a deny rule).
                    @if row.approval_type.as_deref() == Some(NETWORK_ACCESS) {
                        button type="submit" hx-post=(post("deny-always")) hx-target=(target) hx-swap="outerHTML"
                            class=(button_class) { "Deny always" }
                    }
                }
            }
        },
    }
}

/// What was decided, by whom and when.
fn outcome(row: &RequestRow) -> String {
    let by = row.by_decider();
    match row.state {
        // An answered question has its own view (`question::answered`).
        RequestState::Answered => format!("Answered{by}"),
        RequestState::Approved => format!("Approved{by} for scope {}", row.scope_text()),
        RequestState::Denied => match row.comment() {
            Some(comment) => format!("Denied{by}: {comment}"),
            None => format!("Denied{by}"),
        },
        RequestState::Closed => format!("Closed: {}", row.close_reason.as_deref().unwrap_or("-")),
        RequestState::Pending => String::new(),
    }
}
