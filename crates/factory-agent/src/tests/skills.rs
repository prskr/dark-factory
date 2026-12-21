//! Skill delivery (`iter4-skills`, `acp-harness`): the runtime replaces the skill directories below
//! `HOME`, checks the paths first, never follows links and reports clashing repository skills.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

use df_proto::agent::v1::{AcpHarness, HarnessFile, Skill, SkillFile};
use df_proto::transcript::v1::NoticeLevel;

use super::RunScenario;
use crate::harness::prepare_harness_environment;
use crate::skills::{deliver, notices};

fn file(path: &str, content: &str, executable: bool) -> SkillFile {
    SkillFile {
        path: path.into(),
        content: content.into(),
        executable,
    }
}

fn skill(name: &str, files: Vec<SkillFile>) -> Skill {
    Skill {
        name: name.into(),
        version: "4".into(),
        files,
    }
}

fn md(name: &str) -> Skill {
    skill(
        name,
        vec![file("SKILL.md", &format!("text of {name}"), false)],
    )
}

fn claude(skills: Vec<Skill>) -> AcpHarness {
    AcpHarness {
        skills_dir: ".claude/skills".into(),
        repository_skill_dirs: vec![".claude/skills".into()],
        skills,
        ..AcpHarness::default()
    }
}

fn home() -> (tempfile::TempDir, std::path::PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    (temp, home)
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn mode(path: impl AsRef<Path>) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Whether the file modes bind this process; `root` ignores them.
fn modes_bind(temp: &Path) -> bool {
    let probe = temp.join("probe");
    fs::create_dir_all(&probe).unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o555)).unwrap();
    let binds = fs::write(probe.join("file"), "x").is_err();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o755)).unwrap();
    binds
}

