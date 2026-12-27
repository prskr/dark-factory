//! Tests of the stall facts and the count of stalls in a row in the applier (tasks 3.1 and 3.2
//! of the change `wake-parent-on-stopped-subtask`): the facts of design D2 read from the rows
//! the real events wrote, the count of design D3 stored on the task, and the message to the
//! parent. The scenario names refer to the specs of the change.

use std::collections::HashMap;
use std::time::Duration;

use df_core::run_transition::{RunEnd, RunEvent};
use df_core::task_transition::TaskEvent;
use df_core::{ProjectKey, RunOutcome, TaskStatus};
use df_proto::transcript::v1 as wire;
use df_proto::transcript::v1::event::Kind;
use sqlx::PgPool;

use super::*;
use super::{
    human, insert_run, new_task, seed_project_and_persona, status_of, system_messages, text,
};
use crate::chats::{NewChat, archive_chat, create_chat};
use crate::requests::{
    Addressee, ApprovalTypes, Decision, DecisionInput, Raise, decide, raise_approval,
    raise_question,
};
use crate::run_events::{RunEnv, apply_run_event};
use crate::runs::end_run;
use crate::task_events::{apply_task_event, set_status_for_test};
use crate::task_views::TaskFilter;

/// The author of a queued message as the runtime echoes it into a `UserMessage` event (the
/// conversion of `df-agent-channel`'s `assign`).
fn wire_author(author: &Principal) -> wire::Principal {
    use wire::principal::Kind as PK;
    wire::Principal {
        kind: Some(match author {
            Principal::Human {
                user_id,
                display_name,
            } => PK::Human(wire::HumanPrincipal {
                user_id: user_id.to_string(),
                display_name: display_name.clone(),
            }),
            Principal::Agent {
                persona_id,
                display_name,
                task_id,
                ..
            } => PK::Agent(wire::AgentPrincipal {
                persona_id: persona_id.to_string(),
                display_name: display_name.clone(),
                task_id: task_id.to_string(),
            }),
            Principal::System { reason } => PK::System(wire::SystemPrincipal {
                reason: reason.clone(),
            }),
            Principal::Routine { .. } => PK::System(wire::SystemPrincipal {
                reason: "routine".to_string(),
            }),
        }),
    }
}

/// A parent task and a child of it, with the child's assignment prompt.
struct Family {
    project_id: ProjectId,
    persona_id: PersonaId,
    parent: TaskRow,
    child: TaskRow,
    assignment: TaskMessageRow,
}

async fn family(pool: &PgPool) -> Family {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Linus").await.unwrap();
    let parent = create_task(pool, new_task(project_id, persona_id, Some("Parent")))
        .await
        .unwrap()
        .0;
    let (child, assignment) = create_task(
        pool,
        NewTask {
            created_by: Principal::agent(persona_id, "Linus", None, parent.id),
            parent_id: Some(parent.id),
            ..new_task(project_id, persona_id, Some("Child"))
        },
    )
    .await
    .unwrap();
    Family {
        project_id,
        persona_id,
        parent,
        child,
        assignment,
    }
}

impl Family {
    /// The agent of the parent task, which continues its child with `send_message`.
    fn parent_agent(&self) -> Principal {
        Principal::agent(self.persona_id, "Linus", None, self.parent.id)
    }

    /// The agent of the child task itself.
    fn child_agent(&self) -> Principal {
        Principal::agent(self.persona_id, "Linus", None, self.child.id)
    }
}

/// A run of a task, driven through its turns as the runtime and the session do: the prompts
/// delivered as `UserMessage` events, the agent's text as chunks, the turn markers, and the
/// phase events that start and end a turn.
struct Driver {
    pool: PgPool,
    task: TaskId,
    run: RunId,
    seq: u64,
    turn: u32,
}

