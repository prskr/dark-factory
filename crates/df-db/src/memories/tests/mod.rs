//! Tests of the memory store: writes, protection, limits, reads, history and audit
//! (container-backed).

use std::time::Duration;

use df_core::memory::{MemoryId, MemoryReason, MemoryScope, MemoryText};
use df_core::{PersonaId, Principal, ProjectId, RunId, TaskId};
use serde_json::Value;
use sqlx::PgPool;

use super::*;
use crate::catalog::Actor;
use crate::tasks::tests::seed_project_and_persona;

mod context;
mod undo;

/// Project `DF` with the personas Linus and Woz, a task and a running run for each, and a board
/// member.
pub(super) struct Env {
    pub pool: PgPool,
    pub project: ProjectId,
    pub linus: Agent,
    pub woz: Agent,
    pub peter: Principal,
}

/// An agent of one run.
#[derive(Clone)]
pub(super) struct Agent {
    pub persona: PersonaId,
    pub task: TaskId,
    pub run: RunId,
    pub principal: Principal,
}

impl Env {
    pub(super) async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let (project, linus_persona) =
            seed_project_and_persona(&pool, &"DF".parse().unwrap(), "Linus")
                .await
                .unwrap();
        let woz_persona = add_persona(&pool, "Woz").await;
        let linus = agent(&pool, project, linus_persona, "Linus", 1).await;
        let woz = agent(&pool, project, woz_persona, "Woz", 1).await;
        let user = crate::users::upsert_user(&pool, "https://idp", "peter", "Peter Kurfer")
            .await
            .unwrap();
        Self {
            pool,
            project,
            linus,
            woz,
            peter: Principal::human(user, "Peter Kurfer"),
        }
    }

    /// Another run of the same task and persona as `of`.
    pub(super) async fn next_run(&self, of: &Agent, number: i32) -> Agent {
        sqlx::query("UPDATE runs SET state = 'succeeded' WHERE task_id = $1")
            .bind(of.task.as_uuid())
            .execute(&self.pool)
            .await
            .unwrap();
        let run = insert_run(&self.pool, of.task, number).await;
        Agent {
            run,
            principal: Principal::agent(of.persona, name_of(&of.principal), Some(run), of.task),
            ..of.clone()
        }
    }

    /// An agent of a new task of `persona`.
    pub(super) async fn agent_of_new_task(&self, persona: &Agent) -> Agent {
        let task = new_task(&self.pool, self.project, persona.persona).await;
        let run = insert_run(&self.pool, task, 1).await;
        Agent {
            task,
            run,
            principal: Principal::agent(
                persona.persona,
                name_of(&persona.principal),
                Some(run),
                task,
            ),
            persona: persona.persona,
        }
    }

    pub(super) fn peter(&self) -> Actor<'_> {
        Actor {
            principal: &self.peter,
            roles: &[],
        }
    }

    pub(super) fn visibility(&self, agent: &Agent) -> Visibility {
        Visibility {
            project: self.project,
            persona: agent.persona,
        }
    }

    /// Inserts `n` project memories of a human directly, to fill a scope.
    pub(super) async fn fill_project_scope(&self, n: i32) {
        sqlx::query(
            "INSERT INTO memories (project_id, summary, content, created_by_kind, updated_by_kind)
             SELECT $1, 'filler ' || g, 'content', 'agent', 'agent' FROM generate_series(1, $2) g",
        )
        .bind(self.project.as_uuid())
        .bind(n)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    pub(super) async fn fill_persona_scope(&self, persona: PersonaId, n: i32) {
        sqlx::query(
            "INSERT INTO memories (project_id, persona_id, summary, content, created_by_kind, updated_by_kind)
             SELECT $1, $2, 'filler ' || g, 'content', 'agent', 'agent' FROM generate_series(1, $3) g",
        )
        .bind(self.project.as_uuid())
        .bind(persona.as_uuid())
        .bind(n)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    pub(super) async fn count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM memories")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    pub(super) async fn audit_actions(&self) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT action FROM audit_log WHERE resource_type = 'memory' ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

fn name_of(principal: &Principal) -> String {
    match principal {
        Principal::Agent { display_name, .. } => display_name.clone(),
        other => panic!("{other:?}"),
    }
}

pub(super) fn text(summary: &str, content: &str) -> MemoryText {
    MemoryText::parse(summary, content).unwrap()
}

pub(super) fn agent_actor(agent: &Agent) -> Actor<'_> {
    Actor {
        principal: &agent.principal,
        roles: &[],
    }
}

async fn add_persona(pool: &PgPool, name: &str) -> PersonaId {
    let id = PersonaId::new();
    sqlx::query(
        "INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, harness, model, model_provider_id)
         VALUES ($1, $2, lower($2), lower($2) || '@example.org', '', 'claude-code', 'test-model',
                 (SELECT id FROM model_providers LIMIT 1))",
    )
    .bind(id.as_uuid())
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn new_task(pool: &PgPool, project: ProjectId, persona: PersonaId) -> TaskId {
    let (task, _) = crate::create_task(
        pool,
        crate::NewTask {
            project_id: project,
            persona_id: persona,
            title: Some("A task".into()),
            description: String::new(),
            issue_number: None,
            created_by: Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    task.id
}

async fn insert_run(pool: &PgPool, task: TaskId, number: i32) -> RunId {
    let run = RunId::new();
    sqlx::query("INSERT INTO runs (id, task_id, number) VALUES ($1, $2, $3)")
        .bind(run.as_uuid())
        .bind(task.as_uuid())
        .bind(number)
        .execute(pool)
        .await
        .unwrap();
    run
}

async fn agent(
    pool: &PgPool,
    project: ProjectId,
    persona: PersonaId,
    name: &str,
    number: i32,
) -> Agent {
    let task = new_task(pool, project, persona).await;
    let run = insert_run(pool, task, number).await;
    Agent {
        persona,
        task,
        run,
        principal: Principal::agent(persona, name, Some(run), task),
    }
}

pub(super) fn new_memory(
    project: ProjectId,
    persona: Option<PersonaId>,
    text: &MemoryText,
) -> NewMemory<'_> {
    NewMemory {
        project,
        persona,
        text,
        pinned: false,
    }
}

async fn remember(env: &Env, agent: &Agent, scope: MemoryScope, summary: &str) -> MemoryRow {
    let text = text(summary, "Retry it once.");
    let persona = (scope == MemoryScope::Persona).then_some(agent.persona);
    create(
        &env.pool,
        agent_actor(agent),
        &new_memory(env.project, persona, &text),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn an_agent_creates_a_memory_in_each_scope_with_its_run_as_author() {
    let env = Env::new().await;

    let project = remember(
        &env,
        &env.linus,
        MemoryScope::Project,
        "Test `foo` is flaky",
    )
    .await;
    let persona = remember(
        &env,
        &env.linus,
        MemoryScope::Persona,
        "I prefer small diffs",
    )
    .await;

    assert_eq!(project.scope, MemoryScope::Project);
    assert_eq!(project.persona_id, None);
    assert_eq!(persona.scope, MemoryScope::Persona);
    assert_eq!(persona.persona_id, Some(env.linus.persona));
    assert_ne!(project.id, persona.id);
    assert_eq!(project.created_by.kind, ProvenanceKind::Agent);
    assert_eq!(project.created_by.run_id, Some(env.linus.run.as_uuid()));
    assert_eq!(project.created_by.persona_name.as_deref(), Some("Linus"));
    assert_eq!(project.created_by.task_key.as_deref(), Some("DF-1"));
    assert_eq!(project.created_by.run_number, Some(1));
    assert_eq!(project.updated_by, project.created_by);
    assert_eq!(
        project.created_by.author().to_string(),
        "agent Linus (DF-1 run 1)"
    );
    assert!(!project.pinned);
}

#[tokio::test]
async fn a_board_member_creates_in_any_scope_and_pins_on_creation() {
    let env = Env::new().await;
    let t = text("Runner is cold", "25 minutes");

    let row = create(
        &env.pool,
        env.peter(),
        &NewMemory {
            pinned: true,
            ..new_memory(env.project, Some(env.woz.persona), &t)
        },
    )
    .await
    .unwrap();

    assert_eq!(row.scope, MemoryScope::Persona);
    assert_eq!(row.persona_id, Some(env.woz.persona));
    assert!(row.pinned);
    assert_eq!(row.created_by.kind, ProvenanceKind::Human);
    assert_eq!(row.created_by.user_name.as_deref(), Some("Peter Kurfer"));
}

#[tokio::test]
async fn an_agent_cannot_write_another_personas_scope_or_another_project() {
    let env = Env::new().await;
    let t = text("s", "c");

    let other_persona = create(
        &env.pool,
        agent_actor(&env.linus),
        &new_memory(env.project, Some(env.woz.persona), &t),
    )
    .await;
    let other_project = create(
        &env.pool,
        agent_actor(&env.linus),
        &new_memory(ProjectId::new(), None, &t),
    )
    .await;

    assert!(matches!(other_persona, Err(MemoryWriteError::Forbidden(_))));
    assert!(matches!(other_project, Err(MemoryWriteError::Forbidden(_))));
    assert_eq!(env.count().await, 0);
}

#[tokio::test]
async fn an_agent_replaces_summary_and_content_of_an_unprotected_memory_and_becomes_last_changer() {
    let env = Env::new().await;
    let created = remember(
        &env,
        &env.woz,
        MemoryScope::Project,
        "Release notes go to docs",
    )
    .await;
    let later = env.agent_of_new_task(&env.linus).await;

    let replaced = replace(
        &env.pool,
        agent_actor(&later),
        created.id,
        &text(
            "Release notes go to docs/content/releases",
            "Since 2026-11.",
        ),
    )
    .await
    .unwrap();

    assert_eq!(replaced.id, created.id);
    assert_eq!(replaced.scope, MemoryScope::Project);
    assert_eq!(
        replaced.summary,
        "Release notes go to docs/content/releases"
    );
    assert_eq!(replaced.content, "Since 2026-11.");
    assert_eq!(replaced.created_by, created.created_by);
    assert_eq!(
        replaced.updated_by.author().to_string(),
        "agent Linus (DF-3 run 1)"
    );
    assert!(replaced.updated_at >= created.updated_at);
    assert_eq!(
        df_core::memory::AuthorLine::new(
            &replaced.updated_by.author(),
            &replaced.created_by.author()
        )
        .to_string(),
        "agent Linus (DF-3 run 1), created by agent Woz (DF-2 run 1)"
    );
}

#[tokio::test]
async fn an_agent_deletes_an_unprotected_memory_and_the_history_keeps_its_last_state() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Persona, "Old fact").await;

    delete(
        &env.pool,
        agent_actor(&env.linus),
        created.id,
        Some(&MemoryReason::parse("fixed in #812").unwrap()),
    )
    .await
    .unwrap();

    assert!(get(&env.pool, created.id).await.unwrap().is_none());
    let history = history(&env.pool, created.id).await.unwrap();
    let actions: Vec<_> = history.iter().map(|c| c.action).collect();
    assert_eq!(actions, [ChangeAction::Delete, ChangeAction::Create]);
    assert_eq!(history[0].reason.as_deref(), Some("fixed in #812"));
    assert_eq!(history[0].before.as_ref().unwrap().summary, "Old fact");
    assert!(history[0].after.is_none());
}

#[tokio::test]
async fn a_memory_that_does_not_exist_is_not_found_for_replace_and_delete() {
    let env = Env::new().await;

    let replaced = replace(
        &env.pool,
        agent_actor(&env.linus),
        MemoryId::new(999),
        &text("s", "c"),
    )
    .await;
    let deleted = delete(&env.pool, agent_actor(&env.linus), MemoryId::new(999), None).await;

    assert!(matches!(replaced, Err(MemoryWriteError::NotFound(id)) if id.get() == 999));
    assert!(matches!(deleted, Err(MemoryWriteError::NotFound(_))));
}

#[tokio::test]
async fn a_memory_of_another_persona_or_project_is_not_found_for_an_agent() {
    let env = Env::new().await;
    let woz_memory = remember(&env, &env.woz, MemoryScope::Persona, "Woz only").await;
    let (other_project, other_persona) =
        seed_project_and_persona(&env.pool, &"OPS".parse().unwrap(), "Ada")
            .await
            .unwrap();
    let other_agent = agent(&env.pool, other_project, other_persona, "Ada", 1).await;
    let project_memory = remember(&env, &env.linus, MemoryScope::Project, "Project fact").await;

    let by_linus = replace(
        &env.pool,
        agent_actor(&env.linus),
        woz_memory.id,
        &text("x", "y"),
    )
    .await;
    let by_ada = replace(
        &env.pool,
        agent_actor(&other_agent),
        project_memory.id,
        &text("x", "y"),
    )
    .await;
    let forgotten = delete(&env.pool, agent_actor(&env.linus), woz_memory.id, None).await;

    assert!(matches!(by_linus, Err(MemoryWriteError::NotFound(_))));
    assert!(matches!(by_ada, Err(MemoryWriteError::NotFound(_))));
    assert!(matches!(forgotten, Err(MemoryWriteError::NotFound(_))));
    assert_eq!(env.count().await, 2);
}

#[tokio::test]
async fn a_board_member_pins_and_unpins_and_an_agent_cannot() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;

    let by_agent = set_pinned(&env.pool, agent_actor(&env.linus), created.id, true).await;
    let pinned = set_pinned(&env.pool, env.peter(), created.id, true)
        .await
        .unwrap();
    let unpinned = set_pinned(&env.pool, env.peter(), created.id, false)
        .await
        .unwrap();

    assert!(matches!(by_agent, Err(MemoryWriteError::Forbidden(_))));
    assert!(pinned.pinned);
    assert!(!unpinned.pinned);
    let actions: Vec<_> = history(&env.pool, created.id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.action)
        .collect();
    assert_eq!(
        actions,
        [ChangeAction::Unpin, ChangeAction::Pin, ChangeAction::Create]
    );
}

#[tokio::test]
async fn an_agent_cannot_replace_or_forget_a_pinned_memory() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;
    set_pinned(&env.pool, env.peter(), created.id, true)
        .await
        .unwrap();

    let replaced = replace(
        &env.pool,
        agent_actor(&env.linus),
        created.id,
        &text("x", "y"),
    )
    .await;
    let forgotten = delete(&env.pool, agent_actor(&env.linus), created.id, None).await;

    assert!(matches!(replaced, Err(MemoryWriteError::Protected(_))));
    assert!(matches!(forgotten, Err(MemoryWriteError::Protected(_))));
    assert!(get(&env.pool, created.id).await.unwrap().unwrap().pinned);
}

#[tokio::test]
async fn an_agent_cannot_replace_or_forget_a_memory_created_by_a_human() {
    let env = Env::new().await;
    let t = text("Human fact", "c");
    let created = create(&env.pool, env.peter(), &new_memory(env.project, None, &t))
        .await
        .unwrap();

    let forgotten = delete(&env.pool, agent_actor(&env.linus), created.id, None).await;

    assert!(matches!(forgotten, Err(MemoryWriteError::Protected(_))));
    assert!(get(&env.pool, created.id).await.unwrap().is_some());
}

#[tokio::test]
async fn an_agent_memory_edited_by_a_human_becomes_protected() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Agent fact").await;
    let edited = edit(
        &env.pool,
        env.peter(),
        created.id,
        &text("Agent fact", "Checked by Peter"),
        false,
    )
    .await
    .unwrap();

    let replaced = replace(
        &env.pool,
        agent_actor(&env.linus),
        created.id,
        &text("x", "y"),
    )
    .await;

    assert!(edited.protected());
    assert_eq!(edited.updated_by.kind, ProvenanceKind::Human);
    assert_eq!(edited.created_by.kind, ProvenanceKind::Agent);
    assert!(matches!(replaced, Err(MemoryWriteError::Protected(_))));
}

