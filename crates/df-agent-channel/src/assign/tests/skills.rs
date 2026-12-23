//! Tests of the skills in `Assign` (`iter4-skills`: `skills`, `acp-harness`, `run-orchestration`).

use df_core::skill::{BASICS_SKILL, DARK_FACTORY_VERSION, MEMORY_SKILL, Skill, builtin_skill};
use df_core::{Principal, RunId, RunOutcome, UserId};
use df_db::catalog::Actor;
use df_db::catalog::{PersonaInput, get_persona, save_persona_with_skills};
use df_db::skills::{RunSkill, create_skill, save_skill};
use df_proto::agent::v1::Skill as SkillProto;
use uuid::Uuid;

use super::*;

fn skill(name: &str, body: &str) -> Skill {
    Skill {
        name: name.to_string(),
        description: format!("Description of {name}."),
        body: body.to_string(),
        files: Vec::new(),
    }
}

fn principal() -> (Principal, Vec<String>) {
    (
        Principal::human(UserId::new(), "Peter"),
        vec!["board-member".to_string()],
    )
}

async fn add_skill(pool: &PgPool, name: &str, body: &str) -> Uuid {
    let (principal, roles) = principal();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    create_skill(pool, actor, &skill(name, body))
        .await
        .unwrap()
        .id
}

async fn edit_skill(pool: &PgPool, id: Uuid, name: &str, body: &str) {
    let (principal, roles) = principal();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    save_skill(pool, actor, id, &skill(name, body))
        .await
        .unwrap();
}

async fn give_persona(env: &Env, ids: &[Uuid]) {
    let (principal, roles) = principal();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let id = env.persona_id.as_uuid();
    let persona = get_persona(&env.ctx.pool, id).await.unwrap().unwrap();
    let input = PersonaInput::from(&persona);
    save_persona_with_skills(&env.ctx.pool, actor, Some(id), &input, Some(ids))
        .await
        .unwrap();
}

async fn run_context(env: &Env, task: TaskId, number: i64) -> (RunId, RunContext) {
    let run_id = env.insert_run(task, number, "connecting").await;
    let run = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    (run_id, load_run_context(&env.ctx.pool, run).await.unwrap())
}

pub(super) fn acp(assign: Assign) -> AcpHarness {
    let Some(harness_kind::Kind::Acp(acp)) = assign.harness.and_then(|h| h.kind) else {
        panic!("expected ACP harness");
    };
    acp
}

fn names(skills: &[SkillProto]) -> Vec<(&str, &str)> {
    skills
        .iter()
        .map(|s| (s.name.as_str(), s.version.as_str()))
        .collect()
}

fn prompt_of(acp: &AcpHarness, path: &str) -> String {
    acp.files
        .iter()
        .find(|file| file.path == path)
        .map_or_default(|file| file.content.clone())
}

#[tokio::test]
async fn a_claude_code_run_gets_the_skill_directories_and_the_skills_of_its_persona() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "v1").await;
    for body in ["v2", "v3", "v4"] {
        edit_skill(&pool, notes, "release-notes", body).await;
    }
    give_persona(&env, &[notes]).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;

    let acp = acp(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(acp.skills_dir, ".claude/skills");
    assert!(acp.other_home_skill_dirs.is_empty());
    assert_eq!(acp.repository_skill_dirs, [".claude/skills"]);
    assert_eq!(
        names(&acp.skills),
        [
            (BASICS_SKILL, DARK_FACTORY_VERSION),
            (MEMORY_SKILL, DARK_FACTORY_VERSION),
            ("release-notes", "4")
        ]
    );
}

#[tokio::test]
async fn the_rendered_skill_md_starts_with_frontmatter_naming_the_skill() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "body").await;
    give_persona(&env, &[notes]).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;

    let acp = acp(build_assign(&env.ctx, &rc).await.unwrap());

    let notes = acp
        .skills
        .iter()
        .find(|s| s.name == "release-notes")
        .unwrap();
    assert_eq!(notes.files[0].path, "SKILL.md");
    assert!(
        notes.files[0].content.starts_with(
            "---\nname: release-notes\ndescription: \"Description of release-notes.\"\n---\n"
        ),
        "{}",
        notes.files[0].content
    );
}

#[tokio::test]
async fn a_run_without_assigned_skills_gets_exactly_the_built_in_skills() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;

    let acp = acp(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(
        names(&acp.skills),
        [
            (BASICS_SKILL, DARK_FACTORY_VERSION),
            (MEMORY_SKILL, DARK_FACTORY_VERSION)
        ]
    );
}

#[tokio::test]
async fn a_chat_run_gets_the_same_skills_as_a_task_run() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "body").await;
    give_persona(&env, &[notes]).await;
    let chat = env.chat().await;
    let (_, task_rc) = run_context(&env, env.task.id, 1).await;
    let (_, chat_rc) = run_context(&env, chat.id, 1).await;

    let task = acp(build_assign(&env.ctx, &task_rc).await.unwrap());
    let chat = acp(build_assign(&env.ctx, &chat_rc).await.unwrap());

    assert_eq!(task.skills, chat.skills);
    assert_eq!(chat.skills.len(), 3);
}

