//! Unit and integration tests for `factory-agent`, one file per exercised module. Shared fixtures
//! live here.

use std::path::PathBuf;
use std::time::Duration;

use df_proto::agent::v1::{
    AcpHarness, AgentMessage, Assign, Budgets, Continuation, ControlMessage, Harness, Prompt,
    Release, ToolDescriptor, Workspace, control_message,
};
use tokio::sync::mpsc;

use crate::git::Git;
use crate::outbox::Outbox;
use crate::runner::{Confinement, RunDriverParams, RunExecutionResult, Timeouts, run_session};

mod branch_rewrite;
mod cli;
mod command_filter;
mod confinement;
mod connection;
mod connection_limits;
mod context_usage;
mod diff_limits;
mod git;
mod git_retry;
mod git_sign;
mod git_timeouts;
mod harness;
mod hidden_paths;
mod jobs;
mod mcp;
mod outbox;
mod push_rejections;
mod runner;
mod runner_idle;
mod runner_runtime;
mod runner_session_state;
mod session_pack;
mod session_restore;
mod skills;
mod stop_harness;
mod transcript;
mod workspace;
mod workspace_base;
mod workspace_finalize;
mod workspace_read_only;
mod workspace_read_only_subtask;

/// The persona identity of a test run: the control plane never sends an `Assign` without one.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the value of `Workspace::commit_identity`, which every test struct literal sets"
)]
fn identity() -> Option<df_proto::agent::v1::CommitIdentity> {
    Some(df_proto::agent::v1::CommitIdentity {
        name: "Linus".into(),
        email: "linus@example.org".into(),
    })
}

/// A `Release`, as the control plane sends it once the idle deadline passed. The runtime keeps
/// an early one, so tests queue it up front to end the idle wait after the last turn.
fn release_message() -> ControlMessage {
    ControlMessage {
        ack: 0,
        body: Some(control_message::Body::Release(Release {})),
    }
}

/// A control message body carrying one batch of `prompts`.
fn prompts_body(prompts: Vec<Prompt>) -> control_message::Body {
    control_message::Body::Prompts(df_proto::agent::v1::Prompts { prompts })
}

/// A prompt by `author_name` with one visible text block and no id.
fn authored_prompt(author_name: &str, text: &str) -> Prompt {
    use df_proto::transcript::v1::ContentBlock;

    Prompt {
        author_name: author_name.into(),
        content: vec![ContentBlock::text(text)],
        ..Default::default()
    }
}

/// An unauthored prompt `id` without content.
fn id_prompt(id: &str) -> Prompt {
    Prompt {
        prompt_id: id.into(),
        ..Default::default()
    }
}

/// An unauthored prompt `id` with one visible text block.
fn text_prompt(id: &str, text: &str) -> Prompt {
    Prompt {
        prompt_id: id.into(),
        ..authored_prompt("", text)
    }
}

/// Logs `body` through `log_outbound` at `filter` and returns the parsed JSON lines.
fn logged(filter: &str, body: &df_proto::agent::v1::agent_message::Body) -> Vec<serde_json::Value> {
    let (out, _guard) = df_telemetry::testing::capture(filter);
    crate::runner::log_outbound(body);
    out.text()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

pub(crate) fn setup_test_remote_repo(temp_dir: &std::path::Path) -> PathBuf {
    let upstream = temp_dir.join("upstream.git");
    // explicit branch: without `init.defaultBranch` HEAD would point to the never pushed `master`
    let status = std::process::Command::new("git")
        .args(["init", "--bare", "-b", "main", upstream.to_str().unwrap()])
        .status()
        .expect("git init bare");
    assert!(status.success());

    let init_repo = temp_dir.join("init_repo");
    let status = std::process::Command::new("git")
        .args([
            "clone",
            upstream.to_str().unwrap(),
            init_repo.to_str().unwrap(),
        ])
        .status()
        .expect("git clone");
    assert!(status.success());

    std::fs::write(init_repo.join("README.md"), "# Test Workspace\n").unwrap();
    std::process::Command::new("git")
        .args(["config", "user.name", "Bot"])
        .current_dir(&init_repo)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["config", "user.email", "bot@example.com"])
        .current_dir(&init_repo)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["config", "commit.gpgsign", "false"])
        .current_dir(&init_repo)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["checkout", "-b", "main"])
        .current_dir(&init_repo)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["add", "README.md"])
        .current_dir(&init_repo)
        .status()
        .unwrap();
    let status = std::process::Command::new("git")
        .args(["commit", "--no-gpg-sign", "-m", "init"])
        .current_dir(&init_repo)
        .status()
        .expect("git commit");
    assert!(status.success());
    let status = std::process::Command::new("git")
        .args(["push", "origin", "main"])
        .current_dir(&init_repo)
        .status()
        .expect("git push");
    assert!(status.success());

    upstream
}

