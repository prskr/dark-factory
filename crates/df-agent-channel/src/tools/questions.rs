//! The question tools `ask_question` and `answer_question` (`specs/factory-tools/spec.md`,
//! `specs/agent-requests/spec.md`, design D2 and D5): a task asks its parent or humans, and the
//! parent answers.

use df_core::{QuestionAnswer, QuestionKind, QuestionSpec, RawQuestion, RequestId};
use df_db::requests::{
    Addressee, Decision, RequestError, RequestRow, RequestState, decide_addressed, get_request,
    raise_question,
};
use serde_json::{Value, json};

use super::{Outcome, Raising, raised_outcome, request_failed};
use crate::ChannelContext;
use crate::error::ChannelError;
use df_orchestrator::run_context::RunContext;

/// Raises a question; a blocking one makes the run wait for the answer after the turn.
pub(super) async fn ask_question(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let question = match serde_json::from_value::<RawQuestion>(args.clone())
        .map_err(|e| e.to_string())
        .and_then(|raw| QuestionSpec::parse(raw).map_err(|e| e.to_string()))
    {
        Ok(question) => question,
        Err(problem) => return Ok(Outcome::error(problem)),
    };
    let to = match args.get("to").and_then(Value::as_str) {
        Some("parent") => Addressee::Parent,
        None if rc.task.parent_id.is_some() => Addressee::Parent,
        Some(_) | None => Addressee::Human,
    };
    // Questions block unless the agent says it can continue.
    let raising = Raising::from_call(rc, args, true);
    let raised = raise_question(&ctx.pool, raising.raise(rc), question, to).await;
    let (request, is_new) = match raised {
        Ok(raised) => raised,
        Err(e) => return request_failed(e),
    };
    // The stored row names its addressee.
    let request = get_request(&ctx.pool, request.id)
        .await?
        .ok_or(RequestError::NotFound)?;
    // A readdressed question keeps its parent as `addressee`, but humans answer it.
    let addressee = request
        .addressee
        .as_ref()
        .filter(|_| !request.addressed_to_humans());
    let ended = is_new && to == Addressee::Parent && addressee.is_none();
    // A repeat merges into the pending question, which keeps its own blocking state.
    Ok(raised_outcome(
        json!({
            "id": request.id,
            "state": request.state.as_str(),
            "merged": !is_new,
            "addressee": addressee.map_or_else(|| "human".to_owned(), |task| task.key.clone()),
        }),
        request.blocking,
        question_raised_text(&request, is_new, ended),
    ))
}

/// What the agent reads after `ask_question`: the question is new or merged into a pending one,
/// and who it is addressed to.
fn question_raised_text(request: &RequestRow, is_new: bool, parent_ended: bool) -> String {
    let id = request.id;
    let raised = if is_new {
        format!("Question {id} raised.")
    } else {
        format!(
            "An identical question is already pending (id {id}); its kind and options are unchanged."
        )
    };
    let to = match (&request.addressee, request.addressed_to_humans()) {
        (Some(task), false) => format!("It is addressed to {task}."),
        _ if parent_ended => "Your parent task has ended, so it is addressed to humans.".to_owned(),
        _ => "It is addressed to humans.".to_owned(),
    };
    if request.blocking {
        format!(
            "{raised} {to} End your turn now; the answer arrives as a message and the run waits for it for a limited time."
        )
    } else {
        format!("{raised} {to} Continue your work; the answer arrives later as a message.")
    }
}

/// Answers a pending question that is addressed to the run's task.
pub(super) async fn answer_question(
    ctx: &ChannelContext,
    rc: &RunContext,
    args: &Value,
) -> Result<Outcome, ChannelError> {
    let Some(request_id) = args
        .get("request_id")
        .and_then(Value::as_str)
        .and_then(|id| id.parse::<RequestId>().ok())
    else {
        return Ok(Outcome::error("`request_id` is not a request id"));
    };
    let Some(request) = get_request(&ctx.pool, request_id).await? else {
        return Ok(Outcome::error(RequestError::NotFound.to_string()));
    };
    if request.addressee_task_id != Some(rc.task.id) {
        return Ok(Outcome::error(RequestError::NotAddressed.to_string()));
    }
    let answer = answer_of(&request.question(), args);
    let decider = super::agent(rc);
    let decided = decide_addressed(
        &ctx.pool,
        &ctx.approval_types,
        request_id,
        &decider,
        &[],
        Decision::Answer(answer),
        rc.task.id,
    )
    .await;
    match decided {
        Ok(decided) => Ok(Outcome {
            structured: Some(json!({ "id": decided.id, "state": decided.state.as_str() })),
            ..Outcome::ok(format!("Question {} answered.", decided.id))
        }),
        Err(RequestError::AlreadyDecided) => already_decided(ctx, request_id).await,
        Err(RequestError::InvalidAnswer(error)) => Ok(Outcome::error(format!(
            "The answer does not fit the question ({}): {}",
            error.field.as_str(),
            error.message
        ))),
        Err(e @ (RequestError::NotFound | RequestError::NotAddressed)) => {
            Ok(Outcome::error(e.to_string()))
        }
        Err(other) => Err(other.into()),
    }
}

/// The answer the call carries, shaped by the kind of the question. A field of the other kind
/// that is empty (`null`, `[]`, `""`) is ignored; a filled one makes the answer the wrong kind,
/// which the question's check refuses and names.
fn answer_of(question: &QuestionSpec, args: &Value) -> QuestionAnswer {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let selected: Vec<String> = args
        .get("selected")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    let other = args
        .get("other")
        .and_then(Value::as_str)
        .filter(|other| !other.is_empty())
        .map(str::to_owned);
    let choice = !selected.is_empty() || other.is_some();
    match question.kind {
        QuestionKind::Text if !choice => QuestionAnswer::Text(text),
        QuestionKind::Text => QuestionAnswer::Choice { selected, other },
        _ if text.is_empty() => QuestionAnswer::Choice { selected, other },
        _ => QuestionAnswer::Text(text),
    }
}

/// The error of an answer that came too late: who answered, or why the question was closed.
async fn already_decided(
    ctx: &ChannelContext,
    request_id: RequestId,
) -> Result<Outcome, ChannelError> {
    let Some(request) = get_request(&ctx.pool, request_id).await? else {
        return Ok(Outcome::error(RequestError::NotFound.to_string()));
    };
    let text = match (request.state, request.close_reason.as_deref()) {
        (RequestState::Closed, Some(reason)) => {
            format!("The question was closed with reason `{reason}`.")
        }
        (state, _) => format!(
            "The question was already {}{}.",
            state.as_str(),
            request.by_decider()
        ),
    };
    Ok(Outcome::error(text))
}