impl Driver {
    /// A new run of `task` in `running`, the task `running` (`RunStarted`). The prompts queued
    /// on the task are delivered by [`Self::deliver`] in turn 1.
    async fn new(pool: &PgPool, task: TaskId) -> Self {
        let run = insert_run(pool, task).await;
        sqlx::query("UPDATE runs SET state = 'running' WHERE id = $1")
            .bind(run.as_uuid())
            .execute(pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        apply_task_event(
            &mut tx,
            task,
            TaskEvent::RunStarted,
            &Principal::system("test"),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let mut driver = Self {
            pool: pool.clone(),
            task,
            run,
            seq: 0,
            turn: 1,
        };
        driver
            .store(Kind::TurnStarted(wire::TurnStarted::default()))
            .await;
        driver
    }

    /// Stores one runtime event of the current turn with the next sequence number.
    async fn store(&mut self, kind: Kind) {
        self.seq += 1;
        let event = wire::Event {
            schema_version: 1,
            turn_id: format!("turn_{}", self.turn),
            kind: Some(kind),
            ..Default::default()
        };
        crate::transcript::testing::store_event(&self.pool, self.task, self.run, self.seq, event)
            .await
            .unwrap();
    }

    /// Delivers a queued message as the `UserMessage` event of the current turn, which marks it
    /// delivered.
    async fn deliver(&mut self, msg: &TaskMessageRow) {
        self.store(Kind::UserMessage(wire::UserMessage {
            prompt_id: msg.id.to_string(),
            author: Some(wire_author(&msg.author)),
            content: msg.content.clone(),
        }))
        .await;
    }

    /// The agent writes `text` in the current turn.
    async fn agent_text(&mut self, text: &str) {
        let message_id = format!("m_{}", self.seq + 1);
        self.store(Kind::AgentMessageChunk(wire::AgentMessageChunk {
            message_id,
            content: Some(ContentBlock::text(text)),
        }))
        .await;
    }

    /// A tool call of the current turn, completed: a turn without agent text.
    async fn tool_call(&mut self) {
        let tool_call_id = format!("tc_{}", self.seq + 1);
        self.store(Kind::ToolCall(wire::ToolCall {
            tool_call_id,
            title: "Read a file".to_string(),
            status: wire::ToolCallStatus::Completed as i32,
            ..Default::default()
        }))
        .await;
    }

    /// Ends the current turn: the `TurnEnded` event (`interrupted_by` names the board member
    /// who interrupted it, "" for none), then the phase that moves the run to `awaiting_input`
    /// and raises `TurnEnded` on the task.
    async fn end_turn(&mut self, interrupted_by: &str) {
        self.store(Kind::TurnEnded(wire::TurnEnded {
            stop_reason: wire::StopReason::EndTurn as i32,
            detail: String::new(),
            interrupted_by: interrupted_by.to_string(),
        }))
        .await;
        let mut tx = self.pool.begin().await.unwrap();
        apply_run_event(&mut tx, self.run, RunEvent::TurnEnded, &RunEnv::none())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    /// Starts the next turn of the same run: the phase back to `running`.
    async fn next_turn(&mut self) {
        self.turn += 1;
        let mut tx = self.pool.begin().await.unwrap();
        apply_run_event(&mut tx, self.run, RunEvent::TurnStarted, &RunEnv::none())
            .await
            .unwrap();
        tx.commit().await.unwrap();
        self.store(Kind::TurnStarted(wire::TurnStarted::default()))
            .await;
    }
}

/// The stored count of stalls in a row of `task`.
async fn stalls_in_a_row(pool: &PgPool, task: TaskId) -> i32 {
    sqlx::query_scalar("SELECT stalls_in_a_row FROM tasks WHERE id = $1")
        .bind(task.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The ids of the runs of `task`, oldest first.
async fn run_ids(pool: &PgPool, task: TaskId) -> Vec<Uuid> {
    sqlx::query_scalar("SELECT id FROM runs WHERE task_id = $1 ORDER BY number")
        .bind(task.as_uuid())
        .fetch_all(pool)
        .await
        .unwrap()
}

/// Continues the child with a message of its parent's agent and starts the next turn that
/// delivers it. "Continue in the open run": the message starts the next turn in the same run.
async fn continue_child(pool: &PgPool, fam: &Family, driver: &mut Driver) {
    let msg = queue_message(pool, fam.child.id, fam.parent_agent(), text("continue"))
        .await
        .unwrap();
    driver.next_turn().await;
    driver.deliver(&msg).await;
    assert_eq!(
        status_of(pool, fam.child.id).await,
        TaskStatus::Running,
        "the message starts the next turn"
    );
    assert_eq!(
        run_ids(pool, fam.child.id).await,
        [driver.run.as_uuid()],
        "the next turn is in the same run"
    );
}

/// Delivers every message of `task` without a transcript event, so a turn end is not blocked by
/// an undelivered message.
async fn deliver_all_messages(pool: &PgPool, task: TaskId) {
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(task.as_uuid())
        .execute(pool)
        .await
        .unwrap();
}

/// Reopens the completed `task` with a message of `author` and drives its next turn up to the
/// stored `TurnEnded` event, ready for the turn end to be applied in another transaction.
async fn reopen_and_reach_turn_end(pool: &PgPool, task: TaskId, author: Principal) -> Driver {
    let msg = queue_message(pool, task, author, text("continue"))
        .await
        .unwrap();
    let mut driver = Driver::new(pool, task).await;
    driver.deliver(&msg).await;
    driver.agent_text("Working on it.").await;
    driver
        .store(Kind::TurnEnded(wire::TurnEnded {
            stop_reason: wire::StopReason::EndTurn as i32,
            detail: String::new(),
            interrupted_by: String::new(),
        }))
        .await;
    driver
}

/// Applies the turn end of `driver`'s run in a spawned transaction, as the session does. The
/// transaction holds the run row and then waits for the parent's task row when the stall tells
/// the parent.
fn spawn_turn_end(pool: &PgPool, driver: &Driver) -> tokio::task::JoinHandle<()> {
    let pool = pool.clone();
    let run = driver.run;
    tokio::spawn(async move {
        let mut tx = pool.begin().await.unwrap();
        apply_run_event(&mut tx, run, RunEvent::TurnEnded, &RunEnv::none())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    })
}

#[tokio::test]
async fn a_turn_end_with_nothing_open_counts_a_stall() {
    // "Agent just stops": the turn ends without a Completion, a request or a subtask; the count
    // of stalls in a row is stored on the task.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.agent_text("I created the module.").await;
    driver.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1);
}

#[tokio::test]
async fn a_turn_that_answered_a_board_member_is_no_stall() {
    // "Board member talks to the child": a board member and the parent's agent each queued a
    // message, both are delivered in one turn, and that turn ends without a Completion: no
    // stall, and the count starts again.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.end_turn("").await;
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1);
    let from_human = queue_message(&pool, fam.child.id, human(), text("How far are you?"))
        .await
        .unwrap();
    let from_parent = queue_message(&pool, fam.child.id, fam.parent_agent(), text("Finish it"))
        .await
        .unwrap();
    driver.next_turn().await;
    driver.deliver(&from_human).await;
    driver.deliver(&from_parent).await;
    driver.agent_text("Almost done.").await;
    driver.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        0,
        "a wait for another reason starts the count again"
    );
}

#[tokio::test]
async fn a_turn_started_only_by_a_request_decision_stalls() {
    // Design D2, "Answers": the answer to a question has the author `request.decided`, not a
    // person, so a turn started only by the decision stalls when it ends without a Completion.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    let (question, _) = raise_question(
        &pool,
        Raise {
            task_id: fam.child.id,
            run_id: None,
            actor: &fam.child_agent(),
            blocking: true,
        },
        df_core::QuestionSpec::text_question("Keep it?"),
        Addressee::Human,
    )
    .await
    .unwrap();
    driver.end_turn("").await;
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        0,
        "the pending question is no stall"
    );
    // The board member answers: the decision queues a `request.decided` message and the request
    // is no longer pending.
    decide(DecisionInput {
        pool: &pool,
        types: &ApprovalTypes::builtin(),
        request_id: question.id,
        decider: &human(),
        roles: &[],
        decision: Decision::Answer(df_core::QuestionAnswer::Text("yes".to_string())),
        addressee: None,
    })
    .await
    .unwrap();
    let decided = list_undelivered_messages(&pool, fam.child.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        decided.author,
        Principal::system(system_reason::REQUEST_DECIDED)
    );
    driver.next_turn().await;
    driver.deliver(&decided).await;
    driver.agent_text("Done now.").await;
    driver.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        1,
        "a request decision is not a human author"
    );
    assert_eq!(
        system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED)
            .await
            .len(),
        1,
        "the stall tells the parent"
    );
}

