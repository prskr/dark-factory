//! `handle-webhook`: maps Forgejo webhook deliveries to the normalized events. The host checks the
//! signature; this module extracts it and parses the payload, without network access.

use forge_common::webhook::{self, Branch, Repository, User, header, without_code};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::darkfactory::integrations::types::{Error, IssueRef, PullRequestRef, RepoRef};
use crate::exports::darkfactory::integrations::pull_requests::ReviewVerdict;
use crate::exports::darkfactory::integrations::webhooks::{
    CiFailed, CommentCreated, HmacScheme, ParsedEvent, PullRequestClosed, ReviewSubmitted, Scheme,
    WebhookEvent,
};

const EVENT_HEADER: &str = "x-forgejo-event";
const SIGNATURE_HEADER: &str = "X-Forgejo-Signature";

/// What [`signature`] reads, declared to the host.
pub(crate) fn scheme() -> Scheme {
    Scheme::HmacSha256(HmacScheme {
        header: SIGNATURE_HEADER.to_string(),
        prefix: String::new(),
    })
}

/// The hex-decoded `X-Forgejo-Signature`, `None` if the header is missing or not hex.
pub(crate) fn signature(headers: &[(String, String)]) -> Option<Vec<u8>> {
    hex::decode(header(headers, SIGNATURE_HEADER)?.trim())
        .ok()
        .filter(|signature| !signature.is_empty())
}

/// The events of one delivery: none for events the factory doesn't react to.
pub(crate) fn parse(headers: &[(String, String)], body: &[u8]) -> Result<Vec<ParsedEvent>, Error> {
    let event = header(headers, EVENT_HEADER)
        .ok_or_else(|| Error::InvalidInput("missing `X-Forgejo-Event` header".to_string()))?;
    let parsed = match event.trim() {
        "pull_request_approved" => review(body, ReviewVerdict::Approved)?,
        "pull_request_rejected" => review(body, ReviewVerdict::ChangesRequested)?,
        // A single line comment arrives as a comment review without body.
        "pull_request_comment" => review(body, ReviewVerdict::Commented)?,
        "pull_request" => closed(body)?,
        "issue_comment" => comment(body)?,
        "action_run_failure" => ci_failed(body)?,
        _ => None,
    };
    Ok(parsed.into_iter().collect())
}

/// The event of a pull request delivery with `action`, built by `event` from the pull request,
/// its head branch, the sender and the merged flag.
fn pull_request_event(
    body: &[u8],
    action: &str,
    event: impl FnOnce(PullRequestRef, String, String, bool) -> WebhookEvent,
) -> Result<Option<ParsedEvent>, Error> {
    let p: PullRequestPayload = payload(body)?;
    if p.action != action {
        return Ok(None);
    }
    let Some(head) = p.pull_request.head.of_repository(p.repository.id) else {
        return Ok(None);
    };
    let (repo_url, repo) = p.repository.into_parts();
    let pr = PullRequestRef {
        repo,
        number: p.pull_request.number,
    };
    Ok(Some(ParsedEvent {
        repo_url,
        event: event(pr, head, p.sender.login, p.pull_request.merged),
    }))
}

fn review(body: &[u8], verdict: ReviewVerdict) -> Result<Option<ParsedEvent>, Error> {
    pull_request_event(body, "reviewed", |pr, head, actor, _| {
        WebhookEvent::ReviewSubmitted(ReviewSubmitted {
            pr,
            head,
            actor,
            verdict,
        })
    })
}

fn closed(body: &[u8]) -> Result<Option<ParsedEvent>, Error> {
    pull_request_event(body, "closed", |pr, head, actor, merged| {
        WebhookEvent::PullRequestClosed(PullRequestClosed {
            pr,
            head,
            actor,
            merged,
        })
    })
}

fn comment(body: &[u8]) -> Result<Option<ParsedEvent>, Error> {
    let p: CommentPayload = payload(body)?;
    if p.action != "created" {
        return Ok(None);
    }
    let (repo_url, repo) = p.repository.into_parts();
    Ok(Some(ParsedEvent {
        repo_url,
        event: WebhookEvent::CommentCreated(CommentCreated {
            issue: IssueRef {
                repo,
                number: p.issue.number,
            },
            is_pull_request: p.is_pull,
            actor: p.sender.login,
            mentions: mentions(&p.comment.body),
        }),
    }))
}

fn ci_failed(body: &[u8]) -> Result<Option<ParsedEvent>, Error> {
    let RunPayload { run } = payload(body)?;
    // A pull request run names `#<index>` as its ref; the branch is in the triggering payload.
    let head = if run.event.starts_with("pull_request") {
        let trigger: PullRequestTrigger = payload(run.event_payload.as_bytes())?;
        let Some(head) = trigger.pull_request.head.of_repository(run.repository.id) else {
            return Ok(None);
        };
        head
    } else {
        run.prettyref
    };
    let (repo_url, repo) = run.repository.into_parts();
    Ok(Some(ParsedEvent {
        repo_url,
        event: WebhookEvent::CiFailed(CiFailed {
            repo,
            head,
            check: run.workflow_id,
            url: run.html_url,
        }),
    }))
}

/// Logins mentioned as `@login` outside code spans, in order of first appearance. Like Forgejo, a
/// mention starts the text or follows whitespace or an opening bracket, so emails are none.
fn mentions(text: &str) -> Vec<String> {
    let prose = without_code(text);
    let mut found: Vec<String> = Vec::new();
    let mut previous = None;
    for (i, c) in prose.char_indices() {
        let starts_mention = previous.is_none_or(|p: char| p.is_whitespace() || "([{".contains(p));
        previous = Some(c);
        if c != '@' || !starts_mention {
            continue;
        }
        let rest = prose.get(i + 1..).unwrap_or_default();
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
            .unwrap_or(rest.len());
        let login = rest
            .get(..end)
            .unwrap_or_default()
            .trim_end_matches(['-', '_', '.']);
        if !login.is_empty() && !found.iter().any(|f| f.eq_ignore_ascii_case(login)) {
            found.push(login.to_string());
        }
    }
    found
}

fn payload<P: DeserializeOwned>(body: &[u8]) -> Result<P, Error> {
    webhook::payload("Forgejo", body).map_err(Error::InvalidInput)
}

impl From<(String, String)> for RepoRef {
    fn from((owner, name): (String, String)) -> Self {
        Self { owner, name }
    }
}

#[derive(Deserialize)]
struct PullRequest {
    number: u64,
    head: Branch,
    #[serde(default)]
    merged: bool,
}

#[derive(Deserialize)]
struct PullRequestPayload {
    action: String,
    pull_request: PullRequest,
    repository: Repository,
    sender: User,
}

#[derive(Deserialize)]
struct Issue {
    number: u64,
}

#[derive(Deserialize)]
struct Comment {
    #[serde(default)]
    body: String,
}

#[derive(Deserialize)]
struct CommentPayload {
    action: String,
    issue: Issue,
    comment: Comment,
    #[serde(default)]
    is_pull: bool,
    repository: Repository,
    sender: User,
}

#[derive(Deserialize)]
struct Run {
    event: String,
    prettyref: String,
    workflow_id: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    event_payload: String,
    repository: Repository,
}

#[derive(Deserialize)]
struct RunPayload {
    run: Run,
}

/// The part of a run's `event_payload` naming a pull request's head.
#[derive(Deserialize)]
struct PullRequestTrigger {
    pull_request: TriggerPullRequest,
}

#[derive(Deserialize)]
struct TriggerPullRequest {
    head: Branch,
}

#[cfg(test)]
mod tests;
