//! The job registry: `run_job` and `cancel_job` against real `/bin/sh` processes.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use df_proto::agent::v1::{AgentMessage, JobEnd, JobEnded, ToolCallResult, agent_message};
use df_proto::transcript::v1::NoticeLevel;
use df_sandbox_contract::LandlockMode;
use tokio::sync::mpsc;

use crate::jobs::Jobs;
use crate::sandbox::HarnessSpawn;

/// A registry without confinement: the workspace and the image's `/tmp` are temp directories.
struct Fixture {
    workspace: tempfile::TempDir,
    tmp_root: tempfile::TempDir,
    jobs: Jobs,
    jobs_spawn: HarnessSpawn,
    sent: mpsc::Receiver<AgentMessage>,
}

fn fixture() -> Fixture {
    let mut base_env: Vec<_> = std::env::vars_os().collect();
    base_env.push(("DF_TLS_DIR".into(), "/run/factory/tls".into()));
    base_env.push(("DF_LOG_FORMAT".into(), "json".into()));
    let workspace = tempfile::tempdir().unwrap();
    let tmp_root = tempfile::tempdir().unwrap();
    let (tx, sent) = mpsc::channel(16);
    let spawn = HarnessSpawn {
        mode: LandlockMode::Disabled,
        runtime_exe: PathBuf::from("unused"),
        base_env,
        env: [("HOME".to_string(), "/data/home".to_string())].into(),
        workspace: workspace.path().to_path_buf(),
    };
    let jobs = Jobs::new(spawn.clone(), tmp_root.path().to_path_buf(), tx);
    Fixture {
        workspace,
        tmp_root,
        jobs,
        jobs_spawn: spawn,
        sent,
    }
}

fn text(result: &ToolCallResult) -> String {
    format!("{:?}", result.content)
}