/// Makes `dir` and everything below it writable, so a tempdir can be cleaned up and edited.
fn unlock(dir: &Path) {
    for entry in walk(dir) {
        if !fs::symlink_metadata(&entry)
            .unwrap()
            .file_type()
            .is_symlink()
        {
            fs::set_permissions(&entry, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut all = vec![dir.to_path_buf()];
    if fs::symlink_metadata(dir).unwrap().file_type().is_dir() {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        for entry in fs::read_dir(dir).unwrap() {
            all.extend(walk(&entry.unwrap().path()));
        }
    }
    all
}

#[test]
fn skills_are_written_below_the_skill_directory_with_their_supporting_files() {
    let (_temp, home) = home();
    let acp = claude(vec![
        md("dark-factory-basics"),
        skill(
            "release-notes",
            vec![
                file("SKILL.md", "notes", false),
                file("scripts/collect.sh", "echo collect\n", true),
            ],
        ),
    ]);

    deliver(&home, &acp).unwrap();

    let base = home.join(".claude/skills");
    assert_eq!(
        read(base.join("dark-factory-basics/SKILL.md")),
        "text of dark-factory-basics"
    );
    assert_eq!(
        read(base.join("release-notes/scripts/collect.sh")),
        "echo collect\n"
    );
}

#[test]
fn skill_files_and_directories_are_read_only_and_scripts_executable() {
    let (_temp, home) = home();
    let acp = claude(vec![skill(
        "release-notes",
        vec![
            file("SKILL.md", "notes", false),
            file("scripts/collect.sh", "echo collect\n", true),
        ],
    )]);

    deliver(&home, &acp).unwrap();

    let base = home.join(".claude/skills");
    assert_eq!(mode(base.join("release-notes/SKILL.md")), 0o444);
    assert_eq!(mode(base.join("release-notes/scripts/collect.sh")), 0o555);
    for dir in [
        base.clone(),
        base.join("release-notes"),
        base.join("release-notes/scripts"),
    ] {
        assert_eq!(mode(&dir), 0o555, "{}", dir.display());
    }
    // The parent directory belongs to the harness.
    assert_eq!(mode(home.join(".claude")), 0o755);
    unlock(&home);
}

#[test]
fn a_write_to_a_delivered_skill_fails_with_permission_denied() {
    let (temp, home) = home();
    deliver(&home, &claude(vec![md("release-notes")])).unwrap();
    let skill_md = home.join(".claude/skills/release-notes/SKILL.md");

    // The modes are what makes the write fail; root ignores them, so the write is tried only for
    // a user they bind.
    assert_eq!(mode(&skill_md), 0o444);
    if modes_bind(temp.path()) {
        let error = fs::OpenOptions::new()
            .append(true)
            .open(&skill_md)
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }
    unlock(&home);
}

#[test]
fn a_script_marked_executable_can_be_run() {
    let (_temp, home) = home();
    let acp = claude(vec![skill(
        "release-notes",
        vec![
            file("SKILL.md", "notes", false),
            file("scripts/collect.sh", "#!/bin/sh\necho collected\n", true),
        ],
    )]);
    deliver(&home, &acp).unwrap();

    let output =
        std::process::Command::new(home.join(".claude/skills/release-notes/scripts/collect.sh"))
            .output()
            .unwrap();

    assert_eq!(String::from_utf8_lossy(&output.stdout), "collected\n");
    unlock(&home);
}

#[test]
fn a_fresh_home_gets_the_skill_directory_created() {
    let (_temp, home) = home();
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0);

    deliver(&home, &claude(vec![md("dark-factory-basics")])).unwrap();

    assert!(
        home.join(".claude/skills/dark-factory-basics/SKILL.md")
            .is_file()
    );
    unlock(&home);
}

#[test]
fn a_skill_removed_from_the_assignment_is_gone_on_a_reused_home() {
    let (_temp, home) = home();
    deliver(
        &home,
        &claude(vec![md("dark-factory-basics"), md("release-notes")]),
    )
    .unwrap();

    deliver(&home, &claude(vec![md("dark-factory-basics")])).unwrap();

    assert!(home.join(".claude/skills/dark-factory-basics").is_dir());
    assert!(!home.join(".claude/skills/release-notes").exists());
    unlock(&home);
}

#[test]
fn a_skill_planted_by_the_agent_is_gone_in_the_next_run() {
    let (_temp, home) = home();
    deliver(&home, &claude(vec![md("dark-factory-basics")])).unwrap();
    unlock(&home);
    fs::create_dir_all(home.join(".claude/skills/deploy")).unwrap();
    fs::write(home.join(".claude/skills/deploy/SKILL.md"), "planted").unwrap();

    deliver(&home, &claude(vec![md("dark-factory-basics")])).unwrap();

    assert!(!home.join(".claude/skills/deploy").exists());
    unlock(&home);
}

#[test]
fn an_empty_assignment_leaves_the_skill_directory_absent() {
    let (_temp, home) = home();
    deliver(&home, &claude(vec![md("release-notes")])).unwrap();

    deliver(&home, &claude(Vec::new())).unwrap();

    assert!(!home.join(".claude/skills").exists());
    assert!(home.join(".claude").is_dir());
}

#[test]
fn other_global_skill_directories_are_emptied_and_nothing_is_written_there() {
    let (_temp, home) = home();
    let planted = home.join(".agents/skills/deploy");
    fs::create_dir_all(&planted).unwrap();
    fs::write(planted.join("SKILL.md"), "planted").unwrap();
    let acp = AcpHarness {
        skills_dir: ".config/opencode/skills".into(),
        other_home_skill_dirs: vec![".claude/skills".into(), ".agents/skills".into()],
        skills: vec![md("release-notes")],
        ..AcpHarness::default()
    };

    deliver(&home, &acp).unwrap();

    assert!(!home.join(".agents/skills").exists());
    assert!(!home.join(".claude/skills").exists());
    assert!(
        home.join(".config/opencode/skills/release-notes/SKILL.md")
            .is_file()
    );
    unlock(&home);
}

#[test]
fn without_a_skill_directory_nothing_below_home_is_touched() {
    let (_temp, home) = home();
    fs::create_dir_all(home.join(".claude/skills/own")).unwrap();
    fs::write(home.join(".claude/skills/own/SKILL.md"), "mine").unwrap();
    let acp = AcpHarness {
        skills_dir: String::new(),
        skills: vec![skill("release-notes", Vec::new())],
        ..AcpHarness::default()
    };

    deliver(&home, &acp).unwrap();

    assert_eq!(read(home.join(".claude/skills/own/SKILL.md")), "mine");
}

#[test]
fn a_skill_directory_that_is_home_fails_and_removes_nothing() {
    let (_temp, home) = home();
    fs::write(home.join("keep.txt"), "keep").unwrap();
    for dir in [".", "", "..", "/abs", "a/../b", "a//b"] {
        let acp = AcpHarness {
            skills_dir: dir.into(),
            skills: vec![md("release-notes")],
            ..AcpHarness::default()
        };
        // An empty path means "no skill directory", the others are invalid.
        let result = deliver(&home, &acp);
        assert_eq!(result.is_err(), !dir.is_empty(), "{dir:?}");
    }
    assert_eq!(read(home.join("keep.txt")), "keep");
}

#[test]
fn a_skill_file_path_that_escapes_the_skill_fails_and_writes_nothing() {
    let (_temp, home) = home();
    fs::write(home.join(".bashrc"), "mine").unwrap();
    fs::create_dir_all(home.join(".claude/skills/old")).unwrap();
    for path in ["../../.bashrc", "/etc/x", "a/../../x", "", "a//b"] {
        let acp = claude(vec![skill("release-notes", vec![file(path, "x", false)])]);
        assert!(deliver(&home, &acp).is_err(), "{path:?}");
    }
    for name in ["../x", "a/b", "", ".", ".."] {
        assert!(deliver(&home, &claude(vec![md(name)])).is_err(), "{name:?}");
    }

    assert_eq!(read(home.join(".bashrc")), "mine");
    assert!(
        home.join(".claude/skills/old").is_dir(),
        "nothing was removed"
    );
}

#[test]
fn two_skills_with_the_same_name_fail() {
    let (_temp, home) = home();
    let acp = claude(vec![md("release-notes"), md("release-notes")]);
    assert!(deliver(&home, &acp).is_err());
}

#[test]
fn a_skill_directory_overlapping_a_harness_file_fails_and_keeps_the_file() {
    let (_temp, home) = home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude/CLAUDE.md"), "persona prompt").unwrap();
    let mut acp = claude(vec![md("release-notes")]);
    acp.skills_dir = ".claude".into();
    acp.files = vec![HarnessFile {
        path: ".claude/CLAUDE.md".into(),
        content: "new".into(),
    }];

    let result = deliver(&home, &acp);

    assert!(result.is_err());
    assert_eq!(read(home.join(".claude/CLAUDE.md")), "persona prompt");
}

#[test]
fn skill_directories_that_overlap_each_other_fail() {
    let (_temp, home) = home();
    let mut acp = claude(vec![md("release-notes")]);
    acp.other_home_skill_dirs = vec![".claude/skills/nested".into()];
    assert!(deliver(&home, &acp).is_err());
}

#[test]
fn a_home_that_is_a_symlink_fails_and_removes_nothing_below_its_target() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = temp.path().join("runtime");
    fs::create_dir_all(runtime.join(".claude/skills/precious")).unwrap();
    let home = temp.path().join("home");
    symlink(&runtime, &home).unwrap();

    let result = deliver(&home, &claude(vec![md("release-notes")]));

    assert!(result.is_err());
    assert!(runtime.join(".claude/skills/precious").is_dir());
}

#[test]
fn a_home_below_a_symlink_fails() {
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    fs::create_dir_all(real.join("home")).unwrap();
    symlink(&real, temp.path().join("alias")).unwrap();

    let result = deliver(
        &temp.path().join("alias/home"),
        &claude(vec![md("release-notes")]),
    );

    assert!(result.is_err());
}

#[test]
fn a_symlinked_skill_directory_is_replaced_and_its_target_is_unchanged() {
    let (temp, home) = home();
    let repo_skills = temp.path().join("repo/.claude/skills");
    fs::create_dir_all(repo_skills.join("bazel")).unwrap();
    fs::write(repo_skills.join("bazel/SKILL.md"), "repository").unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    symlink(&repo_skills, home.join(".claude/skills")).unwrap();

    deliver(&home, &claude(vec![md("release-notes")])).unwrap();

    assert!(
        !fs::symlink_metadata(home.join(".claude/skills"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(home.join(".claude/skills/release-notes/SKILL.md").is_file());
    assert_eq!(read(repo_skills.join("bazel/SKILL.md")), "repository");
    assert!(!repo_skills.join("release-notes").exists());
    unlock(&home);
}

#[test]
fn a_symlink_in_place_of_a_parent_directory_is_replaced_and_its_target_is_unchanged() {
    let (temp, home) = home();
    let target = temp.path().join("repo/.claude");
    fs::create_dir_all(target.join("skills/bazel")).unwrap();
    fs::write(target.join("skills/bazel/SKILL.md"), "repository").unwrap();
    symlink(&target, home.join(".claude")).unwrap();

    deliver(&home, &claude(vec![md("release-notes")])).unwrap();

    assert!(home.join(".claude/skills/release-notes/SKILL.md").is_file());
    assert_eq!(read(target.join("skills/bazel/SKILL.md")), "repository");
    assert!(!target.join("skills/release-notes").exists());
    unlock(&home);
}

#[test]
fn links_to_runtime_files_inside_the_skill_directory_are_removed_and_the_targets_unchanged() {
    let (temp, home) = home();
    let runtime = temp.path().join("runtime");
    fs::create_dir_all(&runtime).unwrap();
    let secret = runtime.join("token");
    fs::write(&secret, "secret").unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
    let skill_dir = home.join(".claude/skills/x");
    fs::create_dir_all(&skill_dir).unwrap();
    symlink(&secret, skill_dir.join("symlink")).unwrap();
    fs::hard_link(&secret, skill_dir.join("hardlink")).unwrap();
    // The links are the only thing the next run must remove: lock the directory like a run would.
    fs::set_permissions(&skill_dir, fs::Permissions::from_mode(0o555)).unwrap();

    deliver(&home, &claude(vec![md("release-notes")])).unwrap();

    assert!(!skill_dir.exists());
    assert_eq!(read(&secret), "secret");
    assert_eq!(mode(&secret), 0o600);
    assert_eq!(fs::metadata(&secret).unwrap().nlink(), 1);
    unlock(&home);
}

#[test]
fn files_the_agent_made_writable_are_replaced_with_the_delivered_content() {
    let (_temp, home) = home();
    deliver(&home, &claude(vec![md("release-notes")])).unwrap();
    let skill_md = home.join(".claude/skills/release-notes/SKILL.md");
    fs::set_permissions(
        home.join(".claude/skills/release-notes"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fs::set_permissions(&skill_md, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&skill_md, "changed by the agent").unwrap();

    deliver(&home, &claude(vec![md("release-notes")])).unwrap();

    assert_eq!(read(&skill_md), "text of release-notes");
    assert_eq!(mode(&skill_md), 0o444);
    unlock(&home);
}

#[test]
fn harness_files_are_written_after_the_skills_and_a_skill_error_leaves_them_alone() {
    let (_temp, home) = home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude/CLAUDE.md"), "old prompt").unwrap();
    let mut acp = claude(vec![md("release-notes")]);
    acp.files = vec![HarnessFile {
        path: ".claude/CLAUDE.md".into(),
        content: "new prompt".into(),
    }];
    let assign = |acp: AcpHarness| df_proto::agent::v1::Assign {
        harness: Some(df_proto::agent::v1::Harness {
            kind: Some(df_proto::agent::v1::harness::Kind::Acp(acp)),
        }),
        ..df_proto::agent::v1::Assign::default()
    };

    prepare_harness_environment(&assign(acp.clone()), &home).unwrap();
    assert_eq!(read(home.join(".claude/CLAUDE.md")), "new prompt");
    assert!(home.join(".claude/skills/release-notes/SKILL.md").is_file());

    acp.files[0].content = "newer prompt".into();
    acp.skills[0].files[0].path = "../escape".into();
    let result = prepare_harness_environment(&assign(acp), &home);

    assert!(result.is_err());
    assert_eq!(read(home.join(".claude/CLAUDE.md")), "new prompt");
    unlock(&home);
}

fn notice_codes(acp: &AcpHarness, repo: &Path) -> Vec<(String, i32, String)> {
    notices(acp, repo)
        .into_iter()
        .map(|n| (n.code, n.level, n.message))
        .collect()
}

#[test]
fn the_delivered_notice_lists_each_skill_with_its_version() {
    let temp = tempfile::tempdir().unwrap();
    let acp = claude(vec![md("dark-factory-basics"), md("release-notes")]);

    let notices = notice_codes(&acp, temp.path());

    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].0, "skills.delivered");
    assert_eq!(notices[0].1, NoticeLevel::Info as i32);
    assert!(
        notices[0]
            .2
            .contains("dark-factory-basics@4, release-notes@4"),
        "{}",
        notices[0].2
    );
}

#[test]
fn a_harness_without_a_skill_directory_gets_the_unsupported_warning() {
    let temp = tempfile::tempdir().unwrap();
    let acp = AcpHarness {
        skills: vec![
            skill("dark-factory-basics", Vec::new()),
            skill("release-notes", Vec::new()),
        ],
        ..AcpHarness::default()
    };

    let notices = notice_codes(&acp, temp.path());

    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].0, "skills.unsupported");
    assert_eq!(notices[0].1, NoticeLevel::Warning as i32);
    assert!(
        notices[0].2.contains("dark-factory-basics@4"),
        "{}",
        notices[0].2
    );
    assert!(notices[0].2.contains("release-notes@4"), "{}", notices[0].2);
}

#[test]
fn a_repository_skill_with_the_name_of_a_factory_skill_gets_a_warning_and_stays() {
    let temp = tempfile::tempdir().unwrap();
    let clash = temp.path().join(".claude/skills/release-notes");
    fs::create_dir_all(&clash).unwrap();
    fs::write(clash.join("SKILL.md"), "repository").unwrap();
    let other = temp.path().join(".claude/skills/bazel");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("SKILL.md"), "bazel").unwrap();
    let acp = claude(vec![md("dark-factory-basics"), md("release-notes")]);

    let notices = notice_codes(&acp, temp.path());

    let shadowed: Vec<_> = notices
        .iter()
        .filter(|n| n.0 == "skills.repository_skill_shadowed")
        .collect();
    assert_eq!(shadowed.len(), 1, "{notices:?}");
    assert_eq!(shadowed[0].1, NoticeLevel::Warning as i32);
    assert!(
        shadowed[0].2.contains(".claude/skills/release-notes"),
        "{}",
        shadowed[0].2
    );
    assert!(
        shadowed[0].2.contains("`release-notes`"),
        "{}",
        shadowed[0].2
    );
    assert_eq!(read(clash.join("SKILL.md")), "repository");
}

#[test]
fn every_repository_skill_directory_is_checked() {
    let temp = tempfile::tempdir().unwrap();
    for dir in [".opencode/skills", ".agents/skills"] {
        let clash = temp.path().join(dir).join("release-notes");
        fs::create_dir_all(&clash).unwrap();
        fs::write(clash.join("SKILL.md"), "repository").unwrap();
    }
    let acp = AcpHarness {
        skills_dir: ".config/opencode/skills".into(),
        repository_skill_dirs: vec![
            ".opencode/skills".into(),
            ".claude/skills".into(),
            ".agents/skills".into(),
        ],
        skills: vec![md("release-notes")],
        ..AcpHarness::default()
    };

    let notices = notice_codes(&acp, temp.path());

    let messages: Vec<_> = notices
        .iter()
        .filter(|n| n.0 == "skills.repository_skill_shadowed")
        .map(|n| n.2.clone())
        .collect();
    assert_eq!(messages.len(), 2, "{notices:?}");
    assert!(
        messages
            .iter()
            .any(|m| m.contains(".opencode/skills/release-notes"))
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains(".agents/skills/release-notes"))
    );
}