#[tokio::test]
async fn an_agent_sees_the_project_scope_and_its_own_persona_scope_only() {
    let env = Env::new().await;
    remember(&env, &env.linus, MemoryScope::Project, "project fact").await;
    remember(&env, &env.linus, MemoryScope::Persona, "linus fact").await;
    remember(&env, &env.woz, MemoryScope::Persona, "woz fact").await;
    let (other_project, other_persona) =
        seed_project_and_persona(&env.pool, &"OPS".parse().unwrap(), "Ada")
            .await
            .unwrap();
    let ada = agent(&env.pool, other_project, other_persona, "Ada", 1).await;
    create(
        &env.pool,
        agent_actor(&ada),
        &new_memory(other_project, None, &text("ops fact", "c")),
    )
    .await
    .unwrap();

    let linus: Vec<_> = visible(&env.pool, env.visibility(&env.linus))
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.summary)
        .collect();
    let woz: Vec<_> = visible(&env.pool, env.visibility(&env.woz))
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.summary)
        .collect();

    assert_eq!(sorted(linus), ["linus fact", "project fact"]);
    assert_eq!(sorted(woz), ["project fact", "woz fact"]);
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[tokio::test]
async fn the_project_scope_holds_500_memories_and_the_persona_scope_200() {
    let env = Env::new().await;
    env.fill_project_scope(500).await;
    env.fill_persona_scope(env.linus.persona, 200).await;
    let t = text("one more", "c");

    let project = create(
        &env.pool,
        agent_actor(&env.linus),
        &new_memory(env.project, None, &t),
    )
    .await;
    let persona = create(
        &env.pool,
        agent_actor(&env.linus),
        &new_memory(env.project, Some(env.linus.persona), &t),
    )
    .await;
    let other_persona = create(
        &env.pool,
        agent_actor(&env.woz),
        &new_memory(env.project, Some(env.woz.persona), &t),
    )
    .await;

    let Err(MemoryWriteError::ScopeFull { limit: 500, .. }) = project else {
        panic!("{project:?}");
    };
    let Err(MemoryWriteError::ScopeFull { limit: 200, .. }) = persona else {
        panic!("{persona:?}");
    };
    assert!(other_persona.is_ok(), "the persona scope is per persona");
    let message = project.unwrap_err().to_string();
    assert!(
        message.contains("500") && message.contains("replace or forget"),
        "{message}"
    );
}

