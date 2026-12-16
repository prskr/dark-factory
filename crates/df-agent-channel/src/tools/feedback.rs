//! `read_pull_request_feedback` and `comment_on_pull_request` on the task's own pull request, or
//! on the one of the base task for a read-only subtask.

use df_core::{Feedback, ReviewThread};
use jiff::{SignedDuration, Timestamp};
use serde_json::Value;

use super::{Outcome, forge_error, text_arg};
use crate::ChannelContext;
use crate::error::ChannelError;
use df_orchestrator::OrchestratorError;
use df_orchestrator::run_context::RunContext;

/// Upper bound of the serialized feedback result.
/// `ponytail:` fixed; make it configurable if agents with small context windows need less.
const FEEDBACK_BUDGET_BYTES: usize = 48 * 1024;

/// `next_since` lies this far before the newest activity returned. The plugin lists comments,
/// reviews and review comments in separate requests, so an item can appear between two of them. A
/// call is bounded by `plugins.<name>.callTimeoutSeconds`, which is at most 300 s.
const CURSOR_OVERLAP: SignedDuration = SignedDuration::from_mins(5);

const NO_PULL_REQUEST: &str =
    "no pull request opened yet; it is opened after your first commits are pushed";

/// Returns the feedback on the task's pull request, newest items within [`FEEDBACK_BUDGET_BYTES`].
pub(super) async fn read_feedback(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let since = text_arg(args, "since");
    if since
        .as_deref()
        .is_some_and(|s| s.parse::<Timestamp>().is_err())
    {
        return Ok(Outcome::error(
            "since must be an RFC 3339 timestamp such as 2026-11-03T08:00:00Z",
        ));
    }
    let number = match pull_request_number(ctx, rc).await? {
        Ok(number) => number,
        Err(problem) => return Ok(Outcome::error(problem)),
    };
    let feedback = match ctx
        .forge
        .list_pull_request_feedback(&rc.project.id, number, since.as_deref())
        .await
    {
        Ok(feedback) => feedback,
        Err(e) => return Ok(forge_error(&e)),
    };
    let result = fit_to_budget(feedback, since.as_deref(), FEEDBACK_BUDGET_BYTES)?;
    Ok(Outcome {
        structured: Some(result.clone()),
        ..Outcome::ok(result.to_string())
    })
}

/// Posts a PR comment or, with `thread`, a reply in that review thread.
pub(super) async fn comment(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let number = match pull_request_number(ctx, rc).await? {
        Ok(number) => number,
        Err(problem) => return Ok(Outcome::error(problem)),
    };
    let body = text_arg(args, "body").unwrap_or_default();
    // Top-level PR comments are issue comments on the PR number on every supported forge.
    let posted = match text_arg(args, "thread") {
        Some(thread) => {
            ctx.forge
                .reply_to_review_thread(&rc.project.id, number, &thread, &body)
                .await
        }
        None => {
            ctx.forge
                .add_issue_comment(&rc.project.id, number, &body)
                .await
        }
    };
    Ok(match posted {
        Ok(comment) => Outcome {
            structured: Some(serde_json::json!({ "id": comment.id, "url": comment.url })),
            ..Outcome::ok(format!("Comment added: {}", comment.url))
        },
        Err(e) => forge_error(&e),
    })
}

/// The number of the pull request the run's tools act on, or what the agent is told when there is
/// none yet: the task's recorded pull request, and for a read-only subtask the one of its base
/// task. Read fresh because it may be opened during the run.
async fn pull_request_number(
    ctx: &ChannelContext,
    rc: &RunContext,
) -> Result<Result<u64, String>, ChannelError> {
    let task = fresh_task(ctx, rc.task.id).await?;
    if !task.read_only_workspace {
        return Ok(number_of(&task).ok_or_else(|| NO_PULL_REQUEST.to_owned()));
    }
    // A read-only subtask has no pull request of its own (the schema gives it a base task).
    let base_id = task.base_task_id.ok_or_else(|| {
        OrchestratorError::InvalidData("read-only subtask without base task".into())
    })?;
    let base = fresh_task(ctx, base_id).await?;
    Ok(number_of(&base).ok_or_else(|| format!("base task `{}` has no pull request yet", base.key)))
}

async fn fresh_task(
    ctx: &ChannelContext,
    task: df_core::TaskId,
) -> Result<df_db::TaskRow, ChannelError> {
    Ok(df_db::get_task(&ctx.pool, task)
        .await?
        .ok_or_else(|| OrchestratorError::InvalidData(format!("task `{task}` is missing")))?)
}

fn number_of(task: &df_db::TaskRow) -> Option<u64> {
    task.pr_number.and_then(|n| u64::try_from(n).ok())
}

/// Which list of the result an item belongs to; the value indexes per-kind counts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Comment = 0,
    Review = 1,
    Thread = 2,
}

