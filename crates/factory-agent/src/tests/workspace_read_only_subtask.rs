//! The checkout of a read-only subtask (`workspace-lifecycle` "Read-only subtask checkout" and
//! "Checked-out commit recorded"): a detached checkout of its base task's branch with the history
//! of both branches local, and a notice naming the commit.

use std::path::{Path, PathBuf};

use df_proto::agent::v1::Workspace;
use df_proto::transcript::v1::{Notice, NoticeLevel};

use super::setup_test_remote_repo;
use crate::git::Git;
use crate::workspace::{PrepareResult, prepare_workspace};

const BRANCH: &str = "factory/task/DF-20";
const NOTICE: &str = "workspace.read_only_checkout";

struct Scenario {
    _temp: tempfile::TempDir,
    upstream: PathBuf,
    scratch: PathBuf,
    local: PathBuf,
    hooks: PathBuf,
    git: Git,
}

fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

impl Scenario {
    /// An upstream with `main` and a branch `factory/task/DF-20` of two commits.
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let upstream = setup_test_remote_repo(temp.path());
        // The runtime clones blobless: the upstream has to serve filtered fetches and the blobs
        // that a later diff asks for.
        for (key, value) in [
            ("uploadpack.allowFilter", "true"),
            ("uploadpack.allowAnySHA1InWant", "true"),
        ] {
            git_in(&upstream, &["config", key, value]);
        }
        let scratch = temp.path().join("scratch");
        git_in(
            temp.path(),
            &[
                "clone",
                upstream.to_str().unwrap(),
                scratch.to_str().unwrap(),
            ],
        );
        for (key, value) in [
            ("user.name", "Bot"),
            ("user.email", "bot@example.com"),
            ("commit.gpgsign", "false"),
        ] {
            git_in(&scratch, &["config", key, value]);
        }
        let local = temp.path().join("data").join("repo");
        let hooks = temp.path().join("hooks-empty");
        std::fs::create_dir_all(&hooks).expect("dir");
        let git = Git::new(&local)
            .allow_protocols(["https", "file"])
            .with_hooks_empty_dir(&hooks);
        let scenario = Self {
            _temp: temp,
            upstream,
            scratch,
            local,
            hooks,
            git,
        };
        git_in(&scenario.scratch, &["checkout", "-q", "-b", BRANCH]);
        scenario.commit("first.txt");
        scenario.commit("README.md");
        git_in(&scenario.scratch, &["push", "-q", "origin", BRANCH]);
        scenario
    }

    /// Commits `file` (new content each time) on the branch checked out in the scratch clone and
    /// returns the new tip.
    fn commit(&self, file: &str) -> String {
        let content = format!("{file} {}\n", uuid::Uuid::now_v7());
        std::fs::write(self.scratch.join(file), content).expect("write");
        git_in(&self.scratch, &["add", file]);
        git_in(&self.scratch, &["commit", "-q", "-m", file]);
        git_in(&self.scratch, &["rev-parse", "HEAD"])
    }

    fn push_branch(&self, branch: &str) {
        git_in(&self.scratch, &["push", "-q", "origin", branch]);
    }

    /// The workspace of a read-only subtask on `checked_out`, compared against `diff_base`.
    fn workspace(&self, checked_out: &str, diff_base: &str) -> Workspace {
        Workspace {
            repo_url: format!("file://{}", self.upstream.display()),
            base_branch: checked_out.into(),
            diff_base_branch: diff_base.into(),
            read_only: true,
            commit_identity: super::identity(),
            ..Default::default()
        }
    }

    async fn prepare(&self, workspace: &Workspace) -> PrepareResult {
        prepare_workspace(&self.git, &self.local, workspace, &self.hooks, None)
            .await
            .expect("prepare")
    }
}

fn checkout_notices(result: &PrepareResult) -> Vec<&Notice> {
    result.notices.iter().filter(|n| n.code == NOTICE).collect()
}

