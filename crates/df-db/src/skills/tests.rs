use df_core::skill::{Skill, SkillFile};
use df_core::{Principal, ProjectKey, UserId};
use uuid::Uuid;

use super::*;
use crate::catalog::{PersonaInput, save_persona_with_skills, update_project_checked};
use crate::tasks::tests::{insert_run, new_task, seed_project_and_persona};

fn actor() -> (Principal, Vec<String>) {
    (
        Principal::human(UserId::new(), "Peter"),
        vec!["board-member".to_string()],
    )
}

fn skill(name: &str, body: &str) -> Skill {
    Skill {
        name: name.to_string(),
        description: format!("Description of {name}."),
        body: body.to_string(),
        files: Vec::new(),
    }
}

fn script() -> SkillFile {
    SkillFile {
        path: "scripts/collect.sh".to_string(),
        content: "echo collect\n".to_string(),
        executable: true,
    }
}

async fn audit_details(pool: &PgPool, action: &str) -> Vec<serde_json::Value> {
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
        .bind(action)
        .fetch_all(pool)
        .await
        .unwrap()
}

/// Makes `ids` the skills of the persona, by saving it unchanged with the skills.
async fn set_persona_skills(
    pool: &PgPool,
    actor: Actor<'_>,
    persona_id: Uuid,
    ids: &[Uuid],
) -> Result<(), DbError> {
    let persona = crate::catalog::get_persona(pool, persona_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("persona `{persona_id}`")))?;
    let input = PersonaInput::from(&persona);
    save_persona_with_skills(pool, actor, Some(persona_id), &input, Some(ids)).await?;
    Ok(())
}

/// Makes `ids` the skills of the project, by saving it unchanged with the skills.
async fn set_project_skills(
    pool: &PgPool,
    actor: Actor<'_>,
    project_id: Uuid,
    ids: &[Uuid],
) -> Result<(), DbError> {
    let project = crate::catalog::get_project(pool, project_id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("project `{project_id}`")))?;
    let input = crate::catalog::project_input(&project);
    update_project_checked(pool, actor, project_id, &input, None, Some(ids), &|_, _| {
        true
    })
    .await?;
    Ok(())
}

struct World {
    pool: PgPool,
    project: Uuid,
    persona: Uuid,
}

async fn world() -> World {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project, persona) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    World {
        pool,
        project: project.as_uuid(),
        persona: persona.as_uuid(),
    }
}

#[tokio::test]
async fn a_created_skill_has_version_1_and_is_audited() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let created = create_skill(&pool, actor, &skill("release-notes", ""))
        .await
        .unwrap();
    assert_eq!(created.version, 1);
    assert_eq!(created.created_by, "Peter");
    assert_eq!(created.skill.name, "release-notes");
    let audit = audit_details(&pool, "skill.create").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["after"]["name"], "release-notes");
}

#[tokio::test]
async fn a_second_skill_with_the_same_name_is_a_conflict() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    create_skill(&pool, actor, &skill("release-notes", ""))
        .await
        .unwrap();
    let error = create_skill(&pool, actor, &skill("release-notes", "other"))
        .await
        .unwrap_err();
    assert!(matches!(error, DbError::Conflict(_)), "{error:?}");
}

#[tokio::test]
async fn an_invalid_skill_is_not_stored() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let error = create_skill(&pool, actor, &skill("dark-factory-own", ""))
        .await
        .unwrap_err();
    assert!(matches!(error, DbError::InvalidData(_)), "{error:?}");
    assert!(list_skills(&pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn saving_creates_a_new_version_and_audits_old_and_new_content() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let created = create_skill(&pool, actor, &skill("release-notes", "old body"))
        .await
        .unwrap();

    let mut changed = skill("release-notes", "new body");
    changed.files.push(script());
    let saved = save_skill(&pool, actor, created.id, &changed)
        .await
        .unwrap();

    assert_eq!(saved.version, 2);
    let current = get_skill_by_name(&pool, "release-notes")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.version, 2);
    assert_eq!(current.skill, changed);
    let audit = audit_details(&pool, "skill.update").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["before"]["body"], "old body");
    assert_eq!(audit[0]["after"]["body"], "new body");
}

