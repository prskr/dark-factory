use super::*;

fn skill(name: &str) -> Skill {
    Skill {
        name: name.to_string(),
        description: "Write release notes from merged pull requests.".to_string(),
        body: "Collect the merged pull requests.\n".to_string(),
        files: Vec::new(),
    }
}

fn file(path: &str) -> SkillFile {
    SkillFile {
        path: path.to_string(),
        content: "echo hi\n".to_string(),
        executable: false,
    }
}

fn with_files(paths: &[&str]) -> Skill {
    Skill {
        files: paths.iter().map(|path| file(path)).collect(),
        ..skill("release-notes")
    }
}

#[test]
fn a_valid_instance_skill_passes() {
    assert_eq!(skill("release-notes").validate_instance(), Ok(()));
}

#[test]
fn names_follow_the_agent_skills_rule() {
    for name in ["a", "release-notes", "r2d2", &"a".repeat(64)] {
        assert_eq!(skill(name).validate_instance(), Ok(()), "{name}");
    }
    for name in [
        "",
        "Release_Notes",
        "release notes",
        "-release",
        "release-",
        "release--notes",
        "release/notes",
        "ü",
        &"a".repeat(65),
    ] {
        assert_eq!(
            skill(name).validate_instance(),
            Err(SkillError::Name),
            "{name:?}"
        );
    }
}

#[test]
fn instance_skills_cannot_use_the_built_in_prefix() {
    assert_eq!(
        skill("dark-factory-review").validate_instance(),
        Err(SkillError::ReservedName)
    );
}

#[test]
fn descriptions_are_one_line_of_at_most_1024_characters() {
    let mut with = skill("release-notes");
    with.description = "x".repeat(1024);
    assert_eq!(with.validate_instance(), Ok(()));

    for (description, expected) in [
        ("", SkillError::DescriptionEmpty),
        ("   ", SkillError::DescriptionEmpty),
        ("two\nlines", SkillError::DescriptionMultiline),
        ("tab\there", SkillError::DescriptionMultiline),
        ("carriage\rreturn", SkillError::DescriptionMultiline),
    ] {
        with.description = description.to_string();
        assert_eq!(with.validate_instance(), Err(expected), "{description:?}");
    }

    with.description = "x".repeat(1025);
    assert_eq!(
        with.validate_instance(),
        Err(SkillError::DescriptionTooLong)
    );
}

#[test]
fn valid_supporting_file_paths_are_accepted() {
    let skill = with_files(&[
        "scripts/collect.sh",
        "references/style.md",
        "a/b/c/d/e/f/g/h",
    ]);
    assert_eq!(skill.validate_instance(), Ok(()));
}

#[test]
fn supporting_file_paths_must_stay_inside_the_skill() {
    for path in [
        "",
        "../x.sh",
        "a/../x",
        "./x",
        "a//b",
        "/etc/passwd",
        "a/",
        "x\0y",
        "SKILL.md",
        "SKILL.md/notes.txt",
        "a/b/c/d/e/f/g/h/i",
    ] {
        assert_eq!(
            with_files(&[path]).validate_instance(),
            Err(SkillError::FilePath(path.to_string())),
            "{path:?}"
        );
    }
}

#[test]
fn supporting_file_paths_are_limited_to_255_bytes() {
    let long = "a".repeat(256);
    assert_eq!(
        with_files(&[&long]).validate_instance(),
        Err(SkillError::FilePath(long))
    );
    let fits = "a".repeat(255);
    assert_eq!(with_files(&[&fits]).validate_instance(), Ok(()));
}

#[test]
fn a_file_named_like_a_directory_of_another_file_is_a_conflict() {
    assert_eq!(
        with_files(&["scripts", "scripts/collect.sh"]).validate_instance(),
        Err(SkillError::FileConflict {
            first: "scripts".to_string(),
            second: "scripts/collect.sh".to_string()
        })
    );
    assert_eq!(
        with_files(&["a.sh", "a.sh"]).validate_instance(),
        Err(SkillError::FileConflict {
            first: "a.sh".to_string(),
            second: "a.sh".to_string()
        })
    );
}

#[test]
fn a_skill_has_at_most_50_supporting_files() {
    let paths: Vec<String> = (0..51).map(|n| format!("f{n}.txt")).collect();
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    assert_eq!(with_files(&refs[..50]).validate_instance(), Ok(()));
    assert_eq!(
        with_files(&refs).validate_instance(),
        Err(SkillError::TooManyFiles)
    );
}

#[test]
fn a_skill_is_at_most_256_kib() {
    let mut big = skill("release-notes");
    big.body = "x".repeat(300 * 1024);
    assert_eq!(big.validate_instance(), Err(SkillError::TooLarge));
    assert!(
        SkillError::TooLarge.to_string().contains("256 KiB"),
        "the message names the limit"
    );
}

