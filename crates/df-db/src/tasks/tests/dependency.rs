//! Tests of creating tasks with a parent, a creator and dependencies, and of the messages and
//! release rules of a task that waits for them.

use std::collections::HashMap;

use df_core::task_transition::{DoneBy, TaskEvent};
use df_core::task_waits::DependencyProblem;
use df_core::{DependencyKind, PersonaId, ProjectId, TaskId, TaskKey, TaskStatus, UserId};
use sqlx::PgPool;

use super::*;
use super::{
    child_ended_messages, completed_run_ended, failed_run_ended, human, insert_run, new_task,
    seed_project_and_persona, text,
};
use crate::task_events::apply_task_event;

struct Env {
    pool: PgPool,
    project: ProjectId,
    persona: PersonaId,
}

async fn env() -> Env {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    Env {
        pool,
        project,
        persona,
    }
}

fn depends_on(key: &str, kind: DependencyKind) -> NewDependency {
    NewDependency {
        key: key.parse().unwrap(),
        kind,
    }
}

impl Env {
    async fn create(&self, depends_on: Vec<NewDependency>) -> Result<TaskRow, DbError> {
        let input = NewTask {
            depends_on,
            ..new_task(self.project, self.persona, Some("T"))
        };
        create_task(&self.pool, input).await.map(|(task, _)| task)
    }

    async fn set_times(&self, task: TaskId, completed: bool, done: bool) {
        sqlx::query(
            "UPDATE tasks SET first_completed_at = CASE WHEN $2 THEN now() END,
                 first_done_at = CASE WHEN $3 THEN now() END WHERE id = $1",
        )
        .bind(task.as_uuid())
        .bind(completed)
        .bind(done)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        get_task(&self.pool, task).await.unwrap().unwrap().status
    }

    async fn task_count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM tasks")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// A task of the project with `parent` as its parent and `depends_on`.
    async fn child(&self, parent: TaskId, depends_on: Vec<NewDependency>) -> TaskRow {
        let input = NewTask {
            created_by: Principal::agent(self.persona, "Linus", None, parent),
            parent_id: Some(parent),
            depends_on,
            ..new_task(self.project, self.persona, Some("Child"))
        };
        create_task(&self.pool, input).await.unwrap().0
    }

    /// Makes the assignment prompt of `task` delivered and sets its status.
    async fn settle(&self, task: &TaskRow, status: TaskStatus) {
        let prompts = list_undelivered_messages(&self.pool, task.id)
            .await
            .unwrap();
        let run = insert_run(&self.pool, task.id).await;
        for prompt in prompts {
            mark_prompt_delivered(&self.pool, task.id, prompt.id, run)
                .await
                .unwrap();
        }
        crate::task_events::set_status_for_test(&self.pool, task.id, status).await;
    }