#[test]
fn a_run_without_skills_has_no_skill_notice() {
    let temp = tempfile::tempdir().unwrap();
    assert!(notices(&AcpHarness::default(), temp.path()).is_empty());
}

/// Commits `path` with `content` to the upstream of `scenario`, so the clone of the run contains
/// it.
fn commit_to_upstream(scenario: &RunScenario, path: &str, content: &str) {
    let work = scenario.temp.path().join("seed");
    super::clone_for_workspace_test(&scenario.upstream, &work);
    let file = work.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, content).unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&work)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["add", path]);
    git(&["commit", "--no-gpg-sign", "-m", "repository skill"]);
    git(&["push", "origin", "main"]);
}

#[tokio::test]
async fn a_repository_vibe_skill_with_the_name_of_a_factory_skill_gets_a_warning() {
    // Scenario "Repository skill with the same name" of the `mistral-vibe` profile
    // (`mistral-vibe-harness`): the run gets `release-notes`, the repository contains
    // `.vibe/skills/release-notes/SKILL.md`, and a `skills.repository_skill_shadowed` notice
    // names it. The directories are those the control plane renders from the profile (design D3);
    // the runtime reads them from `Assign` and needs no harness-specific code.
    let script = r#"
sessions:
  new:
    - - say: "done"
      - end: end_turn
"#;
    let Some(scenario) = RunScenario::new("run-vibe-skill-shadow", script) else {
        return;
    };
    commit_to_upstream(
        &scenario,
        ".vibe/skills/release-notes/SKILL.md",
        "repository",
    );
    // `main` creates the directories of the run before `run_session`; the scenario assembles the
    // parameters directly, so it creates `HOME` itself.
    fs::create_dir_all(scenario.home_dir()).unwrap();

    let (_, messages) = scenario
        .skills(
            ".vibe/skills",
            &[".agents/skills"],
            &[".vibe/skills", ".agents/skills"],
            vec![md("release-notes")],
        )
        .release_up_front()
        .run(|_, _| {})
        .await;

    let shadowed: Vec<_> = messages
        .iter()
        .filter_map(|message| match &message.body {
            Some(df_proto::agent::v1::agent_message::Body::TranscriptEvent(event)) => {
                match &event.kind {
                    Some(df_proto::transcript::v1::event::Kind::Notice(notice))
                        if notice.code == "skills.repository_skill_shadowed" =>
                    {
                        Some(notice)
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    assert_eq!(shadowed.len(), 1, "{messages:?}");
    assert_eq!(shadowed[0].level, NoticeLevel::Warning as i32);
    assert!(
        shadowed[0].message.contains(".vibe/skills/release-notes"),
        "{}",
        shadowed[0].message
    );
}