#[tokio::test]
async fn an_edit_during_a_run_reaches_the_next_run_only() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "v1").await;
    edit_skill(&pool, notes, "release-notes", "v2").await;
    give_persona(&env, &[notes]).await;
    let (run1, rc1) = run_context(&env, env.task.id, 1).await;
    let first = acp(build_assign(&env.ctx, &rc1).await.unwrap());

    edit_skill(&pool, notes, "release-notes", "v3").await;
    let reconnect = acp(build_assign(&env.ctx, &rc1).await.unwrap());
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(run1.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (_, rc2) = run_context(&env, env.task.id, 2).await;
    let second = acp(build_assign(&env.ctx, &rc2).await.unwrap());

    let version = |acp: &AcpHarness| {
        acp.skills
            .iter()
            .find(|s| s.name == "release-notes")
            .map(|s| s.version.clone())
    };
    assert_eq!(version(&first).as_deref(), Some("2"));
    assert_eq!(version(&reconnect).as_deref(), Some("2"));
    assert_eq!(version(&second).as_deref(), Some("3"));
}

#[tokio::test]
async fn an_edit_between_provisioning_and_the_first_assign_is_delivered() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "v1").await;
    edit_skill(&pool, notes, "release-notes", "v2").await;
    give_persona(&env, &[notes]).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;

    edit_skill(&pool, notes, "release-notes", "v3").await;
    let acp = acp(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(names(&acp.skills)[2], ("release-notes", "3"));
}

#[tokio::test]
async fn a_skill_deleted_during_a_run_stays_in_the_reconnect() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "v1").await;
    give_persona(&env, &[notes]).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;
    let first = acp(build_assign(&env.ctx, &rc).await.unwrap());

    let (principal, roles) = principal();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    df_db::skills::delete_skill(&pool, actor, notes)
        .await
        .unwrap();
    let reconnect = acp(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(first.skills, reconnect.skills);
    assert_eq!(reconnect.skills.len(), 3);
}

#[tokio::test]
async fn a_reconnect_after_a_release_upgrade_gets_the_basics_the_run_started_with() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let (run_id, rc) = run_context(&env, env.task.id, 1).await;
    build_assign(&env.ctx, &rc).await.unwrap();
    // The run started on a control plane of another release.
    sqlx::query(
        "UPDATE run_skills SET version = '0.0.1', files = '[{\"path\":\"SKILL.md\",\"content\":\"old basics\",\"executable\":false}]'
         WHERE run_id = $1 AND name = 'dark-factory-basics'",
    )
    .bind(run_id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    let reconnect = acp(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(
        names(&reconnect.skills),
        [
            (BASICS_SKILL, "0.0.1"),
            (MEMORY_SKILL, DARK_FACTORY_VERSION)
        ]
    );
    assert_eq!(reconnect.skills[0].files[0].content, "old basics");
}

#[tokio::test]
async fn a_changed_assignment_during_a_run_reaches_the_next_run_only() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let rust = add_skill(&pool, "rust-style", "").await;
    give_persona(&env, &[rust]).await;
    let (run1, rc1) = run_context(&env, env.task.id, 1).await;
    build_assign(&env.ctx, &rc1).await.unwrap();

    give_persona(&env, &[]).await;
    let reconnect = acp(build_assign(&env.ctx, &rc1).await.unwrap());
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(run1.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (_, rc2) = run_context(&env, env.task.id, 2).await;
    let second = acp(build_assign(&env.ctx, &rc2).await.unwrap());

    assert_eq!(reconnect.skills.len(), 3);
    assert_eq!(second.skills.len(), 2);
}

#[tokio::test]
async fn two_first_connects_of_one_run_deliver_the_same_skills_although_the_assignment_changes() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let rust = add_skill(&pool, "rust-style", "").await;
    give_persona(&env, &[rust]).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;

    let (first, second) = tokio::join!(build_assign(&env.ctx, &rc), async {
        give_persona(&env, &[]).await;
        build_assign(&env.ctx, &rc).await
    });

    assert_eq!(acp(first.unwrap()).skills, acp(second.unwrap()).skills);
}

/// Makes the current version of `release-notes` 5 MiB.
async fn grow(pool: &PgPool, id: Uuid) {
    sqlx::query(
        "UPDATE skill_versions SET body = repeat('x', 5000000)
         WHERE skill_id = $1 AND version = (SELECT version FROM skills WHERE id = $1)",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn skills_over_4_mib_fail_the_run_with_a_reason_naming_the_limit_and_tear_it_down() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "small").await;
    give_persona(&env, &[notes]).await;
    grow(&pool, notes).await;
    let (run_id, rc) = run_context(&env, env.task.id, 1).await;

    let error = build_assign(&env.ctx, &rc).await.unwrap_err();

    assert_eq!(
        tonic::Status::from(error).code(),
        tonic::Code::FailedPrecondition
    );
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.outcome, Some(RunOutcome::Failed));
    assert!(run.detail.contains("4 MiB"), "{}", run.detail);
    assert!(
        env.provider
            .calls()
            .contains(&df_core::testing::SandboxCall::Teardown(run_id))
    );
}