    /// Ends a run of `task` as completed, like the agent channel does when the run report arrives.
    async fn end_run_completed(&self, task: TaskId) {
        let run_id = insert_run(&self.pool, task).await;
        let mut tx = self.pool.begin().await.unwrap();
        apply_task_event(
            &mut tx,
            task,
            completed_run_ended(run_id),
            &Principal::system("test"),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn a_task_with_an_unsatisfied_dependency_awaits_it_and_keeps_both_dependencies() {
    let env = env().await;
    let first = env.create(Vec::new()).await.unwrap();
    let second = env.create(Vec::new()).await.unwrap();
    env.set_times(second.id, false, true).await;

    let waiting = env
        .create(vec![
            depends_on("DF-1", DependencyKind::Completion),
            depends_on("DF-2", DependencyKind::Done),
        ])
        .await
        .unwrap();

    assert_eq!(waiting.status, TaskStatus::AwaitingDependencies);
    let stored: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT depends_on_task_id, kind FROM task_dependencies WHERE task_id = $1 ORDER BY kind",
    )
    .bind(waiting.id.as_uuid())
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(
        stored,
        [
            (first.id.as_uuid(), "completion".to_string()),
            (second.id.as_uuid(), "done".to_string())
        ]
    );
    // The assignment prompt is queued already; the first run receives it.
    let prompts = list_undelivered_messages(&env.pool, waiting.id)
        .await
        .unwrap();
    assert_eq!(prompts.len(), 1);
}

#[tokio::test]
async fn satisfied_dependencies_queue_the_task() {
    let env = env().await;
    let completed = env.create(Vec::new()).await.unwrap();
    env.set_times(completed.id, true, false).await;
    let done = env.create(Vec::new()).await.unwrap();
    env.set_times(done.id, true, true).await;

    let queued = env
        .create(vec![
            depends_on("DF-1", DependencyKind::Completion),
            depends_on("DF-2", DependencyKind::Done),
        ])
        .await
        .unwrap();
    assert_eq!(queued.status, TaskStatus::Queued);

    // Completed is not done: a `done` dependency waits.
    let waiting = env
        .create(vec![depends_on("DF-1", DependencyKind::Done)])
        .await
        .unwrap();
    assert_eq!(waiting.status, TaskStatus::AwaitingDependencies);
}

#[tokio::test]
async fn invalid_dependencies_reject_the_creation_naming_the_key() {
    let env = env().await;
    env.create(Vec::new()).await.unwrap();
    let other: ProjectKey = "OPS".parse().unwrap();
    let (ops, other_persona) = seed_project_and_persona(&env.pool, &other, "Reviewer")
        .await
        .unwrap();
    create_task(&env.pool, new_task(ops, other_persona, Some("Elsewhere")))
        .await
        .unwrap();

    for (dependencies, offending, problem) in [
        (
            vec![depends_on("DF-999", DependencyKind::Completion)],
            "DF-999",
            DependencyProblem::Unknown,
        ),
        (
            vec![depends_on("OPS-1", DependencyKind::Completion)],
            "OPS-1",
            DependencyProblem::Unknown,
        ),
        (
            vec![
                depends_on("DF-1", DependencyKind::Completion),
                depends_on("DF-1", DependencyKind::Done),
            ],
            "DF-1",
            DependencyProblem::Twice,
        ),
    ] {
        let before = env.task_count().await;
        let err = env.create(dependencies).await.unwrap_err();
        assert!(
            matches!(&err, DbError::InvalidDependency { key, problem: p } if key == offending && *p == problem),
            "{err}"
        );
        assert_eq!(env.task_count().await, before);
    }
    // The failed attempts left no gap in the numbering.
    let next = env.create(Vec::new()).await.unwrap();
    assert_eq!(next.key.to_string(), "DF-2");
}

// Scenario "Dependency on a sibling that waits for the parent" (`task-dependencies`, "Dependencies
// that can never be satisfied"): nothing is created and the numbering keeps no gap.
#[tokio::test]
async fn a_dependency_on_a_sibling_that_waits_for_the_parent_is_refused() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    // DF-2 waits for DF-1: `awaiting_dependencies` on a `completion` dependency.
    let sibling = env
        .create(vec![depends_on(
            &parent.key.to_string(),
            DependencyKind::Completion,
        )])
        .await
        .unwrap();
    assert_eq!(sibling.status, TaskStatus::AwaitingDependencies);

    let before = env.task_count().await;
    let input = NewTask {
        created_by: Principal::agent(env.persona, "Linus", None, parent.id),
        parent_id: Some(parent.id),
        depends_on: vec![depends_on(
            &sibling.key.to_string(),
            DependencyKind::Completion,
        )],
        ..new_task(env.project, env.persona, Some("Deadlock"))
    };
    let err = create_task(&env.pool, input).await.unwrap_err();
    assert!(
        matches!(&err, DbError::InvalidDependency { key, problem: DependencyProblem::WaitsForCaller } if key == &sibling.key.to_string()),
        "{err}"
    );
    assert_eq!(env.task_count().await, before);
    // The failed attempt left no gap in the numbering.
    let next = env.create(Vec::new()).await.unwrap();
    assert_eq!(next.key.to_string(), "DF-3");
}

// Scenario "Parent completed before": a satisfied dependency on the own parent task is allowed.
#[tokio::test]
async fn a_dependency_on_a_completed_parent_is_allowed() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    // The parent completed once and a message reopened it: it runs again.
    env.set_times(parent.id, true, false).await;
    env.settle(&parent, TaskStatus::Running).await;