#[tokio::test]
async fn a_turn_started_only_by_a_forge_event_stalls() {
    // Design D2, "Forge events": a review or comment on the pull request has the author
    // `webhook`, not a board member, so a turn started only by it stalls.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.end_turn("").await;
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1);
    let event = queue_message(
        &pool,
        fam.child.id,
        Principal::system(system_reason::WEBHOOK),
        text("carol requested changes"),
    )
    .await
    .unwrap();
    driver.next_turn().await;
    driver.deliver(&event).await;
    driver.agent_text("Addressing the review.").await;
    driver.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        2,
        "a forge event is not a human author"
    );
    assert_eq!(
        system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED)
            .await
            .len(),
        2,
        "both stalls tell the parent"
    );
}

#[tokio::test]
async fn a_resumed_turn_counts_as_answering_what_the_turn_before_answered() {
    // "Resumed after a rate limit": the turn that answered a board member hits a rate limit, the
    // next run starts with only the `run.resumed` prompt, and its turn end is no stall.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut first = Driver::new(&pool, fam.child.id).await;
    first.deliver(&fam.assignment).await;
    first.end_turn("").await;
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1);
    // The next turn answers a board member and hits a rate limit: the run ends, no turn end.
    let msg = queue_message(&pool, fam.child.id, human(), text("Status?"))
        .await
        .unwrap();
    first.next_turn().await;
    first.deliver(&msg).await;
    first.agent_text("Working on it.").await;
    end_run(
        &pool,
        &RunEnd::failure(first.run, RunOutcome::RateLimited, "slow down"),
        &RunEnv::none(),
    )
    .await
    .unwrap();
    assert_eq!(
        status_of(&pool, fam.child.id).await,
        TaskStatus::RateLimited
    );
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        1,
        "a rate limit leaves the count"
    );
    // The resumed run starts with only the `run.resumed` prompt.
    let mut tx = pool.begin().await.unwrap();
    assert!(queue_resume_prompt_tx(&mut tx, fam.child.id).await.unwrap());
    tx.commit().await.unwrap();
    let resume = list_undelivered_messages(&pool, fam.child.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(resume.author, Principal::system(system_reason::RUN_RESUMED));
    let mut resumed = Driver::new(&pool, fam.child.id).await;
    resumed.deliver(&resume).await;
    resumed.agent_text("Done now.").await;
    resumed.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        0,
        "the resumed turn answers what the turn before it answered"
    );
}