#[tokio::test]
async fn two_runs_that_write_at_the_limit_at_once_get_one_success_and_one_limit_error() {
    let env = Env::new().await;
    env.fill_project_scope(499).await;
    let t = text("racing", "c");
    let linus = env.linus.clone();
    let woz = env.woz.clone();

    let new = new_memory(env.project, None, &t);
    let (a, b) = tokio::join!(
        create(&env.pool, agent_actor(&linus), &new),
        create(&env.pool, agent_actor(&woz), &new),
    );

    assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(), 1);
    assert!(matches!(
        a.err().or(b.err()),
        Some(MemoryWriteError::ScopeFull { limit: 500, .. })
    ));
    assert_eq!(env.count().await, 500);
}

#[tokio::test]
async fn a_run_makes_at_most_20_successful_memory_writes_and_rejected_calls_do_not_count() {
    let env = Env::new().await;
    let pinned = remember(&env, &env.woz, MemoryScope::Project, "pinned").await;
    set_pinned(&env.pool, env.peter(), pinned.id, true)
        .await
        .unwrap();
    for n in 0..19 {
        remember(
            &env,
            &env.linus,
            MemoryScope::Project,
            &format!("memory {n}"),
        )
        .await;
    }
    for _ in 0..3 {
        let rejected = replace(
            &env.pool,
            agent_actor(&env.linus),
            pinned.id,
            &text("x", "y"),
        )
        .await;
        assert!(matches!(rejected, Err(MemoryWriteError::Protected(_))));
    }

    let twentieth = create(
        &env.pool,
        agent_actor(&env.linus),
        &new_memory(env.project, None, &text("20th", "c")),
    )
    .await;
    let twenty_first = create(
        &env.pool,
        agent_actor(&env.linus),
        &new_memory(env.project, None, &text("21st", "c")),
    )
    .await;
    let delete_after = delete(&env.pool, agent_actor(&env.linus), MemoryId::new(1), None).await;

    assert!(twentieth.is_ok());
    assert!(matches!(twenty_first, Err(MemoryWriteError::RunLimit(20))));
    assert!(matches!(delete_after, Err(MemoryWriteError::RunLimit(20))));
    assert_eq!(env.count().await, 21, "the 21st write changed nothing");
}