    let input = NewTask {
        created_by: Principal::agent(env.persona, "Linus", None, parent.id),
        parent_id: Some(parent.id),
        depends_on: vec![depends_on(
            &parent.key.to_string(),
            DependencyKind::Completion,
        )],
        ..new_task(env.project, env.persona, Some("Child"))
    };
    let (child, _) = create_task(&env.pool, input).await.unwrap();
    assert_eq!(child.status, TaskStatus::Queued);
}

// Scenario "Finished subtask" (`task-dependencies`, "Waiting for another task"): a finished
// subtask adds no wait edge, so the dependency is allowed.
#[tokio::test]
async fn a_dependency_on_a_task_with_a_finished_subtask_is_allowed() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    let running = env.create(Vec::new()).await.unwrap();
    env.settle(&running, TaskStatus::Running).await;
    // DF-3 is a subtask of DF-2 that once awaited DF-1 and is cancelled now.
    let finished = env
        .child(
            running.id,
            vec![depends_on(
                &parent.key.to_string(),
                DependencyKind::Completion,
            )],
        )
        .await;
    cancel_task(&env.pool, finished.id, human()).await.unwrap();

    let input = NewTask {
        created_by: Principal::agent(env.persona, "Linus", None, parent.id),
        parent_id: Some(parent.id),
        depends_on: vec![depends_on(
            &running.key.to_string(),
            DependencyKind::Completion,
        )],
        ..new_task(env.project, env.persona, Some("Child"))
    };
    let (child, _) = create_task(&env.pool, input).await.unwrap();
    assert_eq!(child.status, TaskStatus::AwaitingDependencies);
}

// Scenario "Dependency on a task above the parent" (`task-dependencies`, "Dependencies that can
// never be satisfied"): through the real creation path the refusal names the problem and nothing
// is created.
#[tokio::test]
async fn a_dependency_on_a_task_above_the_parent_is_refused_at_creation() {
    let env = env().await;
    let grandparent = env.create(Vec::new()).await.unwrap();
    let parent = env.child(grandparent.id, Vec::new()).await;

    let before = env.task_count().await;
    let input = NewTask {
        created_by: Principal::agent(env.persona, "Linus", None, parent.id),
        parent_id: Some(parent.id),
        depends_on: vec![depends_on(
            &grandparent.key.to_string(),
            DependencyKind::Completion,
        )],
        ..new_task(env.project, env.persona, Some("Child"))
    };
    let err = create_task(&env.pool, input).await.unwrap_err();

    assert!(
        matches!(&err, DbError::InvalidDependency { key, problem: DependencyProblem::Above } if *key == grandparent.key.to_string()),
        "{err:?}"
    );
    assert_eq!(env.task_count().await, before, "no task is created");
}

// Scenario "Through an unfinished subtask" (`task-dependencies`, "Dependencies that can never be
// satisfied"): the target waits for the parent through its unfinished subtask, so the refusal
// names the problem and nothing is created.
#[tokio::test]
async fn a_dependency_through_an_unfinished_subtask_is_refused_at_creation() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    let target = env.create(Vec::new()).await.unwrap();
    env.settle(&target, TaskStatus::Running).await;
    // DF-2 (the target) is running; its subtask DF-3 waits for DF-1 (the future child's parent).
    let _subtask = env
        .child(
            target.id,
            vec![depends_on(
                &parent.key.to_string(),
                DependencyKind::Completion,
            )],
        )
        .await;

    let before = env.task_count().await;
    let input = NewTask {
        created_by: Principal::agent(env.persona, "Linus", None, parent.id),
        parent_id: Some(parent.id),
        depends_on: vec![depends_on(
            &target.key.to_string(),
            DependencyKind::Completion,
        )],
        ..new_task(env.project, env.persona, Some("Child"))
    };
    let err = create_task(&env.pool, input).await.unwrap_err();

    assert!(
        matches!(&err, DbError::InvalidDependency { key, problem: DependencyProblem::WaitsForCaller } if *key == target.key.to_string()),
        "{err:?}"
    );
    assert_eq!(env.task_count().await, before, "no task is created");
}