#[tokio::test]
async fn the_name_of_a_skill_cannot_change() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let created = create_skill(&pool, actor, &skill("release-notes", ""))
        .await
        .unwrap();
    let error = save_skill(&pool, actor, created.id, &skill("other-name", ""))
        .await
        .unwrap_err();
    assert!(matches!(error, DbError::Conflict(_)), "{error:?}");
}

#[tokio::test]
async fn versions_are_listed_newest_first_with_author() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let created = create_skill(&pool, actor, &skill("release-notes", "1"))
        .await
        .unwrap();
    save_skill(&pool, actor, created.id, &skill("release-notes", "2"))
        .await
        .unwrap();
    save_skill(&pool, actor, created.id, &skill("release-notes", "3"))
        .await
        .unwrap();

    let versions = list_versions(&pool, created.id).await.unwrap();
    let numbers: Vec<_> = versions.iter().map(|v| v.version).collect();
    assert_eq!(numbers, [3, 2, 1]);
    assert!(versions.iter().all(|v| v.created_by == "Peter"));
}

#[tokio::test]
async fn skills_are_listed_by_name() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    create_skill(&pool, actor, &skill("release-notes", ""))
        .await
        .unwrap();
    create_skill(&pool, actor, &skill("deploy-checks", ""))
        .await
        .unwrap();
    let names: Vec<_> = list_skills(&pool)
        .await
        .unwrap()
        .into_iter()
        .map(|record| record.skill.name)
        .collect();
    assert_eq!(names, ["deploy-checks", "release-notes"]);
}

#[tokio::test]
async fn deleting_a_skill_removes_versions_and_assignments_and_audits_the_last_content() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let created = create_skill(&world.pool, actor, &skill("release-notes", "last body"))
        .await
        .unwrap();
    set_persona_skills(&world.pool, actor, world.persona, &[created.id])
        .await
        .unwrap();
    set_project_skills(&world.pool, actor, world.project, &[created.id])
        .await
        .unwrap();
    let users = skill_users(&world.pool, created.id).await.unwrap();
    assert_eq!(users.personas, ["linus"]);
    assert_eq!(users.projects, ["DF"]);

    delete_skill(&world.pool, actor, created.id).await.unwrap();

    assert!(get_skill(&world.pool, created.id).await.unwrap().is_none());
    assert!(
        list_versions(&world.pool, created.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        persona_skill_ids(&world.pool, world.persona)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        project_skill_ids(&world.pool, world.project)
            .await
            .unwrap()
            .is_empty()
    );
    let audit = audit_details(&world.pool, "skill.delete").await;
    assert_eq!(audit[0]["before"]["body"], "last body");
}

#[tokio::test]
async fn assigning_skills_is_audited_as_a_persona_and_project_update_with_the_skill_list() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let notes = create_skill(&world.pool, actor, &skill("release-notes", ""))
        .await
        .unwrap();
    let checks = create_skill(&world.pool, actor, &skill("deploy-checks", ""))
        .await
        .unwrap();

    set_persona_skills(&world.pool, actor, world.persona, &[notes.id])
        .await
        .unwrap();
    set_persona_skills(&world.pool, actor, world.persona, &[notes.id, checks.id])
        .await
        .unwrap();
    set_project_skills(&world.pool, actor, world.project, &[checks.id])
        .await
        .unwrap();

    let persona = audit_details(&world.pool, "persona.update").await;
    assert_eq!(persona.len(), 2);
    assert_eq!(
        persona[1]["before"]["skills"],
        serde_json::json!(["release-notes"])
    );
    assert_eq!(
        persona[1]["after"]["skills"],
        serde_json::json!(["deploy-checks", "release-notes"])
    );
    let project = audit_details(&world.pool, "project.update").await;
    assert_eq!(
        project[0]["after"]["skills"],
        serde_json::json!(["deploy-checks"])
    );
    assert_eq!(
        persona_skill_ids(&world.pool, world.persona)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn an_unknown_skill_cannot_be_assigned() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let error = set_persona_skills(&world.pool, actor, world.persona, &[Uuid::now_v7()])
        .await
        .unwrap_err();
    assert!(matches!(error, DbError::NotFound(_)), "{error:?}");
}