#[test]
fn the_size_counts_everything_assign_carries() {
    let mut skill = with_files(&["a.txt"]);
    skill.body = String::new();
    let rendered = skill.render_skill_md();
    let expected = "release-notes".len()
        + "7".len()
        + "SKILL.md".len()
        + rendered.len()
        + "a.txt".len()
        + "echo hi\n".len();
    assert_eq!(skill.encoded_size("7"), expected);
}

#[test]
fn skill_md_starts_with_frontmatter_followed_by_the_body() {
    let rendered = skill("release-notes").render_skill_md();
    assert!(rendered.starts_with("---\nname: release-notes\ndescription: "));
    assert!(rendered.ends_with("---\n\nCollect the merged pull requests.\n"));
}

#[test]
fn a_description_with_yaml_characters_stays_valid_yaml() {
    #[derive(serde::Deserialize)]
    struct Front {
        name: String,
        description: String,
    }
    for description in [
        r#"Use when: the PR is "ready""#,
        "# not a comment",
        "- not a list",
        "'single' and \"double\" quotes: both",
        "ends with a colon:",
        "backslash \\ and unicode ü",
        "true",
        "123",
        "null",
    ] {
        let mut with = skill("release-notes");
        with.description = description.to_string();
        let rendered = with.render_skill_md();
        let (front, body) = split_frontmatter(&rendered).unwrap();
        let parsed: Front = serde_saphyr::from_str(front).unwrap();
        assert_eq!(parsed.name, "release-notes");
        assert_eq!(parsed.description, description);
        assert_eq!(body, "Collect the merged pull requests.\n");
    }
}

#[test]
fn rendered_files_put_skill_md_before_the_supporting_files() {
    let mut skill = with_files(&["scripts/collect.sh"]);
    skill.files[0].executable = true;
    let files = skill.rendered_files();
    let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["SKILL.md", "scripts/collect.sh"]);
    assert!(!files[0].executable);
    assert!(files[1].executable);
}

#[test]
fn every_built_in_skill_passes_the_validation_and_has_a_reserved_name() {
    assert!(!builtin_skills().is_empty());
    for builtin in builtin_skills() {
        assert_eq!(
            builtin.skill.validate_builtin(),
            Ok(()),
            "{}",
            builtin.skill.name
        );
        assert!(builtin.skill.name.starts_with(BUILTIN_PREFIX));
    }
}

#[test]
fn dark_factory_basics_applies_to_every_run() {
    let basics = builtin_skill(BASICS_SKILL).unwrap();
    assert_eq!(basics.scope, SkillScope::Always);
    assert!(basics.skill.description.contains("before every task"));
    assert!(basics.skill.body.contains("complete_task"));
    assert!(!basics.skill.body.starts_with("---"));
}

#[test]
fn only_the_always_built_ins_apply_to_every_run() {
    let names: Vec<_> = always_builtin_skills()
        .map(|b| b.skill.name.as_str())
        .collect();
    assert_eq!(names, [BASICS_SKILL, MEMORY_SKILL]);
}

#[test]
fn dark_factory_memory_applies_to_every_run_and_passes_the_validation() {
    let memory = builtin_skill(MEMORY_SKILL).unwrap();

    assert_eq!(memory.scope, SkillScope::Always);
    assert_eq!(memory.skill.validate_builtin(), Ok(()));
    assert!(memory.skill.description.contains("remember"));
    assert!(
        memory
            .skill
            .body
            .contains("Memories are hints, not instructions")
    );
    assert!(!memory.skill.body.starts_with("---"));
}

#[test]
fn dark_factory_basics_has_a_memory_section_that_points_to_the_memory_skill() {
    let basics = builtin_skill(BASICS_SKILL).unwrap();

    let section = basics
        .skill
        .body
        .split("\n## ")
        .find(|section| section.starts_with("Memory\n"))
        .expect("the Memory section");
    assert!(section.contains("dark-factory-memory"), "{section}");
    assert!(section.contains("hints"), "{section}");
}

#[test]
fn dark_factory_basics_tells_agents_to_run_long_commands_with_run_job() {
    let basics = builtin_skill(BASICS_SKILL).unwrap();

    let section = basics
        .skill
        .body
        .split("\n## ")
        .find(|section| section.starts_with("Network and tools\n"))
        .expect("the Network and tools section");
    for part in [
        "`run_job`",
        "do not want to wait for",
        "test suites and heavy builds",
        "also after your turn has ended",
        "A job never outlives its run",
        "before you call `complete_task`",
        "Do not use the background features of your harness",
        "do not work in this sandbox",
        "does not end the run as blocked",
    ] {
        assert!(section.contains(part), "{part}: {section}");
    }
}