/// Clones `upstream` into `dir` with a committer identity, for workspace tests.
fn clone_for_workspace_test(upstream: &std::path::Path, dir: &std::path::Path) {
    let run = |args: &[&str], cwd: Option<&std::path::Path>| {
        let mut cmd = std::process::Command::new("git");
        cmd.args(args);
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }
        assert!(cmd.output().expect("git").status.success(), "git {args:?}");
    };
    run(
        &["clone", upstream.to_str().unwrap(), dir.to_str().unwrap()],
        None,
    );
    run(&["config", "user.name", "Bot"], Some(dir));
    run(&["config", "user.email", "bot@example.com"], Some(dir));
    run(&["config", "commit.gpgsign", "false"], Some(dir));
}

/// Setup shared by the `run_session` scenarios: a temp directory with an upstream repository,
/// the script of the fake ACP agent, an `Assign` for it, the outbox and the channels.
///
/// Scenarios whose setup differs (two runs on one data directory, a different harness binary,
/// a cancel before `Assign`) assemble their own.
pub(crate) struct RunScenario {
    temp: tempfile::TempDir,
    run_id: String,
    upstream: PathBuf,
    script_file: PathBuf,
    fake_bin: PathBuf,
    runtime_exe: PathBuf,
    prompt: Option<String>,
    tools: Vec<ToolDescriptor>,
    budgets: Option<Budgets>,
    continuation: Option<Continuation>,
    /// `AcpHarness.session_state_dirs` and the archive of `Continuation.session_state`.
    session_state_dirs: Vec<String>,
    session_state: Vec<u8>,
    /// The skill fields of `AcpHarness`, as the control plane renders them from the profile.
    skills_dir: String,
    other_home_skill_dirs: Vec<String>,
    repository_skill_dirs: Vec<String>,
    skills: Vec<df_proto::agent::v1::Skill>,
    /// Extra variables of `AcpHarness.env`.
    harness_env: Vec<(String, String)>,
    memory_context: String,
    release_up_front: bool,
    timeouts: Timeouts,
    confinement: Confinement,
    harness_bin: Option<PathBuf>,
    base_env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
}