#[tokio::test]
async fn a_failing_skills_write_leaves_the_fields_of_the_persona_unchanged() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let stored = crate::catalog::get_persona(&world.pool, world.persona)
        .await
        .unwrap()
        .unwrap();
    let input = PersonaInput {
        handle: stored.handle.clone(),
        display_name: "Renamed".into(),
        commit_email: stored.commit_email.clone(),
        description: stored.description.clone(),
        system_prompt: stored.system_prompt.clone(),
        harness: stored.harness.clone(),
        model: stored.model.clone(),
        model_provider_id: stored.model_provider_id,
    };

    let error = save_persona_with_skills(
        &world.pool,
        actor,
        Some(world.persona),
        &input,
        Some(&[Uuid::now_v7()]),
    )
    .await
    .unwrap_err();

    assert!(matches!(error, DbError::NotFound(_)), "{error:?}");
    let after = crate::catalog::get_persona(&world.pool, world.persona)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.display_name, stored.display_name);
    assert!(
        audit_details(&world.pool, "persona.update")
            .await
            .is_empty()
    );
}

fn builtin() -> RunSkill {
    RunSkill {
        name: "dark-factory-basics".to_string(),
        version: "0.1.0".to_string(),
        files: vec![SkillFile {
            path: "SKILL.md".to_string(),
            content: "basics".to_string(),
            executable: false,
        }],
    }
}

async fn run_of(world: &World) -> RunId {
    let (task, _) = crate::tasks::create_task(
        &world.pool,
        new_task(
            df_core::ProjectId::from_uuid(world.project),
            df_core::PersonaId::from_uuid(world.persona),
            Some("T"),
        ),
    )
    .await
    .unwrap();
    insert_run(&world.pool, task.id).await
}

#[tokio::test]
async fn a_run_gets_the_union_of_persona_and_project_skills_by_name() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let rust = create_skill(&world.pool, actor, &skill("rust-style", ""))
        .await
        .unwrap();
    let notes = create_skill(&world.pool, actor, &skill("release-notes", ""))
        .await
        .unwrap();
    let checks = create_skill(&world.pool, actor, &skill("deploy-checks", ""))
        .await
        .unwrap();
    create_skill(&world.pool, actor, &skill("unused", ""))
        .await
        .unwrap();
    set_persona_skills(&world.pool, actor, world.persona, &[rust.id, notes.id])
        .await
        .unwrap();
    set_project_skills(&world.pool, actor, world.project, &[notes.id, checks.id])
        .await
        .unwrap();

    let skills = skills_of(&world.pool, world.persona, world.project)
        .await
        .unwrap();

    let names: Vec<_> = skills
        .iter()
        .map(|record| record.skill.name.as_str())
        .collect();
    assert_eq!(names, ["deploy-checks", "release-notes", "rust-style"]);
}

#[tokio::test]
async fn the_snapshot_holds_builtin_and_instance_skills_with_their_content() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let mut with_file = skill("release-notes", "body");
    with_file.files.push(script());
    let notes = create_skill(&world.pool, actor, &with_file).await.unwrap();
    set_persona_skills(&world.pool, actor, world.persona, &[notes.id])
        .await
        .unwrap();
    let run = run_of(&world).await;

    let outcome = snapshot_run_skills(
        &world.pool,
        run,
        world.persona,
        world.project,
        vec![builtin()],
        usize::MAX,
    )
    .await
    .unwrap();

    let RunSkills::Snapshot(skills) = outcome else {
        panic!("expected a snapshot");
    };
    let names: Vec<_> = skills.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["dark-factory-basics", "release-notes"]);
    assert_eq!(skills[1].version, "1");
    let paths: Vec<_> = skills[1].files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["SKILL.md", "scripts/collect.sh"]);
    assert!(skills[1].files[1].executable);
    assert!(skills[1].files[0].content.contains("name: release-notes"));
}