// Scenario "Failed target" (`task-dependencies`, "When a dependency is satisfied"): a run that
// ends failed does not satisfy a completion dependency, and the dependent stays waiting.
#[tokio::test]
async fn a_failed_run_leaves_the_dependent_waiting() {
    let env = env().await;
    let target = env.create(Vec::new()).await.unwrap();
    let dependent = env
        .create(vec![depends_on(
            &target.key.to_string(),
            DependencyKind::Completion,
        )])
        .await
        .unwrap();
    assert_eq!(dependent.status, TaskStatus::AwaitingDependencies);

    let run_id = insert_run(&env.pool, target.id).await;
    let mut tx = env.pool.begin().await.unwrap();
    apply_task_event(
        &mut tx,
        target.id,
        failed_run_ended(run_id),
        &Principal::system("test"),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(
        env.status(dependent.id).await,
        TaskStatus::AwaitingDependencies
    );
}

#[tokio::test]
async fn creator_and_parent_are_stored_and_read_back() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    let agent = Principal::agent(env.persona, "Linus", Some(RunId::new()), parent.id);
    let input = NewTask {
        created_by: agent.clone(),
        parent_id: Some(parent.id),
        ..new_task(env.project, env.persona, Some("Child"))
    };
    let (child, prompt) = create_task(&env.pool, input).await.unwrap();

    let loaded = get_task(&env.pool, child.id).await.unwrap().unwrap();
    assert_eq!(
        (loaded.created_by, loaded.parent_id),
        (agent, Some(parent.id))
    );
    // A prompt with a title from the creator has no hidden block.
    assert!(prompt.content.iter().all(|block| !block.hidden));
    let board = get_task(&env.pool, parent.id).await.unwrap().unwrap();
    assert_eq!(board.created_by, Principal::system("test"));
    assert_eq!(board.parent_id, None);
}

#[tokio::test]
async fn a_message_leaves_a_waiting_task_waiting_and_reopens_a_cancelled_one_as_waiting() {
    let env = env().await;
    env.create(Vec::new()).await.unwrap();
    let waiting = env
        .create(vec![depends_on("DF-1", DependencyKind::Completion)])
        .await
        .unwrap();

    queue_message(&env.pool, waiting.id, human(), text("use the new API"))
        .await
        .unwrap();
    assert_eq!(
        env.status(waiting.id).await,
        TaskStatus::AwaitingDependencies
    );

    cancel_task(&env.pool, waiting.id, human()).await.unwrap();
    assert_eq!(env.status(waiting.id).await, TaskStatus::Cancelled);
    queue_message(&env.pool, waiting.id, human(), text("still wanted"))
        .await
        .unwrap();
    assert_eq!(
        env.status(waiting.id).await,
        TaskStatus::AwaitingDependencies
    );
}

#[tokio::test]
async fn a_message_queues_a_task_that_ran_before_even_with_an_unsatisfied_dependency() {
    let env = env().await;
    env.create(Vec::new()).await.unwrap();
    let waiting = env
        .create(vec![depends_on("DF-1", DependencyKind::Completion)])
        .await
        .unwrap();
    insert_run(&env.pool, waiting.id).await;
    cancel_task(&env.pool, waiting.id, human()).await.unwrap();

    queue_message(&env.pool, waiting.id, human(), text("again"))
        .await
        .unwrap();
    assert_eq!(env.status(waiting.id).await, TaskStatus::Queued);
}