impl RunScenario {
    /// A run `run_id` of the fake ACP agent playing `script`, with one initial prompt "Start
    /// working". `None` when the helper binaries are not built (the scenario is skipped then).
    pub(crate) fn new(run_id: &str, script: &str) -> Option<Self> {
        let bin = |name: &str| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/debug")
                .join(name)
        };
        let fake_bin = std::env::var_os("FAKE_ACP_AGENT_BIN")
            .map_or_else(|| bin("fake-acp-agent"), PathBuf::from);
        let runtime_exe =
            std::env::var_os("DF_TEST_BIN").map_or_else(|| bin("factory-agent"), PathBuf::from);
        if !fake_bin.exists() || !runtime_exe.exists() {
            eprintln!("Skipping integration test: binaries not present");
            return None;
        }
        let fake_bin = fake_bin
            .canonicalize()
            .expect("resolve fake-acp-agent test binary");
        let runtime_exe = runtime_exe
            .canonicalize()
            .expect("resolve factory-agent test binary");
        let temp = tempfile::tempdir().unwrap();
        let upstream = setup_test_remote_repo(temp.path());
        let script_file = temp.path().join("script.yaml");
        std::fs::write(&script_file, script).unwrap();
        Some(Self {
            temp,
            run_id: run_id.to_string(),
            upstream,
            script_file,
            fake_bin,
            runtime_exe,
            prompt: Some("Start working".to_string()),
            tools: Vec::new(),
            budgets: None,
            continuation: None,
            session_state_dirs: Vec::new(),
            session_state: Vec::new(),
            skills_dir: String::new(),
            other_home_skill_dirs: Vec::new(),
            repository_skill_dirs: Vec::new(),
            skills: Vec::new(),
            harness_env: Vec::new(),
            memory_context: String::new(),
            release_up_front: false,
            timeouts: Timeouts::default(),
            confinement: Confinement::new(df_sandbox_contract::LandlockMode::Disabled),
            harness_bin: None,
            base_env: std::env::vars_os().collect(),
        })
    }

    /// The fake ACP agent binary the run starts.
    pub(crate) fn fake_bin(&self) -> PathBuf {
        self.fake_bin.clone()
    }

    /// Start the harness through `wrapper` (the runtime's own binary in production) when the
    /// confinement is enforced.
    pub(crate) fn wrapper(mut self, wrapper: PathBuf) -> Self {
        self.runtime_exe = wrapper;
        self
    }

    /// Start `bin` instead of the fake ACP agent; it receives the agent's arguments.
    pub(crate) fn harness_bin(mut self, bin: PathBuf) -> Self {
        self.harness_bin = Some(bin);
        self
    }

    /// An extra variable in the environment the runtime was started with.
    pub(crate) fn runtime_var(mut self, name: &str, value: &str) -> Self {
        self.base_env.push((name.into(), value.into()));
        self
    }

    pub(crate) fn confinement(mut self, confinement: Confinement) -> Self {
        self.confinement = confinement;
        self
    }

    /// Shorter waits for a harness that does not react.
    pub(crate) fn timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    /// The text of the initial prompt.
    pub(crate) fn prompt(mut self, text: &str) -> Self {
        self.prompt = Some(text.to_string());
        self
    }

    /// An initial prompt without content.
    pub(crate) fn empty_prompt(mut self) -> Self {
        self.prompt = None;
        self
    }

    pub(crate) fn tools(mut self, tools: Vec<ToolDescriptor>) -> Self {
        self.tools = tools;
        self
    }

    pub(crate) fn budgets(mut self, budgets: Budgets) -> Self {
        self.budgets = Some(budgets);
        self
    }

    /// Resume the harness session `session_id` of a previous run.
    pub(crate) fn continuation(mut self, session_id: &str, summary: &str) -> Self {
        self.continuation = Some(Continuation {
            harness_session_id: session_id.to_string(),
            summary: summary.to_string(),
            ..Default::default()
        });
        self
    }

    /// The harness declares `dirs` (below `HOME`) as its session state; `archive`, if not empty,
    /// is the stored state of the previous run (`Continuation.session_state`).
    pub(crate) fn session_state(mut self, dirs: &[&str], archive: &[u8]) -> Self {
        self.session_state_dirs = dirs.iter().map(ToString::to_string).collect();
        self.session_state = archive.to_vec();
        self
    }

    /// The skill directories of the harness and the skills of the run (`AcpHarness` skill fields),
    /// as the control plane renders them from the harness profile.
    pub(crate) fn skills(
        mut self,
        skills_dir: &str,
        other_home_skill_dirs: &[&str],
        repository_skill_dirs: &[&str],
        skills: Vec<df_proto::agent::v1::Skill>,
    ) -> Self {
        self.skills_dir = skills_dir.to_string();
        self.other_home_skill_dirs = other_home_skill_dirs
            .iter()
            .map(ToString::to_string)
            .collect();
        self.repository_skill_dirs = repository_skill_dirs
            .iter()
            .map(ToString::to_string)
            .collect();
        self.skills = skills;
        self
    }

    /// A variable in the environment of the harness (`AcpHarness.env`).
    pub(crate) fn harness_env(mut self, name: &str, value: &str) -> Self {
        self.harness_env.push((name.to_string(), value.to_string()));
        self
    }

    /// The memory block of the run (`Assign.memory_context`).
    pub(crate) fn memory_context(mut self, block: &str) -> Self {
        self.memory_context = block.to_string();
        self
    }

    /// Queue a `Release` before the run starts so the idle wait ends after the last turn.
    pub(crate) fn release_up_front(mut self) -> Self {
        self.release_up_front = true;
        self
    }

    /// The `HOME` of the harness, for tests that prepare its state.
    pub(crate) fn home_dir(&self) -> PathBuf {
        self.temp.path().join("home")
    }

    /// The image's `/tmp` of the run, where the job logs go.
    pub(crate) fn tmp_dir(&self) -> PathBuf {
        self.temp.path().join("tmp")
    }

    /// The parameters of the run, wired to the given channels.
    pub(crate) fn params(
        &self,
        inbound_rx: mpsc::Receiver<ControlMessage>,
        outbound_tx: mpsc::Sender<AgentMessage>,
    ) -> RunDriverParams {
        let temp = self.temp.path();
        let repo_dir = temp.join("repo");
        let runtime_dir = temp.join("runtime");
        let hooks_path = temp.join("hooks-empty");
        std::fs::create_dir_all(&hooks_path).unwrap();
        std::fs::create_dir_all(self.tmp_dir()).unwrap();
        let outbox = std::sync::Arc::new(tokio::sync::Mutex::new(
            Outbox::open(&runtime_dir, &self.run_id, 10 * 1024 * 1024, 64 * 1024).unwrap(),
        ));
        let assign = Assign {
            run_id: self.run_id.clone(),
            task: None,
            workspace: Some(Workspace {
                repo_url: self.upstream.to_str().unwrap().to_string(),
                base_branch: "main".to_string(),
                task_branch: "factory/task/DF-1".to_string(),
                wip_branch: "factory/wip/DF-1".to_string(),
                commit_identity: identity(),
                git_hooks: Vec::new(),
                git_config: Vec::new(),
                hidden_paths: Vec::new(),
                ..Default::default()
            }),
            harness: Some(Harness {
                kind: Some(df_proto::agent::v1::harness::Kind::Acp(AcpHarness {
                    command: vec![
                        self.harness_bin
                            .as_ref()
                            .unwrap_or(&self.fake_bin)
                            .to_string_lossy()
                            .to_string(),
                        "--script".to_string(),
                        self.script_file.to_string_lossy().to_string(),
                    ],
                    env: self.harness_env.iter().cloned().collect(),
                    model: None,
                    files: vec![],
                    mcp_endpoint: String::new(),
                    session_state_dirs: self.session_state_dirs.clone(),
                    skills_dir: self.skills_dir.clone(),
                    other_home_skill_dirs: self.other_home_skill_dirs.clone(),
                    repository_skill_dirs: self.repository_skill_dirs.clone(),
                    skills: self.skills.clone(),
                    sidecar_mcp_servers: Vec::new(),
                })),
            }),
            tools: self.tools.clone(),
            budgets: self.budgets,
            continuation: (!self.session_state.is_empty())
                .then(|| Continuation {
                    session_state: self.session_state.clone().into(),
                    ..self.continuation.clone().unwrap_or_default()
                })
                .or_else(|| self.continuation.clone()),
            memory_context: self.memory_context.clone(),
        };
        let initial_prompt = self.prompt.as_deref().map_or_else(
            || id_prompt("prompt-1"),
            |text| text_prompt("prompt-1", text),
        );
        RunDriverParams {
            confinement: self.confinement.clone(),
            harness_base_env: self.base_env.clone(),
            assign,
            initial_prompts: vec![initial_prompt],
            home_dir: self.home_dir(),
            runtime_dir,
            hooks_path,
            tmp_dir: self.tmp_dir(),
            runtime_exe: self.runtime_exe.clone(),
            runtime_sock_path: temp.join("runtime.sock"),
            git: Git::new(&repo_dir).allow_protocols(["file", "https"]),
            repo_dir,
            outbox,
            inbound_rx,
            outbound_tx,
            cancel_requested: false,
            timeouts: self.timeouts,
        }
    }

    /// Runs the session to its end. `react` plays the control plane: it sees every message the
    /// runtime sends and answers through the sender. Returns the result and all messages the
    /// runtime sent.
    pub(crate) async fn run(
        self,
        mut react: impl FnMut(&AgentMessage, &mpsc::Sender<ControlMessage>) + Send + 'static,
    ) -> (RunExecutionResult, Vec<AgentMessage>) {
        let (inbound_tx, inbound_rx) = mpsc::channel(100);
        if self.release_up_front {
            inbound_tx.try_send(release_message()).unwrap();
        }
        let (outbound_tx, mut outbound_rx) = mpsc::channel(100);
        let params = self.params(inbound_rx, outbound_tx);
        // The sender stays alive until the runtime closes its channel, as the run reads its inbox.
        let control_plane = tokio::spawn(async move {
            let mut sent = Vec::new();
            while let Some(msg) = outbound_rx.recv().await {
                react(&msg, &inbound_tx);
                sent.push(msg);
            }
            sent
        });
        let result = run_session(params)
            .await
            .expect("run_session should succeed");
        let sent = tokio::time::timeout(Duration::from_secs(60), control_plane)
            .await
            .expect("the runtime closes its channel when the run ends")
            .unwrap();
        (result, sent)
    }
}