#[tokio::test]
async fn a_later_read_returns_the_snapshot_after_an_edit_a_delete_and_a_changed_assignment() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let notes = create_skill(&world.pool, actor, &skill("release-notes", "v1"))
        .await
        .unwrap();
    set_persona_skills(&world.pool, actor, world.persona, &[notes.id])
        .await
        .unwrap();
    let run = run_of(&world).await;
    let first = snapshot_run_skills(
        &world.pool,
        run,
        world.persona,
        world.project,
        vec![builtin()],
        usize::MAX,
    )
    .await
    .unwrap();

    save_skill(&world.pool, actor, notes.id, &skill("release-notes", "v2"))
        .await
        .unwrap();
    let mut other_basics = builtin();
    other_basics.version = "0.2.0".to_string();
    let after_edit = snapshot_run_skills(
        &world.pool,
        run,
        world.persona,
        world.project,
        vec![other_basics],
        usize::MAX,
    )
    .await
    .unwrap();
    assert_eq!(after_edit, first);

    delete_skill(&world.pool, actor, notes.id).await.unwrap();
    let after_delete = snapshot_run_skills(
        &world.pool,
        run,
        world.persona,
        world.project,
        vec![builtin()],
        usize::MAX,
    )
    .await
    .unwrap();
    assert_eq!(after_delete, first);
}

#[tokio::test]
async fn skills_over_the_limit_are_not_snapshotted() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let notes = create_skill(
        &world.pool,
        actor,
        &skill("release-notes", &"x".repeat(1000)),
    )
    .await
    .unwrap();
    set_persona_skills(&world.pool, actor, world.persona, &[notes.id])
        .await
        .unwrap();
    let run = run_of(&world).await;

    let outcome = snapshot_run_skills(
        &world.pool,
        run,
        world.persona,
        world.project,
        vec![builtin()],
        500,
    )
    .await
    .unwrap();

    assert!(matches!(outcome, RunSkills::OverLimit { bytes } if bytes > 1000));
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM run_skills")
        .fetch_one(&world.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn concurrent_first_reads_of_one_run_deliver_the_same_snapshot() {
    let world = world().await;
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let notes = create_skill(&world.pool, actor, &skill("release-notes", ""))
        .await
        .unwrap();
    let checks = create_skill(&world.pool, actor, &skill("deploy-checks", ""))
        .await
        .unwrap();
    set_persona_skills(&world.pool, actor, world.persona, &[notes.id])
        .await
        .unwrap();
    let run = run_of(&world).await;

    let (first, second) = tokio::join!(
        snapshot_run_skills(
            &world.pool,
            run,
            world.persona,
            world.project,
            vec![builtin()],
            usize::MAX
        ),
        async {
            // The second connect selects a different set: the assignment changed in between.
            set_persona_skills(&world.pool, actor, world.persona, &[checks.id])
                .await
                .unwrap();
            snapshot_run_skills(
                &world.pool,
                run,
                world.persona,
                world.project,
                vec![builtin()],
                usize::MAX,
            )
            .await
        }
    );

    assert_eq!(first.unwrap(), second.unwrap());
}

#[tokio::test]
async fn the_snapshot_is_deleted_when_the_run_ends() {
    let world = world().await;
    let run = run_of(&world).await;
    sqlx::query("UPDATE runs SET state = 'running' WHERE id = $1")
        .bind(run.as_uuid())
        .execute(&world.pool)
        .await
        .unwrap();
    snapshot_run_skills(
        &world.pool,
        run,
        world.persona,
        world.project,
        vec![builtin()],
        usize::MAX,
    )
    .await
    .unwrap();

    let end = df_core::run_transition::RunEnd::failure(run, df_core::RunOutcome::Failed, "test");
    let events = crate::lifecycle_events::EventSinks::default();
    let env = crate::run_events::RunEnv::new(&events, 3, jiff::SignedDuration::from_mins(2));
    let ended = crate::runs::end_run(&world.pool, &end, &env).await.unwrap();
    assert!(ended.is_some());

    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM run_skills WHERE run_id = $1")
        .bind(run.as_uuid())
        .fetch_one(&world.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}