/// The control plane restarts while a job runs and the job ends before the runtime is back.
#[tokio::test]
async fn a_job_survives_a_lost_connection_and_is_reported_once_after_the_reconnect() {
    use crate::connection::{ConnectionManager, ReconnectPolicy};
    use crate::test_harness::{MockControlPlane, TestPki};
    use df_proto::agent::v1::{ControlMessage, HelloAck, PhaseChanged, control_message};

    let server_name = "control-plane.darkfactory.local";
    let pki = TestPki::generate(server_name).unwrap();
    let mut server =
        MockControlPlane::start(&pki.server_cert_pem, &pki.server_key_pem, &pki.ca_cert_pem)
            .await
            .unwrap();
    let f = fixture();
    let temp = tempfile::tempdir().unwrap();
    let tls_dir = temp.path().join("tls");
    pki.write_client_tls_dir(&tls_dir).unwrap();
    let run_dir = temp.path().join("runtime");
    let outbox = crate::outbox::Outbox::open(&run_dir, "run-jobs", 1024 * 1024, 64 * 1024).unwrap();
    let config = crate::config::RuntimeConfig {
        control_plane_addr: format!("https://{}", server.addr),
        server_name: server_name.to_string(),
        layout: crate::config::Layout {
            tls_dir,
            data_dir: temp.path().join("data"),
            run_dir,
        },
        landlock: LandlockMode::Enforce,
    };
    let reconnect = ReconnectPolicy {
        initial_delay: Duration::from_millis(20),
        max_delay: Duration::from_millis(100),
        backoff_factor: 1.5,
    };
    let outbox = std::sync::Arc::new(tokio::sync::Mutex::new(outbox));
    let handle = ConnectionManager::new(config, outbox, reconnect).spawn();
    let hello_ack = || ControlMessage {
        ack: 0,
        body: Some(control_message::Body::HelloAck(HelloAck {
            run_id: "run-jobs".to_string(),
            last_persisted_seq: 0,
            capabilities: vec![],
        })),
    };
    server.recv_agent_message().await.expect("hello");
    server.send_control_message(hello_ack()).await.unwrap();
    let jobs = Jobs::new(
        f.jobs_spawn.clone(),
        f.tmp_root.path().to_path_buf(),
        handle.outbound_tx.clone(),
    );

    let started =
        jobs.run_job(r#"{"command":"while [ ! -e go ]; do sleep 0.05; done; echo done"}"#);
    assert!(!started.is_error, "{}", text(&started));
    server.start_outage().await;
    std::fs::write(f.workspace.path().join("go"), "").unwrap();
    let log = f.tmp_root.path().join("df-jobs/job-1/output.log");
    log_when(&log, |log| log == "done\n").await;
    server.accept_streams();
    server.recv_agent_message().await.expect("hello again");
    server.send_control_message(hello_ack()).await.unwrap();

    let report = server.recv_agent_message().await.expect("the report");
    let Some(agent_message::Body::JobEnded(ended)) = report.body else {
        panic!("expected JobEnded, got {report:?}");
    };
    assert_eq!(
        (report.seq, ended.exit_code, ended.signal),
        (1, Some(0), None)
    );
    assert_eq!(ended.output_tail, "done\n");
    // Nothing else is queued for it: the next message is the next one sent.
    let marker = agent_message::Body::PhaseChanged(PhaseChanged::default());
    handle
        .send(AgentMessage {
            seq: 0,
            body: Some(marker.clone()),
        })
        .await
        .unwrap();
    let next = server.recv_agent_message().await.expect("the marker");
    assert_eq!((next.seq, next.body), (2, Some(marker)));

    handle.shutdown();
    server.shutdown();
}

fn structured(result: &ToolCallResult) -> serde_json::Value {
    serde_json::from_str(&result.structured_content_json).unwrap()
}

impl Fixture {
    /// Starts `command` and returns the job id and the log path.
    fn start(&self, command: &str) -> (String, PathBuf) {
        self.start_with(&serde_json::json!({ "command": command }))
    }

    fn start_with(&self, arguments: &serde_json::Value) -> (String, PathBuf) {
        let result = self.jobs.run_job(&arguments.to_string());
        assert!(!result.is_error, "{}", text(&result));
        let out = structured(&result);
        (
            out["job_id"].as_str().unwrap().to_string(),
            PathBuf::from(out["log_path"].as_str().unwrap()),
        )
    }
}

/// Polls until the log satisfies `done`.
pub(super) async fn log_when(path: &Path, done: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let log = std::fs::read_to_string(path).unwrap_or_default();
        if done(&log) {
            return log;
        }
        assert!(Instant::now() < deadline, "log stayed {log:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_job_returns_at_once_and_runs_in_the_workspace() {
    let mut f = fixture();

    let (id, log_path) = f.start("pwd; sleep 3");

    assert!(f.sent.try_recv().is_err(), "returned before the job ended");
    assert_eq!(id, "job-1");
    assert_eq!(log_path, f.tmp_root.path().join("df-jobs/job-1/output.log"));
    let log = log_when(&log_path, |log| log.ends_with('\n')).await;
    assert_eq!(
        PathBuf::from(log.trim()),
        f.workspace.path().canonicalize().unwrap()
    );
}

#[tokio::test]
async fn stdin_is_closed() {
    let f = fixture();

    let (_, log) = f.start(r#"read line; echo "got:$line""#);

    assert_eq!(log_when(&log, |log| log.ends_with('\n')).await, "got:\n");
}

#[tokio::test]
async fn stdout_and_stderr_keep_the_order_they_were_written_in() {
    let f = fixture();

    let (_, log) = f.start("echo a; echo b >&2; echo c");

    log_when(&log, |log| log == "a\nb\nc\n").await;
}

#[tokio::test]
async fn the_log_is_readable_while_the_job_runs() {
    let mut f = fixture();

    let (_, log) = f.start("echo so far; while [ ! -e done ]; do sleep 0.05; done");

    log_when(&log, |log| log == "so far\n").await;
    std::fs::write(f.workspace.path().join("done"), "").unwrap();
    // Teardown deletes the workspace: a job still polling for `done` would outlive the test.
    f.ended().await;
}

#[tokio::test]
async fn runtime_variables_are_hidden_without_confinement() {
    let f = fixture();

    let (_, log) = f.start("env; echo end-of-env");

    let env = log_when(&log, |log| log.ends_with("end-of-env\n")).await;
    assert!(!env.contains("DF_TLS_DIR"), "{env}");
    assert!(env.contains("DF_LOG_FORMAT=json"), "{env}");
    assert!(env.contains("HOME=/data/home"), "{env}");
}

#[tokio::test]
async fn invalid_arguments_start_no_job() {
    let f = fixture();
    let long = "x".repeat(8193);
    let cases = [
        serde_json::json!({ "command": "" }),
        serde_json::json!({ "command": long }),
        serde_json::json!({ "command": "true", "timeout_seconds": 0 }),
        serde_json::json!({ "command": "true", "timeout_seconds": 86401 }),
        serde_json::json!({ "command": "true", "cwd": "/" }),
        serde_json::json!({}),
    ];

    for arguments in cases {
        let result = f.jobs.run_job(&arguments.to_string());
        assert!(result.is_error, "{arguments}");
    }

    assert!(!f.tmp_root.path().join("df-jobs").exists());
}

#[tokio::test]
async fn a_fifth_job_is_refused_until_one_of_four_ended() {
    let f = fixture();
    for command in [
        "sleep 30",
        "while [ ! -e stop ]; do sleep 0.05; done",
        "sleep 30",
        "sleep 30",
    ] {
        f.start(command);
    }

    let fifth = f.jobs.run_job(r#"{"command":"true"}"#);

    assert!(fifth.is_error);
    assert!(
        text(&fifth).contains("job-1, job-2, job-3, job-4"),
        "{}",
        text(&fifth)
    );

    std::fs::write(f.workspace.path().join("stop"), "").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let freed = loop {
        let result = f.jobs.run_job(r#"{"command":"true"}"#);
        if !result.is_error {
            break result;
        }
        assert!(Instant::now() < deadline, "{}", text(&result));
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(structured(&freed)["job_id"], "job-5");
    // The `sleep 30` jobs would outlive the test.
    f.jobs.stop_all().await;
}

impl Fixture {
    /// The `JobEnded` the runtime sends next.
    async fn ended(&mut self) -> JobEnded {
        let message = tokio::time::timeout(Duration::from_secs(30), self.sent.recv())
            .await
            .expect("a job ends")
            .unwrap();
        match message.body {
            Some(agent_message::Body::JobEnded(ended)) => ended,
            other => panic!("expected JobEnded, got {other:?}"),
        }
    }

    async fn cancel(&self, job_id: &str) -> ToolCallResult {
        self.jobs
            .cancel_job(&serde_json::json!({ "job_id": job_id }).to_string())
            .await
    }
}

#[tokio::test]
async fn at_run_end_only_running_jobs_are_killed_and_no_new_one_starts() {
    let mut f = fixture();
    f.jobs.run_end_grace = Duration::from_millis(100);
    f.start("true");
    f.ended().await;
    let (_, log) = f.start("trap '' TERM; echo $$; sleep 600");
    let leader = log_when(&log, |log| log.ends_with('\n')).await;

    let notices = f.jobs.stop_all().await;

    let messages: Vec<&str> = notices.iter().map(|n| n.message.as_str()).collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    // The duration is the job's real one; its wording is tested in `jobs::tests`.
    assert!(
        messages[0].starts_with(
            "Job `job-2` (`trap '' TERM; echo $$; sleep 600`) was stopped because the run ended, \
             after "
        ),
        "{messages:?}"
    );
    assert_eq!(notices[0].code, "job.killed");
    assert_eq!(notices[0].level(), NoticeLevel::Warning);
    group_gone(&leader).await;
    assert!(f.sent.try_recv().is_err(), "a killed job is not reported");
    assert!(f.jobs.run_job(r#"{"command":"true"}"#).is_error);
}

/// Waits until no process of the group `leader` is left.
pub(super) async fn group_gone(leader: &str) {
    let group = rustix::process::Pid::from_raw(leader.trim().parse().unwrap()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while rustix::process::test_kill_process_group(group).is_ok() {
        assert!(Instant::now() < deadline, "processes of the job remain");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_job_past_its_timeout_is_stopped_with_its_children() {
    let mut f = fixture();

    let started = Instant::now();
    let (_, log) = f.start_with(&serde_json::json!({
        "command": "echo $$; sh -c 'sleep 600 & wait'",
        "timeout_seconds": 1,
    }));
    let ended = f.ended().await;

    assert_eq!(ended.end(), JobEnd::TimedOut);
    assert_eq!(ended.signal, Some(15));
    assert_eq!(ended.exit_code, None);
    assert!(started.elapsed() >= Duration::from_secs(1));
    group_gone(&std::fs::read_to_string(log).unwrap()).await;
}

#[tokio::test]
async fn a_job_that_ignores_sigterm_is_killed_after_the_grace() {
    let mut f = fixture();
    f.jobs.kill_grace = Duration::from_millis(100);

    f.start_with(&serde_json::json!({
        "command": "trap '' TERM; sleep 600",
        "timeout_seconds": 1,
    }));
    let ended = f.ended().await;

    assert_eq!((ended.end(), ended.signal), (JobEnd::TimedOut, Some(9)));
}

#[tokio::test]
async fn a_process_left_behind_does_not_outlive_its_job() {
    let mut f = fixture();

    let (_, log) = f.start("echo $$; sleep 600 & exit 0");

    f.ended().await;
    group_gone(&std::fs::read_to_string(log).unwrap()).await;
}

#[tokio::test]
async fn a_cancelled_job_is_returned_with_its_signal_and_not_reported() {
    let mut f = fixture();
    let (id, log) = f.start("echo $$; sleep 600");
    let leader = log_when(&log, |log| log.ends_with('\n')).await;

    let result = f.cancel(&id).await;

    assert!(!result.is_error, "{}", text(&result));
    let out = structured(&result);
    assert_eq!(out["job_id"], "job-1");
    assert_eq!(out["signal"], 15);
    assert!(out["duration_ms"].is_u64(), "{out}");
    assert!(out.get("exit_code").is_none(), "{out}");
    group_gone(&leader).await;
    // The next report is the next job's: the cancelled one has none.
    f.start("true");
    assert_eq!(f.ended().await.job_id, "job-2");
}

#[tokio::test]
async fn cancelling_an_ended_or_unknown_job_is_an_error() {
    let mut f = fixture();
    let (id, _) = f.start("true");
    f.ended().await;

    let ended = f.cancel(&id).await;
    let unknown = f.cancel("job-7").await;

    assert!(ended.is_error);
    assert!(
        text(&ended).contains("job-1 already ended with exit code 0"),
        "{}",
        text(&ended)
    );
    assert!(unknown.is_error);
    assert!(text(&unknown).contains("job-7"), "{}", text(&unknown));
}

#[tokio::test]
async fn the_report_of_an_exit_names_code_duration_command_and_log() {
    let mut f = fixture();

    let (_, log) = f.start("echo out; sleep 0.2; exit 3");
    let ended = f.ended().await;

    assert_eq!(ended.job_id, "job-1");
    assert_eq!(ended.command, "echo out; sleep 0.2; exit 3");
    assert_eq!(ended.end(), JobEnd::Exited);
    assert_eq!((ended.exit_code, ended.signal), (Some(3), None));
    let duration = ended.duration.unwrap();
    assert!(duration.seconds > 0 || duration.nanos >= 200_000_000);
    assert_eq!(Path::new(&ended.log_path), log);
    assert_eq!(ended.output_tail, "out\n");
}

#[tokio::test]
async fn the_report_of_a_job_ended_by_a_signal_has_no_exit_code() {
    let mut f = fixture();

    f.start("kill -9 $$");
    let ended = f.ended().await;

    assert_eq!(ended.end(), JobEnd::Exited);
    assert_eq!((ended.exit_code, ended.signal), (None, Some(9)));
}

#[tokio::test]
async fn the_tail_is_the_end_of_the_log_as_text() {
    let numbered: String = (51..=100)
        .flat_map(|n| [n.to_string(), "\n".into()])
        .collect();
    let padded: String = (0..60)
        .flat_map(|n| [format!("{n:>2000}"), "\n".into()])
        .collect();
    let long_lines = "i=0; while [ $i -lt 60 ]; do printf '%2000s\\n' $i; i=$((i+1)); done";
    let cases = [
        ("seq 100", numbered),
        (long_lines, padded[padded.len() - 8192..].to_string()),
        ("printf 'a\\377b\\n'", "a\u{FFFD}b\n".to_string()),
        (
            "head -c 9000 /dev/zero | tr '\\0' '\\377'",
            "\u{FFFD}".repeat(8192 / 3),
        ),
    ];
    let mut f = fixture();

    for (command, expected) in cases {
        f.start(command);
        assert_eq!(f.ended().await.output_tail, expected, "{command}");
    }
}

#[tokio::test]
async fn a_long_command_is_cut_in_the_report() {
    let mut f = fixture();

    f.start(&format!("true # {}", "ä".repeat(3000)));
    let command = f.ended().await.command;

    assert!(command.len() <= 1024, "{}", command.len());
    assert!(command.starts_with("true # ää"));
    assert!(command.ends_with('…'));
}

#[tokio::test]
async fn the_tail_is_read_from_the_log_itself_not_from_what_the_job_put_at_its_path() {
    let mut f = fixture();
    let secret = f.workspace.path().join("secret");
    std::fs::write(&secret, "secret").unwrap();
    let log = f.tmp_root.path().join("df-jobs/job-1/output.log");

    f.start(&format!(
        "echo mine; ln -sf {} {}",
        secret.display(),
        log.display()
    ));

    assert_eq!(f.ended().await.output_tail, "mine\n");
}

#[tokio::test]
async fn an_image_without_a_tmp_directory_starts_no_job() {
    let f = fixture();
    let missing = f.tmp_root.path().to_path_buf();
    std::fs::remove_dir(&missing).unwrap();

    let marker = f.workspace.path().join("ran");
    let result = f.jobs.run_job(r#"{"command":"touch ran"}"#);

    assert!(result.is_error);
    assert!(
        text(&result).contains(missing.to_str().unwrap()),
        "{}",
        text(&result)
    );
    assert!(!marker.exists());
}

#[tokio::test]
async fn a_symlink_planted_at_the_log_path_is_not_followed() {
    let f = fixture();
    let victim = f.workspace.path().join("victim");
    std::fs::write(&victim, "keep").unwrap();
    let logs = f.tmp_root.path().join("df-jobs");
    std::fs::create_dir_all(logs.join("job-1")).unwrap();
    std::os::unix::fs::symlink(&victim, logs.join("job-1/output.log")).unwrap();
    std::os::unix::fs::symlink(f.workspace.path(), logs.join("job-2")).unwrap();

    let (_, log) = f.start("echo new");
    let second = f.jobs.run_job(r#"{"command":"true"}"#);

    log_when(&log, |log| log == "new\n").await;
    assert_eq!(std::fs::read_to_string(victim).unwrap(), "keep");
    assert!(second.is_error, "{}", text(&second));
    assert!(!f.workspace.path().join("output.log").exists());
}
