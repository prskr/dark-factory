//! Tests of `ask_question` with `to` and of `answer_question` (`specs/factory-tools/spec.md`,
//! `specs/agent-requests/spec.md`).

use df_db::TaskRow;
use df_db::runs::get_run;
use df_orchestrator::run_context::{RunContext, load_run_context};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::tests::{call, message};
use super::*;
use crate::testing::Env;

/// A parent task (`DF-1`, the fixture's task) with a running run, and a running subtask.
struct Family {
    env: Env,
    parent: TaskRow,
    subtask: TaskRow,
    parent_run: RunContext,
    subtask_run: RunContext,
}

async fn run_of(env: &Env, task: &TaskRow, number: i64) -> RunContext {
    let run = env.insert_run(task.id, number, "running").await;
    load_run_context(
        &env.ctx.pool,
        get_run(&env.ctx.pool, run).await.unwrap().unwrap(),
    )
    .await
    .unwrap()
}

async fn family() -> Family {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let parent = env.task.clone();
    let subtask = env.subtask_of(&parent).await;
    let parent_run = run_of(&env, &parent, 1).await;
    let subtask_run = run_of(&env, &subtask, 1).await;
    Family {
        env,
        parent,
        subtask,
        parent_run,
        subtask_run,
    }
}

fn keep_the_old_api(extra: Value) -> Value {
    let mut args = json!({
        "text": "Keep the old API?", "kind": "single_choice",
        "options": [{"id": "yes", "label": "Yes"}, {"id": "no", "label": "No"}],
    });
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    args
}

async fn ask(f: &Family, extra: Value) -> ToolCallResult {
    Box::pin(execute(
        &f.env.ctx,
        &f.subtask_run,
        call("ask_question", keep_the_old_api(extra)),
    ))
    .await
}

fn structured(result: &ToolCallResult) -> Value {
    serde_json::from_str(&result.structured_content_json).unwrap()
}

async fn answer(f: &Family, as_run: &RunContext, id: &Value, args: Value) -> ToolCallResult {
    let mut args = args;
    args["request_id"] = id.clone();
    Box::pin(execute(&f.env.ctx, as_run, call("answer_question", args))).await
}

