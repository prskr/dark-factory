//! Who a question is addressed to (`agent-requests`, "Question addressee"): the agent of the
//! asking task's parent, or humans. A question to a parent that has ended goes to humans at once.

use df_core::system_reason::QUESTION_ASKED;
use df_core::{Principal, QuestionKind, RequestId, TaskId, TaskStatus};
use serde_json::json;
use sqlx::{Postgres, Transaction};

use super::{RequestError, RequestRow};
use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::notify::{Notification, publish};
use crate::pool::DbError;
use crate::tasks::{queue_message_tx, text_block};

/// Who a question is meant for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Addressee {
    /// The agent of the asking task's parent task.
    Parent,
    Human,
}

/// Locks the asking task and, for [`Addressee::Parent`], its parent, and returns the task the
/// question is addressed to. `None` when humans are asked, or when the parent has ended: it is
/// Done, cancelled or failed, or an archived chat.
///
/// Lock order: the asking task's run rows, its task row, then the parent's row, the order of a
/// child that ends and notifies its parent. The run rows serialize this with cancelling a subtree,
/// which locks the run rows of the whole subtree before any task row. The parent's own Done,
/// failure, cancellation or archiving locks its row too: either this question is stored first and
/// that event readdresses it, or the event commits first and the question sees the final status.
pub(super) async fn resolve_addressee(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    to: Addressee,
) -> Result<Option<TaskId>, RequestError> {
    if to == Addressee::Human {
        return Ok(None);
    }
    crate::task_events::lock_runs_then_task(tx, task_id).await?;
    let parent = sqlx::query_scalar!(
        "SELECT parent_id FROM tasks WHERE id = $1",
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?
    .flatten()
    .ok_or(RequestError::NoParent)?;
    let locked = sqlx::query!(
        r#"SELECT id, status, archived_at IS NOT NULL AS "archived!" FROM tasks
           WHERE id = ANY($1) ORDER BY id FOR UPDATE"#,
        &[parent],
    )
    .fetch_all(&mut **tx)
    .await?;
    let ended = match locked.iter().find(|row| row.id == parent) {
        None => true,
        Some(row) => {
            row.archived
                || row
                    .status
                    .parse::<TaskStatus>()
                    .map_err(DbError::from)?
                    .is_done()
        }
    };
    Ok((!ended).then(|| TaskId::from_uuid(parent)))
}

/// Queues the `question.asked` message of the new question `request` on its addressee `parent`
/// (design D4).
pub(super) async fn deliver_question(
    tx: &mut Transaction<'_, Postgres>,
    request: &RequestRow,
    parent: TaskId,
) -> Result<(), DbError> {
    let asker = sqlx::query!(
        "SELECT key, title FROM tasks WHERE id = $1",
        request.task_id.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    let text = question_asked_text(request, &asker.key, &asker.title);
    queue_message_tx(
        tx,
        parent,
        Principal::system(QUESTION_ASKED),
        vec![text_block(text, false)],
        None,
    )
    .await?;
    Ok(())
}

/// Locks the parent row of `task_id`, if it has one. Closing a task's requests calls it between
/// the task row and the request rows, so it holds the parent before a request that
/// [`readdress_to_humans_tx`] of that parent would wait for.
pub(super) async fn lock_parent(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<(), DbError> {
    let parent = sqlx::query_scalar!(
        "SELECT parent_id FROM tasks WHERE id = $1",
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?
    .flatten();
    if let Some(parent) = parent {
        sqlx::query!(
            r#"SELECT 1 AS "locked!" FROM tasks WHERE id = ANY($1) ORDER BY id FOR UPDATE"#,
            &[parent]
        )
        .fetch_all(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Addresses the pending questions of `parent` to humans, because the task ended or was
/// archived (design D3). The caller holds the row lock of `parent`; a decision that is running
/// holds the request's row lock, so the update waits for it and then skips the answered
/// question. Audits `request.readdress` and publishes `RequestChanged` for each question.
pub(crate) async fn readdress_to_humans_tx(
    tx: &mut Transaction<'_, Postgres>,
    parent: TaskId,
) -> Result<(), DbError> {
    let rows = sqlx::query!(
        "UPDATE agent_requests SET readdressed_at = now()
         WHERE addressee_task_id = $1 AND state = 'pending' AND readdressed_at IS NULL
         RETURNING id, task_id",
        parent.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in rows {
        let (request_id, task_id) = (RequestId::from_uuid(row.id), TaskId::from_uuid(row.task_id));
        let entry = NewAuditEntry::new(
            Principal::system("task.readdress"),
            Vec::new(),
            "request.readdress",
            "request",
            request_id.to_string(),
        )
        .with_details(&json!({ "task_id": task_id, "parent_id": parent }))?;
        write_audit_entry(&mut **tx, &entry).await?;
        publish(
            &mut **tx,
            &Notification::RequestChanged {
                task_id,
                request_id,
            },
        )
        .await?;
    }
    Ok(())
}

/// The text of the `question.asked` message. The title, the labels and the question are written
/// by agents or board members: the question is quoted under a line that names its source, like
/// the summary of a subtask that ended.
fn question_asked_text(request: &RequestRow, key: &str, title: &str) -> String {
    let question = request.question();
    let waiting = if request.blocking {
        "It is waiting for your answer."
    } else {
        "It continues meanwhile."
    };
    let mut lines = vec![format!(
        "{key} \"{title}\" asks you a question (request {}). {waiting}",
        request.id
    )];
    if question.kind == QuestionKind::Text {
        lines.push("Kind: text. Answer with answer_question (text: Markdown).".to_owned());
    } else {
        let mut kind = vec![question.kind.to_string()];
        if !question.limit_hint().is_empty() {
            kind.push(question.limit_hint());
        }
        if question.allow_other {
            kind.push("Other allowed".to_owned());
        }
        lines.push(format!("Kind: {}. Options (id: label):", kind.join(", ")));
        lines.extend(question.options.iter().map(option_line));
        lines.push(
            "Answer with answer_question (selected: option ids, other: your own text).".to_owned(),
        );
    }
    lines.push(format!("\nQuestion from the agent of {key}:"));
    lines.extend(question.text.lines().map(|line| format!("> {line}")));
    lines.join("\n")
}

fn option_line(option: &df_core::QuestionOption) -> String {
    match option.description.as_deref().filter(|d| !d.is_empty()) {
        Some(description) => format!("- {}: {} ({description})", option.id, option.label),
        None => format!("- {}: {}", option.id, option.label),
    }
}