#[tokio::test]
async fn the_migration_converts_creators_to_principals() {
    let pool = df_test_postgres::empty_pool().await;
    let before = crate::MIGRATOR
        .iter()
        .find(|m| m.description.contains("task dependencies"))
        .map(|m| m.version - 1)
        .unwrap();
    crate::MIGRATOR.run_to(before, &pool).await.unwrap();
    let user = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, issuer, subject, display_name) VALUES ($1, 'i', 's', 'Ada')",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    let key: ProjectKey = "DF".parse().unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    for (number, created_by) in [(1_i64, Some(user)), (2, None)] {
        sqlx::query(
            "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id,
                 created_by)
             VALUES ($1, $2, $3, $4, 'T', 'user', $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(project.as_uuid())
        .bind(number)
        .bind(format!("DF-{number}"))
        .bind(persona.as_uuid())
        .bind(created_by)
        .execute(&pool)
        .await
        .unwrap();
    }

    crate::MIGRATOR.run(&pool).await.unwrap();

    let creators: Vec<(String, serde_json::Value)> =
        sqlx::query_as("SELECT key, created_by FROM tasks ORDER BY number")
            .fetch_all(&pool)
            .await
            .unwrap();
    let key = |s: &str| -> TaskKey { s.parse().unwrap() };
    assert_eq!(key(&creators[0].0).number(), 1);
    assert_eq!(
        serde_json::from_value::<Principal>(creators[0].1.clone()).unwrap(),
        Principal::human(UserId::from_uuid(user), "Ada")
    );
    assert_eq!(
        serde_json::from_value::<Principal>(creators[1].1.clone()).unwrap(),
        Principal::system("migration")
    );
}

#[tokio::test]
async fn marking_a_waiting_task_done_completes_it_without_a_run_and_releases_its_dependents() {
    let env = env().await;
    env.create(Vec::new()).await.unwrap();
    let waiting = env
        .create(vec![depends_on("DF-1", DependencyKind::Completion)])
        .await
        .unwrap();
    // No webhook is involved: a board member marks the target done by hand.
    let dependent = env
        .create(vec![depends_on("DF-2", DependencyKind::Done)])
        .await
        .unwrap();
    assert_eq!(dependent.status, TaskStatus::AwaitingDependencies);

    mark_task_done(&env.pool, waiting.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(env.status(waiting.id).await, TaskStatus::Completed);
    assert_eq!(env.status(dependent.id).await, TaskStatus::Queued);
    let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM runs WHERE task_id = $1")
        .bind(waiting.id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(runs, 0);
}

#[tokio::test]
async fn a_dependent_waits_for_all_its_dependencies() {
    let env = env().await;
    let first = env.create(Vec::new()).await.unwrap();
    env.create(Vec::new()).await.unwrap();
    env.settle(&first, TaskStatus::Waiting).await;
    let dependent = env
        .create(vec![
            depends_on("DF-1", DependencyKind::Done),
            depends_on("DF-2", DependencyKind::Done),
        ])
        .await
        .unwrap();

    mark_task_done(&env.pool, first.id, &HashMap::new(), true, human())
        .await
        .unwrap();
    assert_eq!(
        env.status(dependent.id).await,
        TaskStatus::AwaitingDependencies
    );
}

#[tokio::test]
async fn cancelling_a_waiting_task_discards_its_assignment_and_it_stays_cancelled_on_release() {
    let env = env().await;
    let target = env.create(Vec::new()).await.unwrap();
    env.settle(&target, TaskStatus::Waiting).await;
    let waiting = env
        .create(vec![depends_on("DF-1", DependencyKind::Done)])
        .await
        .unwrap();

    cancel_task(&env.pool, waiting.id, human()).await.unwrap();
    assert!(
        list_undelivered_messages(&env.pool, waiting.id)
            .await
            .unwrap()
            .is_empty()
    );

    mark_task_done(&env.pool, target.id, &HashMap::new(), true, human())
        .await
        .unwrap();
    assert_eq!(env.status(waiting.id).await, TaskStatus::Cancelled);
}

#[tokio::test]
async fn a_child_ending_wakes_the_parent_with_a_message_naming_the_waiting_dependents() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    env.settle(&parent, TaskStatus::InReview).await;
    let child = env.child(parent.id, Vec::new()).await;
    env.settle(&child, TaskStatus::InReview).await;
    let dependent = env
        .child(parent.id, vec![depends_on("DF-2", DependencyKind::Done)])
        .await;

    cancel_task(&env.pool, child.id, human()).await.unwrap();

    assert_eq!(env.status(parent.id).await, TaskStatus::Queued);
    let messages = child_ended_messages(&env.pool, parent.id).await;
    assert_eq!(messages.len(), 1);
    assert!(
        messages[0].contains("DF-2 \"Child\" was cancelled."),
        "{}",
        messages[0]
    );
    assert!(
        messages[0].contains("Still waiting on DF-2: DF-3"),
        "{}",
        messages[0]
    );
    assert_eq!(
        env.status(dependent.id).await,
        TaskStatus::AwaitingDependencies
    );
}

#[tokio::test]
async fn marking_a_child_done_wakes_the_parent() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    env.settle(&parent, TaskStatus::Waiting).await;
    let child = env.child(parent.id, Vec::new()).await;
    env.settle(&child, TaskStatus::InReview).await;

    mark_task_done(&env.pool, child.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    let messages = child_ended_messages(&env.pool, parent.id).await;
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("is done."), "{}", messages[0]);
}