#[tokio::test]
async fn an_interrupted_turn_is_no_stall() {
    // "Interrupted turn": the `TurnEnded` event names the board member who interrupted the turn.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.end_turn("").await;
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1);
    continue_child(&pool, &fam, &mut driver).await;
    driver.agent_text("Half done.").await;
    driver.end_turn("Ada").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 0);
}

#[tokio::test]
async fn a_pending_request_is_no_stall() {
    // "Pending request": a question or an approval request of the task is pending, blocking or
    // not, when its turn ends.
    for kind in ["question", "approval"] {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let fam = family(&pool).await;
        let mut driver = Driver::new(&pool, fam.child.id).await;
        driver.deliver(&fam.assignment).await;
        driver.end_turn("").await;
        assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1, "{kind}");
        let agent = fam.child_agent();
        let raise = Raise {
            task_id: fam.child.id,
            run_id: None,
            actor: &agent,
            blocking: false,
        };
        if kind == "question" {
            raise_question(
                &pool,
                raise,
                df_core::QuestionSpec::text_question("Should I continue?"),
                Addressee::Human,
            )
            .await
            .unwrap();
        } else {
            raise_approval(
                &pool,
                &ApprovalTypes::builtin(),
                raise,
                crate::create_issue::CREATE_ISSUE,
                serde_json::json!({ "title": "A new issue" }),
                "the user asked",
            )
            .await
            .unwrap();
        }
        continue_child(&pool, &fam, &mut driver).await;
        driver.end_turn("").await;
        assert_eq!(
            status_of(&pool, fam.child.id).await,
            TaskStatus::Waiting,
            "{kind}"
        );
        assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 0, "{kind}");
    }
}

#[tokio::test]
async fn a_child_that_waits_for_a_human_tells_its_parent_nothing() {
    // "Child waits for a human" (task-delegation, "Parent wakes when a child ends"): the child
    // asks a blocking question to a human, its turn ends and its run later ends blocked. The
    // parent receives no message, neither `task.child_ended` nor `task.child_stalled`.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    raise_question(
        &pool,
        Raise {
            task_id: fam.child.id,
            run_id: None,
            actor: &fam.child_agent(),
            blocking: true,
        },
        df_core::QuestionSpec::text_question("May I push the branch?"),
        Addressee::Human,
    )
    .await
    .unwrap();
    driver.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 0);

    end_run(
        &pool,
        &RunEnd::failure(driver.run, RunOutcome::Blocked, "waiting for the answer"),
        &RunEnv::none(),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Blocked);
    for reason in [system_reason::CHILD_ENDED, system_reason::CHILD_STALLED] {
        assert!(
            system_messages(&pool, fam.parent.id, reason)
                .await
                .is_empty(),
            "{reason}"
        );
    }
}

#[tokio::test]
async fn an_open_subtask_is_no_stall_and_a_finished_one_leaves_a_stall() {
    // "Open subtask": the turn of the child ends while its subtask is open. "Finished
    // subtasks": the turn that the subtask's `task.child_ended` message started ends without a
    // Completion and stalls.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let (grandchild, g_assignment) = create_task(
        &pool,
        NewTask {
            created_by: Principal::agent(fam.persona_id, "Linus", None, fam.child.id),
            parent_id: Some(fam.child.id),
            ..new_task(fam.project_id, fam.persona_id, Some("Grandchild"))
        },
    )
    .await
    .unwrap();
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        0,
        "the open subtask blocks the stall"
    );
    // The subtask completes: its `task.child_ended` message starts the next turn of the child.
    let g_run = insert_run(&pool, grandchild.id).await;
    sqlx::query("UPDATE runs SET state = 'running' WHERE id = $1")
        .bind(g_run.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    crate::transcript::testing::store_event(
        &pool,
        grandchild.id,
        g_run,
        1,
        wire::Event {
            schema_version: 1,
            turn_id: "turn_1".to_string(),
            kind: Some(Kind::UserMessage(wire::UserMessage {
                prompt_id: g_assignment.id.to_string(),
                author: Some(wire_author(&g_assignment.author)),
                content: g_assignment.content.clone(),
            })),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    end_run(
        &pool,
        &RunEnd::failure(g_run, RunOutcome::Completed, ""),
        &RunEnv::none(),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&pool, grandchild.id).await, TaskStatus::Completed);
    let ended = list_undelivered_messages(&pool, fam.child.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        ended.author,
        Principal::system(system_reason::CHILD_ENDED),
        "the completion of the subtask queues its message on the child"
    );
    driver.next_turn().await;
    driver.deliver(&ended).await;
    driver.agent_text("All subtasks are done.").await;
    driver.end_turn("").await;
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(
        stalls_in_a_row(&pool, fam.child.id).await,
        1,
        "no subtask is open any more, and the `task.child_ended` message has a system author"
    );
}

#[tokio::test]
async fn the_parent_is_told_of_two_stalls_and_the_third_waits_for_a_person() {
    // "Third stall": the parent receives two `task.child_stalled` messages and no third one, the
    // count reaches three and `list_task_items` reports the task as needing you. Each continue
    // starts the next turn in the same run ("Continue in the open run", asserted in
    // `continue_child`).
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    for stall in 1..=3 {
        driver.end_turn("").await;
        assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, stall);
        assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
        if stall < 3 {
            continue_child(&pool, &fam, &mut driver).await;
        }
    }
    let messages = system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED).await;
    assert_eq!(messages.len(), 2);
    assert!(messages[0].contains("Stall 1 of 3"), "{}", messages[0]);
    assert!(messages[1].contains("Stall 2 of 3"), "{}", messages[1]);
    let items = crate::task_views::list_task_items(&pool, &TaskFilter::default())
        .await
        .unwrap();
    let item = items
        .iter()
        .find(|item| item.id == fam.child.id.as_uuid())
        .expect("the child is listed");
    assert!(item.needs_you, "a stalled child needs you");
}