#[tokio::test]
async fn the_run_limit_is_per_run() {
    let env = Env::new().await;
    for n in 0..20 {
        remember(
            &env,
            &env.linus,
            MemoryScope::Project,
            &format!("memory {n}"),
        )
        .await;
    }
    let next = env.next_run(&env.linus, 2).await;

    let created = create(
        &env.pool,
        agent_actor(&next),
        &new_memory(env.project, None, &text("next run", "c")),
    )
    .await;

    assert!(created.is_ok());
}

#[tokio::test]
async fn an_agent_write_fails_while_memory_is_off_and_a_board_member_still_writes() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;
    sqlx::query("UPDATE projects SET memory_enabled = false")
        .execute(&env.pool)
        .await
        .unwrap();

    let by_agent = create(
        &env.pool,
        agent_actor(&env.linus),
        &new_memory(env.project, None, &text("s", "c")),
    )
    .await;
    let replaced = replace(
        &env.pool,
        agent_actor(&env.linus),
        created.id,
        &text("s", "c"),
    )
    .await;
    let by_human = edit(
        &env.pool,
        env.peter(),
        created.id,
        &text("edited", "c"),
        false,
    )
    .await;

    assert!(matches!(by_agent, Err(MemoryWriteError::MemoryOff)));
    assert!(matches!(replaced, Err(MemoryWriteError::MemoryOff)));
    assert_eq!(
        MemoryWriteError::MemoryOff.to_string(),
        "memory is off for this project"
    );
    assert!(by_human.is_ok());
    assert_eq!(env.count().await, 1);
}