#[tokio::test]
async fn an_edit_that_grows_the_skills_over_the_limit_does_not_fail_a_reconnect() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let notes = add_skill(&pool, "release-notes", "small").await;
    give_persona(&env, &[notes]).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;
    let first = acp(build_assign(&env.ctx, &rc).await.unwrap());

    grow(&pool, notes).await;
    let reconnect = acp(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(first.skills, reconnect.skills);
}

#[tokio::test]
async fn the_system_prompt_points_to_the_basics_and_names_the_managed_directory() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;

    let acp = acp(build_assign(&env.ctx, &rc).await.unwrap());

    let prompt = prompt_of(&acp, ".claude/CLAUDE.md");
    assert!(
        prompt.starts_with("You are Linus.\n\n## Skills\n\n"),
        "{prompt}"
    );
    assert!(
        prompt.contains("`dark-factory-basics` before your first action"),
        "{prompt}"
    );
    assert!(
        prompt.contains("`~/.claude/skills` is managed by Dark Factory"),
        "{prompt}"
    );
    assert!(prompt.contains("changes to it are discarded"), "{prompt}");
}

#[tokio::test]
async fn the_chat_prompt_has_the_persona_the_skills_section_and_the_chat_instructions_in_order() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let chat = env.chat().await;
    let (_, rc) = run_context(&env, chat.id, 1).await;

    let acp = acp(build_assign(&env.ctx, &rc).await.unwrap());

    let prompt = prompt_of(&acp, ".claude/CLAUDE.md");
    let persona = prompt.find("You are Linus.").unwrap();
    let skills = prompt.find("## Skills").unwrap();
    let chat_section = prompt.find("## Chat").unwrap();
    let sandbox = prompt.find("## Sandbox").unwrap();
    assert!(
        persona < skills && skills < chat_section && chat_section < sandbox,
        "{prompt}"
    );
    assert!(chat_instructions(true).contains("take precedence over `dark-factory-basics`"));
    assert!(chat_instructions(true).contains("`complete_task` do not apply in a chat"));
}

/// The profile of Claude Code without a skill directory, as a generic harness would have it.
fn without_skills() -> HarnessProfile {
    HarnessProfile {
        skills_dir: None,
        other_home_skill_dirs: &[],
        repository_skill_dirs: &[],
        ..*harness::profile("claude-code").unwrap()
    }
}

fn snapshot(names: &[&str]) -> Vec<RunSkill> {
    names
        .iter()
        .map(|name| RunSkill {
            name: (*name).to_string(),
            version: "4".to_string(),
            files: vec![df_core::skill::SkillFile {
                path: "SKILL.md".to_string(),
                content: format!("text of {name}"),
                executable: false,
            }],
        })
        .collect()
}

#[test]
fn a_harness_without_a_skill_directory_gets_the_skills_named_and_without_files() {
    let profile = without_skills();

    let skills = proto_skills(
        &profile,
        &snapshot(&["dark-factory-basics", "release-notes"]),
    );

    assert_eq!(
        skills
            .iter()
            .map(|s| (s.name.as_str(), s.version.as_str(), s.files.len()))
            .collect::<Vec<_>>(),
        [("dark-factory-basics", "4", 0), ("release-notes", "4", 0)]
    );
}

#[test]
fn a_harness_with_a_skill_directory_gets_every_file_of_the_skill() {
    let profile = *harness::profile("claude-code").unwrap();

    let skills = proto_skills(&profile, &snapshot(&["release-notes"]));

    assert_eq!(skills[0].files[0].content, "text of release-notes");
}

#[tokio::test]
async fn a_harness_without_a_skill_directory_gets_the_basics_in_the_system_prompt() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (_, rc) = run_context(&env, env.task.id, 1).await;
    let profile = without_skills();

    let basics = &builtin_skill(BASICS_SKILL).unwrap().skill;
    let mut skills = snapshot(&["release-notes"]);
    skills.push(RunSkill {
        name: BASICS_SKILL.to_string(),
        version: DARK_FACTORY_VERSION.to_string(),
        files: basics.rendered_files(),
    });

    let files = harness_files(&env.ctx, &rc, &profile, &[], &skills, true, None, &[]);

    let prompt = &files[0].content;
    let basics = &basics.body;
    assert!(
        prompt.contains(basics.trim()),
        "the body of the basics is in the prompt"
    );
    assert!(
        !prompt.contains("before your first action and follow it"),
        "{prompt}"
    );
    assert!(!prompt.contains("text of release-notes"), "{prompt}");
}