/// A PR comment, review or whole review thread, already encoded.
struct Item {
    kind: Kind,
    /// Position in the plugin's result; items with the same activity keep it.
    position: usize,
    activity: Option<Timestamp>,
    value: Value,
    /// Encoded length plus the separating comma.
    size: usize,
}

/// `feedback` as JSON, newest activity first and without its oldest items while it exceeds `budget`
/// bytes, with the `next_since` cursor for a read that passed `since`.
fn fit_to_budget(
    feedback: Feedback,
    since: Option<&str>,
    budget: usize,
) -> Result<Value, serde_json::Error> {
    let plugin_truncated = feedback.truncated;
    let mut items = Vec::new();
    let mut push = |kind, activity, value: Value| {
        let position = items.len();
        let size = value.to_string().len() + 1;
        items.push(Item {
            kind,
            position,
            activity,
            value,
            size,
        });
    };
    for c in feedback.comments {
        let activity = latest([&c.created_at, &c.updated_at]);
        push(Kind::Comment, activity, serde_json::to_value(c)?);
    }
    for r in feedback.reviews {
        let activity = latest([&r.submitted_at, &r.updated_at]);
        push(Kind::Review, activity, serde_json::to_value(r)?);
    }
    for t in feedback.threads {
        let activity = thread_activity(&t);
        push(Kind::Thread, activity, serde_json::to_value(t)?);
    }
    // Oldest first; unparsable timestamps (`None`) count as oldest.
    items.sort_by_key(|i| i.activity);

    // The encoded length is the envelope plus each item and its comma, less one comma per
    // non-empty list. Drop the oldest items until that fits, then encode once. The newest kept
    // item is the last one, so the cursor only changes when everything is dropped.
    let cursor = |dropped: usize| {
        let newest = items.get(dropped..).and_then(<[Item]>::last);
        next_since(newest.and_then(|i| i.activity), since)
    };
    let envelope = |truncated, dropped| assemble(&[], truncated, cursor(dropped)).to_string().len();
    let mut size: usize = items.iter().map(|i| i.size).sum();
    let mut per_kind = [Kind::Comment, Kind::Review, Kind::Thread]
        .map(|kind| items.iter().filter(|i| i.kind == kind).count());
    let encoded = |size: usize, per_kind: &[usize; 3], truncated, dropped| {
        envelope(truncated, dropped) + size - per_kind.iter().filter(|n| **n > 0).count()
    };
    let mut dropped = 0;
    while let Some(oldest) = items.get(dropped) {
        if encoded(size, &per_kind, plugin_truncated || dropped > 0, dropped) <= budget {
            break;
        }
        size -= oldest.size;
        if let Some(n) = per_kind.get_mut(oldest.kind as usize) {
            *n -= 1;
        }
        dropped += 1;
    }
    let kept = items.get(dropped..).unwrap_or_default();
    Ok(assemble(
        kept,
        plugin_truncated || dropped > 0,
        cursor(dropped),
    ))
}

/// The result of the `kept` items, each list newest activity first (unparsable timestamps last).
fn assemble(kept: &[Item], truncated: bool, cursor: Option<String>) -> Value {
    let of_kind = |kind: Kind| -> Vec<Value> {
        let mut items: Vec<&Item> = kept.iter().filter(|i| i.kind == kind).collect();
        items.sort_by(|a, b| {
            b.activity
                .cmp(&a.activity)
                .then(a.position.cmp(&b.position))
        });
        items.into_iter().map(|i| i.value.clone()).collect()
    };
    serde_json::json!({
        "comments": of_kind(Kind::Comment),
        "reviews": of_kind(Kind::Review),
        "threads": of_kind(Kind::Thread),
        "truncated": truncated,
        "next_since": cursor,
    })
}

/// The cursor for the next read, in UTC: `newest` minus [`CURSOR_OVERLAP`], but never before
/// `since`. Without a newest activity it is `since`, or `None`.
fn next_since(newest: Option<Timestamp>, since: Option<&str>) -> Option<String> {
    // Near `Timestamp::MIN` there is no room for the overlap: the cursor is `n` itself.
    let cursor = newest.map(|n| n.checked_sub(CURSOR_OVERLAP).unwrap_or(n));
    let since = since.and_then(|s| s.parse::<Timestamp>().ok());
    // `Timestamp` prints every fractional digit it has, so the cursor is never rounded below
    // `since`.
    cursor.max(since).map(|c| c.to_string())
}

/// Latest of RFC 3339 `timestamps` as an instant; unparsable ones are ignored.
fn latest<'a>(timestamps: impl IntoIterator<Item = &'a String>) -> Option<Timestamp> {
    timestamps
        .into_iter()
        .filter_map(|t| t.parse::<Timestamp>().ok())
        .max()
}

fn thread_activity(thread: &ReviewThread) -> Option<Timestamp> {
    latest(
        thread
            .comments
            .iter()
            .flat_map(|c| [&c.created_at, &c.updated_at]),
    )
}

#[cfg(test)]
mod read_only_tests;
#[cfg(test)]
mod tests;