#[tokio::test]
async fn the_search_ranks_by_relevance_then_newest_and_narrows_to_a_scope() {
    let env = Env::new().await;
    remember(&env, &env.linus, MemoryScope::Project, "RBE is flaky").await;
    let best = {
        let t = text(
            "flaky RBE flaky RBE",
            "flaky RBE builds: retry the flaky RBE build once",
        );
        create(
            &env.pool,
            agent_actor(&env.linus),
            &new_memory(env.project, None, &t),
        )
        .await
        .unwrap()
    };
    remember(
        &env,
        &env.linus,
        MemoryScope::Persona,
        "flaky RBE in my persona",
    )
    .await;
    remember(&env, &env.woz, MemoryScope::Persona, "flaky RBE of woz").await;
    remember(&env, &env.linus, MemoryScope::Project, "Unrelated").await;

    let all = recall_search(&env.pool, env.visibility(&env.linus), "flaky RBE", None, 10)
        .await
        .unwrap();
    let persona = recall_search(
        &env.pool,
        env.visibility(&env.linus),
        "flaky RBE",
        Some(MemoryScope::Persona),
        10,
    )
    .await
    .unwrap();
    let limited = recall_search(&env.pool, env.visibility(&env.linus), "flaky RBE", None, 2)
        .await
        .unwrap();

    assert_eq!(all.len(), 3, "woz's persona memory is not visible");
    assert_eq!(all[0].id, best.id);
    assert_eq!(persona.len(), 1);
    assert_eq!(persona[0].scope, MemoryScope::Persona);
    assert_eq!(limited.len(), 2);
}