async fn stored(pool: &PgPool, id: &Value) -> (String, Option<uuid::Uuid>, bool) {
    sqlx::query_as(
        "SELECT state, addressee_task_id, readdressed_at IS NOT NULL
         FROM agent_requests WHERE id = $1::uuid",
    )
    .bind(id.as_str().unwrap())
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_subtask_question_without_to_is_addressed_to_the_parent_and_names_it() {
    let f = Box::pin(family()).await;

    let result = ask(&f, json!({})).await;

    assert!(!result.is_error, "{}", message(&result));
    let body = structured(&result);
    assert_eq!(body["addressee"], f.parent.key.to_string());
    assert!(message(&result).contains(&f.parent.key.to_string()));
    let (_, addressee, _) = stored(&f.env.ctx.pool, &body["id"]).await;
    assert_eq!(addressee, Some(f.parent.id.as_uuid()));
    assert!(result.await_input_after_turn);
}

#[tokio::test]
async fn a_subtask_can_ask_a_human() {
    let f = Box::pin(family()).await;

    let result = ask(&f, json!({"to": "human"})).await;

    assert!(!result.is_error, "{}", message(&result));
    let body = structured(&result);
    assert_eq!(body["addressee"], "human");
    let (_, addressee, _) = stored(&f.env.ctx.pool, &body["id"]).await;
    assert_eq!(addressee, None);
    let pending = df_db::requests::list_pending(&f.env.ctx.pool)
        .await
        .unwrap();
    assert!(
        pending
            .iter()
            .any(|(row, _)| row.id.to_string() == body["id"])
    );
}

#[tokio::test]
async fn a_task_without_a_parent_asks_humans_by_default_and_cannot_ask_a_parent() {
    let f = Box::pin(family()).await;
    let top = |args: Value| {
        execute(
            &f.env.ctx,
            &f.parent_run,
            call("ask_question", keep_the_old_api(args)),
        )
    };

    let default = top(json!({})).await;
    let refused = top(json!({"to": "parent"})).await;

    assert!(!default.is_error, "{}", message(&default));
    assert_eq!(structured(&default)["addressee"], "human");
    assert!(refused.is_error);
    assert!(
        message(&refused).contains("no parent"),
        "{}",
        message(&refused)
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_requests")
        .fetch_one(&f.env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn a_question_to_a_parent_that_has_ended_says_so_and_goes_to_humans() {
    let f = Box::pin(family()).await;
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(f.parent.id.as_uuid())
        .execute(&f.env.ctx.pool)
        .await
        .unwrap();

    let result = ask(&f, json!({})).await;

    assert!(!result.is_error, "{}", message(&result));
    assert!(
        message(&result).contains("has ended"),
        "{}",
        message(&result)
    );
    assert!(message(&result).contains("humans"), "{}", message(&result));
    assert_eq!(structured(&result)["addressee"], "human");
}

#[tokio::test]
async fn the_parent_answers_its_subtask_and_the_subtask_receives_the_answer() {
    let f = Box::pin(family()).await;
    let asked = structured(&ask(&f, json!({})).await);

    let result = answer(
        &f,
        &f.parent_run,
        &asked["id"],
        json!({"selected": ["yes"]}),
    )
    .await;

    assert!(!result.is_error, "{}", message(&result));
    let body = structured(&result);
    assert_eq!(body["state"], "answered");
    assert_eq!(body["id"], asked["id"]);
    let contents: Vec<String> = sqlx::query_scalar(
        "SELECT content::text FROM task_messages WHERE task_id = $1 AND content::text LIKE '%was answered%'",
    )
    .bind(f.subtask.id.as_uuid())
    .fetch_all(&f.env.ctx.pool)
    .await
    .unwrap();
    assert_eq!(contents.len(), 1);
    assert!(contents[0].contains("yes"), "{}", contents[0]);
    assert!(
        contents[0].contains(&format!("{} (", f.parent.key)),
        "{}",
        contents[0]
    );
}

#[tokio::test]
async fn an_answer_of_the_wrong_kind_names_the_field_and_changes_nothing() {
    let f = Box::pin(family()).await;
    let asked = structured(&ask(&f, json!({})).await);

    let result = answer(&f, &f.parent_run, &asked["id"], json!({"text": "yes"})).await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("selected"),
        "{}",
        message(&result)
    );
    assert_eq!(stored(&f.env.ctx.pool, &asked["id"]).await.0, "pending");
}

#[tokio::test]
async fn empty_fields_of_the_other_kind_are_ignored() {
    let f = Box::pin(family()).await;
    let asked = structured(&ask(&f, json!({})).await);

    let result = answer(
        &f,
        &f.parent_run,
        &asked["id"],
        json!({"selected": ["yes"], "text": ""}),
    )
    .await;

    assert!(!result.is_error, "{}", message(&result));
    assert_eq!(structured(&result)["state"], "answered");
}

#[tokio::test]
async fn a_text_question_is_answered_with_text() {
    let f = Box::pin(family()).await;
    let asked = structured(
        &execute(
            &f.env.ctx,
            &f.subtask_run,
            call("ask_question", json!({"text": "Why?", "kind": "text"})),
        )
        .await,
    );

    let wrong = answer(&f, &f.parent_run, &asked["id"], json!({"selected": ["a"]})).await;
    let right = answer(
        &f,
        &f.parent_run,
        &asked["id"],
        json!({"text": "Because.", "selected": [], "other": ""}),
    )
    .await;

    assert!(wrong.is_error);
    assert!(message(&wrong).contains("text"), "{}", message(&wrong));
    assert!(!right.is_error, "{}", message(&right));
}

#[tokio::test]
async fn a_sibling_cannot_answer_a_question_addressed_to_the_parent() {
    let f = Box::pin(family()).await;
    let sibling = f.env.subtask_of(&f.parent).await;
    let sibling_run = run_of(&f.env, &sibling, 1).await;
    let asked = structured(&ask(&f, json!({})).await);

    let result = answer(&f, &sibling_run, &asked["id"], json!({"selected": ["yes"]})).await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("not addressed to you"),
        "{}",
        message(&result)
    );
    assert_eq!(stored(&f.env.ctx.pool, &asked["id"]).await.0, "pending");
}

#[tokio::test]
async fn a_readdressed_question_cannot_be_answered_by_the_parent_that_ended() {
    let f = Box::pin(family()).await;
    let asked = structured(&ask(&f, json!({})).await);
    sqlx::query("UPDATE agent_requests SET readdressed_at = now() WHERE id = $1::uuid")
        .bind(asked["id"].as_str().unwrap())
        .execute(&f.env.ctx.pool)
        .await
        .unwrap();

    let result = answer(
        &f,
        &f.parent_run,
        &asked["id"],
        json!({"selected": ["yes"]}),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("not addressed to you"),
        "{}",
        message(&result)
    );
    assert_eq!(stored(&f.env.ctx.pool, &asked["id"]).await.0, "pending");
}

#[tokio::test]
async fn a_question_a_human_answered_names_the_board_member() {
    let f = Box::pin(family()).await;
    let asked = structured(&ask(&f, json!({})).await);
    let id = asked["id"].as_str().unwrap().parse().unwrap();
    df_db::requests::decide(df_db::requests::DecisionInput {
        pool: &f.env.ctx.pool,
        types: &f.env.ctx.approval_types,
        request_id: id,
        decider: &Principal::human(df_core::UserId::new(), "Ada"),
        roles: &[],
        addressee: None,
        decision: df_db::requests::Decision::Answer(df_core::QuestionAnswer::Choice {
            selected: vec!["no".into()],
            other: None,
        }),
    })
    .await
    .unwrap();

    let result = answer(
        &f,
        &f.parent_run,
        &asked["id"],
        json!({"selected": ["yes"]}),
    )
    .await;

    assert!(result.is_error);
    assert!(message(&result).contains("Ada"), "{}", message(&result));
}

#[tokio::test]
async fn a_question_closed_with_its_task_names_the_close_reason() {
    let f = Box::pin(family()).await;
    let asked = structured(&ask(&f, json!({})).await);
    execute(
        &f.env.ctx,
        &f.subtask_run,
        call("complete_task", json!({"summary": "Done."})),
    )
    .await;

    let result = answer(
        &f,
        &f.parent_run,
        &asked["id"],
        json!({"selected": ["yes"]}),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("task-completed"),
        "{}",
        message(&result)
    );
}

#[tokio::test]
async fn an_unknown_question_is_an_error_result() {
    let f = Box::pin(family()).await;

    let result = answer(
        &f,
        &f.parent_run,
        &json!(uuid::Uuid::now_v7().to_string()),
        json!({"selected": ["yes"]}),
    )
    .await;

    assert!(result.is_error);
    assert!(
        message(&result).contains("not found"),
        "{}",
        message(&result)
    );
}