#[tokio::test]
async fn the_parent_is_told_with_the_last_text_of_the_child() {
    // "Last text": the message names the child, the number of the stall and what the parent can
    // do, and quotes the last text of the child's agent as text of another agent.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver
        .agent_text("The parser is done. Next I would write the tests.")
        .await;
    driver.end_turn("").await;
    let messages = system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED).await;
    assert_eq!(messages.len(), 1);
    let message = &messages[0];
    let key = fam.child.key.to_string();
    assert!(
        message.starts_with(&format!(
            "{key} \"Child\" stopped without calling complete_task"
        )),
        "{message}"
    );
    assert!(message.contains("Stall 1 of 3 in a row"), "{message}");
    assert!(
        message.contains("Continue it with send_message"),
        "{message}"
    );
    assert!(
        message.contains(&format!("Last text from the agent of {key}")),
        "{message}"
    );
    assert!(
        message.contains("> The parser is done. Next I would write the tests."),
        "{message}"
    );
}

#[tokio::test]
async fn a_turn_without_text_says_so() {
    // "Turn without text": the last turn consists only of tool calls; the message says that the
    // agent wrote no text and quotes no text of an earlier turn.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.tool_call().await;
    driver.end_turn("").await;
    let messages = system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED).await;
    assert_eq!(messages.len(), 1);
    let message = &messages[0];
    assert!(
        message.contains(&format!(
            "The agent of {} wrote no text in its last turn.",
            fam.child.key
        )),
        "{message}"
    );
    assert!(!message.contains("> "), "{message}");
}

#[tokio::test]
async fn the_end_of_the_idle_run_queues_no_message_and_the_next_stall_is_the_second() {
    // "Run ends later": the idle run of a stalled child ends after the keep-alive window; that
    // end queues no message and leaves the count. The stall of the next run is stall 2 of 3.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut first = Driver::new(&pool, fam.child.id).await;
    first.deliver(&fam.assignment).await;
    first.end_turn("").await;
    assert_eq!(
        system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED)
            .await
            .len(),
        1
    );
    end_run(
        &pool,
        &RunEnd::failure(first.run, RunOutcome::EndTurn, ""),
        &RunEnv::none(),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Waiting);
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1);
    assert_eq!(
        system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED)
            .await
            .len(),
        1,
        "the end of the idle run queues no message"
    );
    // The parent's agent sends "continue": a new run, whose turn ends in stall 2 of 3.
    let msg = queue_message(&pool, fam.child.id, fam.parent_agent(), text("continue"))
        .await
        .unwrap();
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Queued);
    let mut second = Driver::new(&pool, fam.child.id).await;
    second.deliver(&msg).await;
    second.agent_text("Still working.").await;
    second.end_turn("").await;
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 2);
    let messages = system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED).await;
    assert_eq!(messages.len(), 2);
    assert!(messages[1].contains("Stall 2 of 3"), "{}", messages[1]);
}

#[tokio::test]
async fn a_chat_as_parent_gets_the_message() {
    // "Chat as parent": the message is queued on the chat that created the child.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let (chat, _) = create_chat(
        &pool,
        NewChat {
            project_id,
            persona_id,
            author: human(),
            text: "Help me with the parser".to_string(),
        },
    )
    .await
    .unwrap();
    let (child, assignment) = create_task(
        &pool,
        NewTask {
            created_by: Principal::agent(persona_id, "Linus", None, chat.id),
            parent_id: Some(chat.id),
            ..new_task(project_id, persona_id, Some("Child"))
        },
    )
    .await
    .unwrap();
    let mut driver = Driver::new(&pool, child.id).await;
    driver.deliver(&assignment).await;
    driver.end_turn("").await;
    let messages = system_messages(&pool, chat.id, system_reason::CHILD_STALLED).await;
    assert_eq!(messages.len(), 1);
    assert!(
        messages[0].contains(&child.key.to_string()),
        "{}",
        messages[0]
    );
}