#[tokio::test]
async fn a_parent_that_is_done_gets_no_message() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    env.settle(&parent, TaskStatus::Waiting).await;
    let child = env.child(parent.id, Vec::new()).await;
    env.settle(&child, TaskStatus::InReview).await;
    // A pull request keeps the child open when the parent is marked done (design D3).
    sqlx::query("UPDATE tasks SET pr_number = 5, pr_url = 'https://forge/pr/5' WHERE id = $1")
        .bind(child.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    mark_task_done(&env.pool, parent.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    cancel_task(&env.pool, child.id, human()).await.unwrap();

    assert!(child_ended_messages(&env.pool, parent.id).await.is_empty());
    assert_eq!(env.status(parent.id).await, TaskStatus::Completed);
}

#[tokio::test]
async fn the_dependent_is_released_when_its_creation_commits_first() {
    let env = env().await;
    let target = env.create(Vec::new()).await.unwrap();
    env.settle(&target, TaskStatus::Waiting).await;

    // The creation holds a share lock on the target while the board member marks it done.
    let mut creation = env.pool.begin().await.unwrap();
    let input = NewTask {
        depends_on: vec![depends_on("DF-1", DependencyKind::Done)],
        ..new_task(env.project, env.persona, Some("Dependent"))
    };
    let (dependent, _) = create_task_tx(&mut creation, input).await.unwrap();
    assert_eq!(dependent.status, TaskStatus::AwaitingDependencies);
    let pool = env.pool.clone();
    let event = tokio::spawn(async move {
        mark_task_done(&pool, target.id, &HashMap::new(), true, human()).await
    });
    df_test_postgres::wait_for_lock_wait(&env.pool).await;
    creation.commit().await.unwrap();
    event.await.unwrap().unwrap();

    assert_eq!(env.status(dependent.id).await, TaskStatus::Queued);
}

#[tokio::test]
async fn the_dependent_is_queued_at_creation_when_the_target_event_commits_first() {
    let env = env().await;
    let target = env.create(Vec::new()).await.unwrap();
    env.settle(&target, TaskStatus::Waiting).await;

    // The event holds the target's row lock while the dependent is created.
    let mut event = env.pool.begin().await.unwrap();
    apply_task_event(
        &mut event,
        target.id,
        TaskEvent::MarkedDone(DoneBy::Board),
        &human(),
    )
    .await
    .unwrap();
    let pool = env.pool.clone();
    let (project, persona) = (env.project, env.persona);
    let creation = tokio::spawn(async move {
        let input = NewTask {
            depends_on: vec![depends_on("DF-1", DependencyKind::Done)],
            ..new_task(project, persona, Some("Dependent"))
        };
        create_task(&pool, input).await
    });
    df_test_postgres::wait_for_lock_wait(&env.pool).await;
    event.commit().await.unwrap();
    let (dependent, _) = creation.await.unwrap().unwrap();

    assert_eq!(dependent.status, TaskStatus::Queued);
}

// Design D7: a creation locks the parent, the base task and the dependency targets in one
// statement ordered by id, like a closing or a cancelling does. Before the lock order was
// unified, a creation that locked the parent first and the target afterwards deadlocked with a
// cancelling of the tree above both that locked the target first; PostgreSQL aborted one side.
#[tokio::test]
async fn a_creation_depending_on_an_older_task_does_not_deadlock_with_a_subtree_cancelling() {
    let env = env().await;
    let root = env.create(Vec::new()).await.unwrap();
    // "Older" is the lower id: a cancelling locks the task rows by id. UUIDv7 orders by time,
    // ties go to random bits, so create until the target is the older one.
    let (target, parent) = loop {
        let target = env.child(root.id, Vec::new()).await;
        let parent = env.child(root.id, Vec::new()).await;
        if target.id < parent.id {
            break (target, parent);
        }
    };

    // The cancelling of the tree above both holds the older tasks' row locks, as
    // `cancel_subtree` does while it locks the tree by id.
    let mut cancelling = env.pool.begin().await.unwrap();
    for task in [&root, &target] {
        sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
            .bind(task.id.as_uuid())
            .execute(&mut *cancelling)
            .await
            .unwrap();
    }
    // The creation runs and waits for the target's lock.
    let pool = env.pool.clone();
    let (project, persona) = (env.project, env.persona);
    let (parent_id, target_key) = (parent.id, target.key.clone());
    let creation = tokio::spawn(async move {
        let input = NewTask {
            created_by: Principal::agent(persona, "Linus", None, parent_id),
            parent_id: Some(parent_id),
            depends_on: vec![NewDependency {
                key: target_key,
                kind: DependencyKind::Done,
            }],
            ..new_task(project, persona, Some("Subtask"))
        };
        create_task(&pool, input).await
    });
    df_test_postgres::wait_for_lock_wait(&env.pool).await;

    // The cancelling continues by id: it locks the parent and cancels the tree above both.
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(parent.id.as_uuid())
        .execute(&mut *cancelling)
        .await
        .unwrap();
    for task in [&root, &target, &parent] {
        sqlx::query("UPDATE tasks SET status = 'cancelled' WHERE id = $1")
            .bind(task.id.as_uuid())
            .execute(&mut *cancelling)
            .await
            .unwrap();
    }
    cancelling.commit().await.unwrap();

    // No deadlock: the creation finishes. The cancelled target satisfies no `done`
    // dependency, so the subtask waits for it.
    let (subtask, _) = creation.await.unwrap().unwrap();
    assert_eq!(subtask.status, TaskStatus::AwaitingDependencies);
    assert_eq!(subtask.parent_id, Some(parent.id));
}

#[tokio::test]
async fn a_run_completing_after_the_cancel_releases_no_dependent_and_wakes_the_parent_once() {
    let env = env().await;
    let parent = env.create(Vec::new()).await.unwrap();
    env.settle(&parent, TaskStatus::InReview).await;
    let child = env.child(parent.id, Vec::new()).await;
    env.settle(&child, TaskStatus::Running).await;
    let dependent = env
        .child(
            parent.id,
            vec![depends_on("DF-2", DependencyKind::Completion)],
        )
        .await;
    cancel_task(&env.pool, child.id, human()).await.unwrap();

    env.end_run_completed(child.id).await;

    assert_eq!(env.status(child.id).await, TaskStatus::Cancelled);
    assert_eq!(
        env.status(dependent.id).await,
        TaskStatus::AwaitingDependencies
    );
    assert_eq!(child_ended_messages(&env.pool, parent.id).await.len(), 1);
}