// Scenario "First run".
#[tokio::test]
async fn the_first_run_checks_out_the_head_of_the_base_tasks_branch_with_the_history_of_main() {
    let s = Scenario::new();
    let tip = git_in(&s.scratch, &["rev-parse", "HEAD"]);

    s.prepare(&s.workspace(BRANCH, "main")).await;

    assert_eq!(git_in(&s.local, &["rev-parse", "HEAD"]), tip);
    assert_eq!(
        git_in(&s.local, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "HEAD",
        "detached"
    );
    git_in(&s.local, &["merge-base", "HEAD", "origin/main"]);
    assert_eq!(
        git_in(&s.local, &["rev-parse", "--is-shallow-repository"]),
        "false"
    );
}

// Scenario "New run after new commits".
#[tokio::test]
async fn a_new_run_checks_out_the_new_head() {
    let s = Scenario::new();
    let workspace = s.workspace(BRANCH, "main");
    s.prepare(&workspace).await;
    s.commit("second.txt");
    let tip = s.commit("third.txt");
    s.push_branch(BRANCH);

    s.prepare(&workspace).await;

    assert_eq!(git_in(&s.local, &["rev-parse", "HEAD"]), tip);
    assert!(s.local.join("third.txt").exists());
}

// Scenarios "Base task merged" and "Base task marked Done without a merge": the checkout is
// whatever `base_branch` the control plane sends.
#[tokio::test]
async fn the_checkout_follows_the_base_branch_the_control_plane_sends() {
    let s = Scenario::new();
    let main_tip = git_in(&s.upstream, &["rev-parse", "refs/heads/main"]);
    let branch_tip = git_in(&s.upstream, &["rev-parse", &format!("refs/heads/{BRANCH}")]);
    assert_ne!(main_tip, branch_tip);

    s.prepare(&s.workspace("main", "main")).await;
    assert_eq!(git_in(&s.local, &["rev-parse", "HEAD"]), main_tip);

    s.prepare(&s.workspace(BRANCH, "main")).await;
    assert_eq!(git_in(&s.local, &["rev-parse", "HEAD"]), branch_tip);
}

// Scenario "Base task on an existing branch".
#[tokio::test]
async fn a_base_task_on_an_existing_branch_is_checked_out_and_compared_with_main() {
    let s = Scenario::new();
    git_in(
        &s.scratch,
        &["checkout", "-q", "-b", "renovate/serde-1.x", "origin/main"],
    );
    let tip = s.commit("Cargo.lock");
    s.push_branch("renovate/serde-1.x");

    let result = s.prepare(&s.workspace("renovate/serde-1.x", "main")).await;

    assert_eq!(git_in(&s.local, &["rev-parse", "HEAD"]), tip);
    let notice = &checkout_notices(&result)[0].message;
    assert!(
        notice.contains("`renovate/serde-1.x`") && notice.contains("1 commit ahead of `main`"),
        "{notice}"
    );
}

// Scenario "First run": `git diff origin/main...HEAD` needs the blob of `README.md` as it is on
// `main`, which the blobless clone does not have.
#[tokio::test]
async fn a_diff_against_main_fetches_the_missing_blobs_through_the_remote() {
    let s = Scenario::new();
    s.prepare(&s.workspace(BRANCH, "main")).await;

    let diff = git_in(&s.local, &["diff", "--stat", "origin/main...HEAD"]);

    assert!(
        diff.contains("README.md") && diff.contains("first.txt"),
        "{diff}"
    );
}

// Scenario "Notice per run".
#[tokio::test]
async fn the_notice_names_branch_commit_diff_base_merge_base_and_commits_ahead() {
    let s = Scenario::new();
    s.commit("second.txt");
    let tip = s.commit("third.txt");
    s.push_branch(BRANCH);
    let merge_base = git_in(&s.upstream, &["rev-parse", "refs/heads/main"]);

    let result = s.prepare(&s.workspace(BRANCH, "main")).await;

    let notices = checkout_notices(&result);
    assert_eq!(notices.len(), 1, "{:?}", result.notices);
    assert_eq!(notices[0].level, NoticeLevel::Info as i32);
    assert_eq!(
        notices[0].message,
        format!(
            "Checked out `{BRANCH}` at `{tip}`, 4 commits ahead of `main` (merge base `{merge_base}`)"
        )
    );
}

#[test]
fn the_notice_leaves_out_a_count_or_merge_base_git_could_not_give() {
    use crate::workspace::checkout_message;

    let full = checkout_message("b", "abc", "main", Some(3), Some("def"));
    assert_eq!(
        full,
        "Checked out `b` at `abc`, 3 commits ahead of `main` (merge base `def`)"
    );
    let no_count = checkout_message("b", "abc", "main", None, Some("def"));
    assert!(!no_count.contains("ahead"), "{no_count}");
    assert!(no_count.contains("(merge base `def`)"), "{no_count}");
    let no_merge_base = checkout_message("b", "abc", "main", Some(1), None);
    assert_eq!(
        no_merge_base,
        "Checked out `b` at `abc`, 1 commit ahead of `main`"
    );
}

// Scenario "Empty checkout".
#[tokio::test]
async fn a_branch_recreated_from_main_has_zero_commits_ahead() {
    let s = Scenario::new();
    git_in(&s.scratch, &["checkout", "-q", "-B", BRANCH, "origin/main"]);
    git_in(&s.scratch, &["push", "-q", "--force", "origin", BRANCH]);

    let result = s.prepare(&s.workspace(BRANCH, "main")).await;

    let notice = &checkout_notices(&result)[0].message;
    assert!(notice.contains("0 commits ahead of `main`"), "{notice}");
}

// Scenario "Chat".
#[tokio::test]
async fn a_workspace_without_a_diff_base_branch_writes_no_notice() {
    let s = Scenario::new();

    let result = s.prepare(&s.workspace("main", "")).await;

    assert!(checkout_notices(&result).is_empty());
}

#[tokio::test]
async fn a_missing_diff_base_is_named_instead_of_failing_the_prepare() {
    let s = Scenario::new();

    let result = s.prepare(&s.workspace(BRANCH, "gone")).await;

    let notice = &checkout_notices(&result)[0].message;
    assert!(notice.contains("`gone` is not on the remote"), "{notice}");
}