#[tokio::test]
async fn recall_by_ids_returns_up_to_25_memories_without_a_limit_and_hides_other_scopes() {
    let env = Env::new().await;
    let mut ids = Vec::new();
    for n in 0..25 {
        ids.push(remember_unlimited(&env, n).await);
    }
    let hidden = remember(&env, &env.woz, MemoryScope::Persona, "woz only").await;
    ids.push(hidden.id);
    ids.push(MemoryId::new(99_999));

    let found = recall_ids(&env.pool, env.visibility(&env.linus), &ids)
        .await
        .unwrap();

    assert_eq!(found.len(), 25);
    assert!(found.iter().all(|m| m.id != hidden.id));
}

/// A project memory of a board member, so one run's write limit does not matter.
async fn remember_unlimited(env: &Env, n: i32) -> MemoryId {
    // The board member is not limited per run, but a human memory is protected: that does not
    // matter for reads.
    create(
        &env.pool,
        env.peter(),
        &new_memory(env.project, None, &text(&format!("fact {n}"), "c")),
    )
    .await
    .unwrap()
    .id
}

#[tokio::test]
async fn the_list_filters_by_scope_author_and_pin_and_searches() {
    let env = Env::new().await;
    remember(&env, &env.linus, MemoryScope::Project, "agent curl fact").await;
    remember(&env, &env.woz, MemoryScope::Persona, "woz fact").await;
    let t = text("human curl fact", "c");
    let human = create(&env.pool, env.peter(), &new_memory(env.project, None, &t))
        .await
        .unwrap();
    set_pinned(&env.pool, env.peter(), human.id, true)
        .await
        .unwrap();
    let list = |filter: MemoryFilter| {
        let pool = env.pool.clone();
        let project = env.project;
        async move { memories_of(&pool, project, &filter).await }
    };

    let all = list(MemoryFilter::default()).await;
    let agents = list(MemoryFilter {
        author: AuthorFilter::Agents,
        ..MemoryFilter::default()
    })
    .await;
    let humans = list(MemoryFilter {
        author: AuthorFilter::Humans,
        ..MemoryFilter::default()
    })
    .await;
    let woz = list(MemoryFilter {
        scope: ScopeFilter::Persona(env.woz.persona),
        ..MemoryFilter::default()
    })
    .await;
    let only_project = list(MemoryFilter {
        scope: ScopeFilter::Project,
        ..MemoryFilter::default()
    })
    .await;
    let pinned = list(MemoryFilter {
        pinned_only: true,
        ..MemoryFilter::default()
    })
    .await;
    let curl = list(MemoryFilter {
        text: Some("curl".into()),
        ..MemoryFilter::default()
    })
    .await;

    assert_eq!(all, ["human curl fact", "woz fact", "agent curl fact"]);
    assert_eq!(agents, ["woz fact", "agent curl fact"]);
    assert_eq!(humans, ["human curl fact"]);
    assert_eq!(woz, ["woz fact"]);
    assert_eq!(sorted(only_project), ["agent curl fact", "human curl fact"]);
    assert_eq!(pinned, ["human curl fact"]);
    assert_eq!(sorted(curl), ["agent curl fact", "human curl fact"]);
}

/// The summaries of the list, in list order.
async fn memories_of(pool: &PgPool, project: ProjectId, filter: &MemoryFilter) -> Vec<String> {
    list(pool, project, filter)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.summary)
        .collect()
}

#[tokio::test]
async fn the_history_records_every_action_with_actor_time_and_state_before_and_after() {
    let env = Env::new().await;
    let created = remember(
        &env,
        &env.woz,
        MemoryScope::Project,
        "Release notes go to docs",
    )
    .await;
    let later = env.agent_of_new_task(&env.linus).await;
    replace(
        &env.pool,
        agent_actor(&later),
        created.id,
        &text("Release notes go to docs/content/releases", "New"),
    )
    .await
    .unwrap();
    edit(
        &env.pool,
        env.peter(),
        created.id,
        &text("Release notes go to docs/content/releases", "Peter's"),
        true,
    )
    .await
    .unwrap();
    set_pinned(&env.pool, env.peter(), created.id, false)
        .await
        .unwrap();
    delete(&env.pool, env.peter(), created.id, None)
        .await
        .unwrap();

    let changes = history(&env.pool, created.id).await.unwrap();

    let actions: Vec<_> = changes.iter().map(|c| c.action).collect();
    assert_eq!(
        actions,
        [
            ChangeAction::Delete,
            ChangeAction::Unpin,
            ChangeAction::Pin,
            ChangeAction::Update,
            ChangeAction::Update,
            ChangeAction::Create,
        ]
    );
    let replaced = &changes[4];
    assert_eq!(
        replaced.actor.author().to_string(),
        "agent Linus (DF-3 run 1)"
    );
    assert_eq!(
        replaced.before.as_ref().unwrap().summary,
        "Release notes go to docs"
    );
    assert_eq!(replaced.before.as_ref().unwrap().content, "Retry it once.");
    assert_eq!(replaced.after.as_ref().unwrap().content, "New");
    let created_change = &changes[5];
    assert!(created_change.before.is_none());
    assert_eq!(
        created_change.actor.author().to_string(),
        "agent Woz (DF-2 run 1)"
    );
    assert_eq!(changes[2].actor.author().to_string(), "Peter Kurfer");
}