#[tokio::test]
async fn two_children_stalling_while_the_parent_is_in_a_turn_queue_two_messages() {
    // "Two children while the parent is in a turn": two messages are queued on the parent, which
    // stays in its turn; its next turn gets both.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let (second_child, second_assignment) = create_task(
        &pool,
        NewTask {
            created_by: fam.parent_agent(),
            parent_id: Some(fam.parent.id),
            ..new_task(fam.project_id, fam.persona_id, Some("Second child"))
        },
    )
    .await
    .unwrap();
    // The parent is in a turn: running with a connected run.
    let _parent_run = Driver::new(&pool, fam.parent.id).await;
    let mut first = Driver::new(&pool, fam.child.id).await;
    first.deliver(&fam.assignment).await;
    first.end_turn("").await;
    let mut second = Driver::new(&pool, second_child.id).await;
    second.deliver(&second_assignment).await;
    second.end_turn("").await;
    let messages = system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED).await;
    assert_eq!(messages.len(), 2);
    assert_eq!(
        status_of(&pool, fam.parent.id).await,
        TaskStatus::Running,
        "the parent stays in its turn"
    );
    let waiting = list_undelivered_messages(&pool, fam.parent.id)
        .await
        .unwrap()
        .into_iter()
        .filter(|m| m.author == Principal::system(system_reason::CHILD_STALLED))
        .count();
    assert_eq!(waiting, 2, "both messages wait for the parent's next turn");
}

#[tokio::test]
async fn an_archived_chat_is_not_told_of_a_stalled_child() {
    // "Final or archived parent", the archived chat (the final task parents are covered by the
    // df-core test `a_final_or_archived_parent_is_not_told`): no message is queued, and the
    // child stalls and counts either way.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let (chat, _) = create_chat(
        &pool,
        NewChat {
            project_id,
            persona_id,
            author: human(),
            text: "Help me with the parser".to_string(),
        },
    )
    .await
    .unwrap();
    let (child, assignment) = create_task(
        &pool,
        NewTask {
            created_by: Principal::agent(persona_id, "Linus", None, chat.id),
            parent_id: Some(chat.id),
            ..new_task(project_id, persona_id, Some("Child"))
        },
    )
    .await
    .unwrap();
    set_status_for_test(&pool, chat.id, TaskStatus::Waiting).await;
    archive_chat(&pool, chat.id, human()).await.unwrap();
    let mut driver = Driver::new(&pool, child.id).await;
    driver.deliver(&assignment).await;
    driver.end_turn("").await;
    assert_eq!(
        system_messages(&pool, chat.id, system_reason::CHILD_STALLED)
            .await
            .len(),
        0
    );
    assert_eq!(stalls_in_a_row(&pool, child.id).await, 1);
}

#[tokio::test]
async fn a_message_committed_before_the_turn_end_is_no_stall() {
    // "Message queued as the turn ends", the message first: it is undelivered when the turn end
    // is applied, so the task stays running and does not stall.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.agent_text("Working.").await;
    driver
        .store(Kind::TurnEnded(wire::TurnEnded {
            stop_reason: wire::StopReason::EndTurn as i32,
            detail: String::new(),
            interrupted_by: String::new(),
        }))
        .await;
    // The message transaction holds the task row, as `queue_message_tx` does.
    let mut message_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(fam.child.id.as_uuid())
        .execute(&mut *message_tx)
        .await
        .unwrap();
    let turn_end = tokio::spawn({
        let pool = pool.clone();
        let run = driver.run;
        async move {
            let mut tx = pool.begin().await.unwrap();
            apply_run_event(&mut tx, run, RunEvent::TurnEnded, &RunEnv::none())
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;
    queue_message_tx(
        &mut message_tx,
        fam.child.id,
        fam.parent_agent(),
        text("continue"),
        None,
    )
    .await
    .unwrap();
    message_tx.commit().await.unwrap();
    turn_end.await.unwrap();
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Running);
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 0);
    assert_eq!(
        system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED)
            .await
            .len(),
        0
    );
    assert_eq!(
        list_undelivered_messages(&pool, fam.child.id)
            .await
            .unwrap()
            .len(),
        1,
        "the message starts the next turn"
    );
}