#[tokio::test]
async fn the_history_of_a_memory_survives_the_deleted_run_and_persona_references() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Persona, "Fact").await;
    delete(&env.pool, agent_actor(&env.linus), created.id, None)
        .await
        .unwrap();
    sqlx::query("DELETE FROM runs")
        .execute(&env.pool)
        .await
        .unwrap();

    let changes = history(&env.pool, created.id).await.unwrap();

    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].actor.run_id, None);
}

#[tokio::test]
async fn memory_writes_are_serialized_per_memory() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;
    let mut holder = env.pool.begin().await.unwrap();
    lock_memory(&mut holder, created.id).await.unwrap();
    let pool = env.pool.clone();
    let linus = env.linus.clone();
    let write = tokio::spawn(async move {
        replace(
            &pool,
            agent_actor(&linus),
            created.id,
            &text("replaced", "c"),
        )
        .await
    });

    wait_for_advisory_lock_wait(&env.pool).await;
    assert!(!write.is_finished(), "the write waits for the lock");
    holder.commit().await.unwrap();

    let replaced = tokio::time::timeout(Duration::from_secs(10), write)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(replaced.summary, "replaced");
}

/// Waits until a connection waits for an advisory lock.
pub(super) async fn wait_for_advisory_lock_wait(pool: &PgPool) {
    let wait = async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND NOT granted",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .expect("no connection waited for an advisory lock within 10 s");
}

#[tokio::test]
async fn deleting_a_project_deletes_its_memories_and_their_history() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;
    sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(env.project.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap_err(); // tasks still reference the project
    sqlx::query("DELETE FROM runs")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tasks")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(env.project.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    assert_eq!(env.count().await, 0);
    assert!(history(&env.pool, created.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn deleting_a_persona_deletes_its_persona_memories_and_keeps_the_project_memories_it_wrote() {
    let env = Env::new().await;
    let project_memory =
        remember(&env, &env.woz, MemoryScope::Project, "Project fact by woz").await;
    let persona_memory = remember(&env, &env.woz, MemoryScope::Persona, "Woz fact").await;
    sqlx::query("DELETE FROM runs WHERE task_id = $1")
        .bind(env.woz.task.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tasks WHERE id = $1")
        .bind(env.woz.task.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM personas WHERE id = $1")
        .bind(env.woz.persona.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    assert!(get(&env.pool, persona_memory.id).await.unwrap().is_none());
    let kept = get(&env.pool, project_memory.id).await.unwrap().unwrap();
    assert_eq!(kept.created_by.persona_id, None);
    assert_eq!(kept.created_by.kind, ProvenanceKind::Agent);
    assert_eq!(
        kept.created_by.author().to_string(),
        "agent (persona deleted)"
    );
}

#[tokio::test]
async fn a_memory_id_stays_unique_after_a_delete_and_can_be_reused_explicitly() {
    let env = Env::new().await;
    let first = remember(&env, &env.linus, MemoryScope::Project, "First").await;
    delete(&env.pool, env.peter(), first.id, None)
        .await
        .unwrap();

    let second = remember(&env, &env.linus, MemoryScope::Project, "Second").await;

    assert!(second.id.get() > first.id.get());
}

// 4.3: audit entries of memory changes.

async fn audit_entries(env: &Env) -> Vec<(String, String, Value, Value)> {
    sqlx::query_as::<_, (String, String, Value, Value)>(
        "SELECT action, resource_id, actor, details FROM audit_log WHERE resource_type = 'memory' ORDER BY id",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn an_agent_create_is_audited_with_the_agent_actor_the_memory_id_scope_and_text() {
    let env = Env::new().await;

    let created = remember(&env, &env.linus, MemoryScope::Persona, "Test foo is flaky").await;

    let entries = audit_entries(&env).await;
    assert_eq!(entries.len(), 1);
    let (action, resource, actor, details) = &entries[0];
    assert_eq!(action, "memory.create");
    assert_eq!(resource, &created.id.to_string());
    assert_eq!(actor["kind"], "agent");
    assert_eq!(actor["display_name"], "Linus");
    assert_eq!(actor["run_id"], env.linus.run.to_string());
    assert_eq!(actor["task_id"], env.linus.task.to_string());
    assert_eq!(details["project"], "DF");
    assert_eq!(details["scope"], "persona");
    assert_eq!(details["persona"], "Linus");
    assert_eq!(details["summary"], "Test foo is flaky");
    assert_eq!(details["content"], "Retry it once.");
}

#[tokio::test]
async fn every_memory_change_writes_one_audit_entry_per_effect() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;
    replace(
        &env.pool,
        agent_actor(&env.linus),
        created.id,
        &text("Fact 2", "Changed"),
    )
    .await
    .unwrap();
    set_pinned(&env.pool, env.peter(), created.id, true)
        .await
        .unwrap();
    set_pinned(&env.pool, env.peter(), created.id, false)
        .await
        .unwrap();
    delete(&env.pool, env.peter(), created.id, None)
        .await
        .unwrap();

    let entries = audit_entries(&env).await;

    let actions: Vec<_> = entries.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(
        actions,
        [
            "memory.create",
            "memory.update",
            "memory.pin",
            "memory.unpin",
            "memory.delete"
        ]
    );
    let update = &entries[1].3;
    assert_eq!(update["before"]["summary"], "Fact");
    assert_eq!(update["before"]["content"], "Retry it once.");
    assert_eq!(update["after"]["summary"], "Fact 2");
    assert_eq!(update["after"]["content"], "Changed");
    assert_eq!(entries[2].2["kind"], "human");
    assert_eq!(entries[2].2["display_name"], "Peter Kurfer");
    let deleted = &entries[4].3;
    assert_eq!(deleted["summary"], "Fact 2");
    assert_eq!(deleted["content"], "Changed");
}

#[tokio::test]
async fn an_agent_delete_audits_its_reason() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;

    delete(
        &env.pool,
        agent_actor(&env.linus),
        created.id,
        Some(&MemoryReason::parse("RBE flake fixed in #812").unwrap()),
    )
    .await
    .unwrap();

    let entries = audit_entries(&env).await;
    assert_eq!(entries[1].0, "memory.delete");
    assert_eq!(entries[1].3["reason"], "RBE flake fixed in #812");
}

#[tokio::test]
async fn edit_and_pin_in_one_save_write_an_update_and_a_pin_entry() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;

    edit(
        &env.pool,
        env.peter(),
        created.id,
        &text("Fact", "Peter's content"),
        true,
    )
    .await
    .unwrap();

    let actions = env.audit_actions().await;
    assert_eq!(actions, ["memory.create", "memory.update", "memory.pin"]);
    let changes: Vec<_> = history(&env.pool, created.id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.action)
        .collect();
    assert_eq!(
        changes,
        [
            ChangeAction::Pin,
            ChangeAction::Update,
            ChangeAction::Create
        ]
    );
}

#[tokio::test]
async fn an_edit_that_changes_nothing_writes_nothing() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;

    let same = edit(
        &env.pool,
        env.peter(),
        created.id,
        &text("Fact", "Retry it once."),
        false,
    )
    .await
    .unwrap();

    assert_eq!(same.updated_by.kind, ProvenanceKind::Agent);
    assert_eq!(env.audit_actions().await, ["memory.create"]);
}

#[tokio::test]
async fn rejected_writes_leave_no_memory_entry_and_no_history() {
    let env = Env::new().await;
    let created = remember(&env, &env.linus, MemoryScope::Project, "Fact").await;
    set_pinned(&env.pool, env.peter(), created.id, true)
        .await
        .unwrap();
    let before = (
        env.audit_actions().await,
        history(&env.pool, created.id).await.unwrap().len(),
    );

    replace(
        &env.pool,
        agent_actor(&env.linus),
        created.id,
        &text("x", "y"),
    )
    .await
    .unwrap_err();
    delete(&env.pool, agent_actor(&env.linus), created.id, None)
        .await
        .unwrap_err();
    replace(
        &env.pool,
        agent_actor(&env.linus),
        MemoryId::new(999),
        &text("x", "y"),
    )
    .await
    .unwrap_err();

    assert_eq!(
        (
            env.audit_actions().await,
            history(&env.pool, created.id).await.unwrap().len()
        ),
        before
    );
}

#[tokio::test]
async fn a_system_principal_cannot_write_memories() {
    let env = Env::new().await;
    let system = Principal::system("test");

    let created = create(
        &env.pool,
        Actor {
            principal: &system,
            roles: &[],
        },
        &new_memory(env.project, None, &text("s", "c")),
    )
    .await;

    assert!(matches!(created, Err(MemoryWriteError::Forbidden(_))));
}