#[tokio::test]
async fn a_message_queued_while_the_turn_end_commits_find_the_parent_already_told() {
    // "Message queued as the turn ends", the turn end first: the stall is counted and the parent
    // told; the message queued meanwhile starts the next turn of the child.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.agent_text("Working.").await;
    driver
        .store(Kind::TurnEnded(wire::TurnEnded {
            stop_reason: wire::StopReason::EndTurn as i32,
            detail: String::new(),
            interrupted_by: String::new(),
        }))
        .await;
    // The turn end holds the run row, then the task row (ADR-0055).
    let mut turn_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM runs WHERE id = $1 FOR UPDATE")
        .bind(driver.run.as_uuid())
        .execute(&mut *turn_tx)
        .await
        .unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(fam.child.id.as_uuid())
        .execute(&mut *turn_tx)
        .await
        .unwrap();
    let message = tokio::spawn({
        let pool = pool.clone();
        let child = fam.child.id;
        let author = fam.parent_agent();
        async move {
            let mut tx = pool.begin().await.unwrap();
            queue_message_tx(&mut tx, child, author, text("continue"), None)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;
    apply_run_event(
        &mut turn_tx,
        driver.run,
        RunEvent::TurnEnded,
        &RunEnv::none(),
    )
    .await
    .unwrap();
    turn_tx.commit().await.unwrap();
    message.await.unwrap();
    assert_eq!(stalls_in_a_row(&pool, fam.child.id).await, 1);
    let messages = system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED).await;
    assert_eq!(messages.len(), 1, "the parent was already told");
    assert!(messages[0].contains("Stall 1 of 3"), "{}", messages[0]);
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Running);
    assert_eq!(
        list_undelivered_messages(&pool, fam.child.id)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_stall_and_a_subtree_cancel_do_not_deadlock() {
    // A stall holds the child's run row and then locks the child's and the parent's task rows. A
    // subtree cancel locks the run rows of the whole subtree before any task row, so it waits for
    // the turn end while it holds no task row (design D1, "Locks"): both transactions commit.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let mut driver = Driver::new(&pool, fam.child.id).await;
    driver.deliver(&fam.assignment).await;
    driver.agent_text("Working.").await;
    driver
        .store(Kind::TurnEnded(wire::TurnEnded {
            stop_reason: wire::StopReason::EndTurn as i32,
            detail: String::new(),
            interrupted_by: String::new(),
        }))
        .await;
    let mut turn_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM runs WHERE id = $1 FOR UPDATE")
        .bind(driver.run.as_uuid())
        .execute(&mut *turn_tx)
        .await
        .unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(fam.child.id.as_uuid())
        .execute(&mut *turn_tx)
        .await
        .unwrap();
    let cancel = tokio::spawn({
        let pool = pool.clone();
        let parent = fam.parent.id;
        async move { cancel_task(&pool, parent, human()).await }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;
    apply_run_event(
        &mut turn_tx,
        driver.run,
        RunEvent::TurnEnded,
        &RunEnv::none(),
    )
    .await
    .unwrap();
    turn_tx.commit().await.unwrap();
    cancel.await.unwrap().unwrap();
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Cancelled);
    assert_eq!(status_of(&pool, fam.parent.id).await, TaskStatus::Cancelled);
}

/// A grandchild of `fam`'s parent, below `fam`'s child, with its assignment delivered.
async fn grandchild(pool: &PgPool, fam: &Family) -> TaskRow {
    let (task, _) = create_task(
        pool,
        NewTask {
            created_by: Principal::agent(fam.persona_id, "Linus", None, fam.child.id),
            parent_id: Some(fam.child.id),
            ..new_task(fam.project_id, fam.persona_id, Some("Grandchild"))
        },
    )
    .await
    .unwrap();
    deliver_all_messages(pool, task.id).await;
    task
}

#[tokio::test]
async fn a_subtree_cancel_retries_when_a_completed_child_reopens_and_stalls() {
    // Design D1, "Locks": the cancel's first read sees the completed child, so the
    // child's run row is not in the locked set. A message reopens the child and its next turn
    // ends in a stall, which holds the child's run row and waits for the parent's task row. The
    // cancel rolls back and retries instead of locking the run row while it holds task rows:
    // both transactions commit, no deadlock.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    deliver_all_messages(&pool, fam.child.id).await;
    set_status_for_test(&pool, fam.child.id, TaskStatus::Completed).await;

    // The holder pauses the cancel between its first read and the locks, on the parent's row.
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(fam.parent.id.as_uuid())
        .execute(&mut *holder)
        .await
        .unwrap();
    let cancel = tokio::spawn({
        let pool = pool.clone();
        let parent = fam.parent.id;
        async move { cancel_task(&pool, parent, human()).await }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;

    // A message of the parent's agent reopens the child; its next turn ends in a stall.
    let driver = reopen_and_reach_turn_end(&pool, fam.child.id, fam.parent_agent()).await;
    let stall = spawn_turn_end(&pool, &driver);
    // The cancel and the stall queue behind the holder on the parent's row; the cancel first.
    df_test_postgres::wait_for_lock_waits(&pool, 2).await;
    holder.commit().await.unwrap();

    let (cancelled, stalled) = tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(cancel, stall)
    })
    .await
    .expect("no deadlock");
    cancelled.unwrap().unwrap();
    stalled.unwrap();

    assert_eq!(status_of(&pool, fam.parent.id).await, TaskStatus::Cancelled);
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Cancelled);
}

#[tokio::test]
async fn a_mark_done_retries_when_a_completed_grandchild_reopens_and_stalls() {
    // Design D1, "Locks", the mark-done close: the first read sees the completed
    // grandchild, a message reopens it and its next turn ends in a stall that waits for the
    // middle task's row. The close rolls back and retries instead of locking the grandchild's
    // run row while it holds task rows: both transactions commit, no deadlock. The stall tells
    // the middle task, not the root, so the root stays markable for the retry.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    let grandchild = grandchild(&pool, &fam).await;
    set_status_for_test(&pool, fam.parent.id, TaskStatus::Waiting).await;
    set_status_for_test(&pool, fam.child.id, TaskStatus::Waiting).await;
    set_status_for_test(&pool, grandchild.id, TaskStatus::Completed).await;

    // The holder pauses the close between its first read and the locks, on the middle task's
    // row, which the stall's message to its parent waits for too.
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(fam.child.id.as_uuid())
        .execute(&mut *holder)
        .await
        .unwrap();
    let marked = tokio::spawn({
        let pool = pool.clone();
        let root = fam.parent.id;
        async move { mark_task_done(&pool, root, &HashMap::new(), true, human()).await }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;

    // A message of the middle task's agent reopens the grandchild; its turn ends in a stall.
    let child_agent = Principal::agent(fam.persona_id, "Linus", None, fam.child.id);
    let driver = reopen_and_reach_turn_end(&pool, grandchild.id, child_agent).await;
    let stall = spawn_turn_end(&pool, &driver);
    df_test_postgres::wait_for_lock_waits(&pool, 2).await;
    holder.commit().await.unwrap();

    let (marked, stalled) = tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(marked, stall)
    })
    .await
    .expect("no deadlock");
    marked.unwrap().unwrap();
    stalled.unwrap();

    assert_eq!(status_of(&pool, fam.parent.id).await, TaskStatus::Completed);
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Cancelled);
    assert_eq!(status_of(&pool, grandchild.id).await, TaskStatus::Cancelled);
}

#[tokio::test]
async fn a_merge_recording_retries_when_a_child_reopens_between_the_lock_passes() {
    // Design D1, "Locks", the two-pass merge path: the first pass (lock_task_status)
    // sees the completed child, a message reopens it and its next turn ends in a stall that
    // waits for the parent's row the recording holds. The second pass must check the locked set
    // instead of locking the child's run row while it holds task rows: the recording rolls back
    // and retries, and both transactions commit, no deadlock.
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fam = family(&pool).await;
    sqlx::query(
        "UPDATE tasks SET status = 'in_review', pr_number = 7, pr_url = 'https://forge/pr/7'
         WHERE id = $1",
    )
    .bind(fam.parent.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    deliver_all_messages(&pool, fam.child.id).await;
    set_status_for_test(&pool, fam.child.id, TaskStatus::Completed).await;

    // The first pass locks the parent's rows only: the child is final.
    let mut recording = pool.begin().await.unwrap();
    let (status, lock) = lock_task_status(&mut recording, fam.parent.id)
        .await
        .unwrap();
    assert_eq!(status, Some(TaskStatus::InReview));

    // A message of the parent's agent reopens the child; its next turn ends in a stall that
    // waits for the parent's row the recording holds.
    let driver = reopen_and_reach_turn_end(&pool, fam.child.id, fam.parent_agent()).await;
    let stall = spawn_turn_end(&pool, &driver);
    df_test_postgres::wait_for_lock_wait(&pool).await;

    // The second pass checks the locked set instead of locking again: the reopened child is
    // outside it, so the recording must roll back and retry rather than lock the child's run
    // row while it holds the parent's task row.
    let actor = Principal::system(MERGED_REASON);
    let err = complete_on_merge_locked_tx(
        &mut recording,
        fam.parent.id,
        "alice",
        &actor,
        &HashMap::new(),
        &lock,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, DbError::SubtreeChanged), "{err:?}");
    recording.rollback().await.unwrap();
    stall.await.unwrap();

    // The retry sees the open child at the first read, so its run row is locked before any task
    // row: both transactions commit, no deadlock.
    let mut retry = pool.begin().await.unwrap();
    let (_, lock) = lock_task_status(&mut retry, fam.parent.id).await.unwrap();
    let applied = complete_on_merge_locked_tx(
        &mut retry,
        fam.parent.id,
        "alice",
        &actor,
        &HashMap::new(),
        &lock,
    )
    .await
    .unwrap();
    retry.commit().await.unwrap();
    assert!(applied);
    assert_eq!(status_of(&pool, fam.parent.id).await, TaskStatus::Completed);
    assert_eq!(status_of(&pool, fam.child.id).await, TaskStatus::Cancelled);
    assert_eq!(
        system_messages(&pool, fam.parent.id, system_reason::CHILD_STALLED)
            .await
            .len(),
        1,
        "the stall committed and told the parent"
    );
}
