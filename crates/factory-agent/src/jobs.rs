//! Jobs: commands the agent starts with `run_job` and that the runtime owns beyond the turn.
//!
//! Follows `specs/jobs/spec.md` (change `run-job-tool`, design D2 and D3).

use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use df_proto::agent::v1::{AgentMessage, JobEnd, JobEnded, Prompt, ToolCallResult, agent_message};
use df_proto::time::duration_to_proto;
use df_proto::transcript::v1::{ContentBlock, Notice, NoticeLevel, principal};
use rustix::fs::{AtFlags, Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::process::Child;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;

use crate::sandbox::HarnessSpawn;
use crate::transcript::truncate_utf8;

const MAX_COMMAND_CHARS: usize = 8192;
const MAX_TIMEOUT_SECONDS: u64 = 86_400;
const MAX_RUNNING_JOBS: usize = 4;
/// The system principal of the control plane's message about an ended job.
const JOB_ENDED_REASON: &str = "job.ended";
/// How long a job has to exit after SIGTERM before it gets SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(10);
/// The same at run end, where all running jobs share it.
const RUN_END_GRACE: Duration = Duration::from_secs(5);
/// The limits of `JobEnded`.
const MAX_REPORTED_COMMAND_BYTES: usize = 1024;
const MAX_TAIL_BYTES: usize = 8 * 1024;
const MAX_TAIL_LINES: usize = 50;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunJobArgs {
    command: String,
    timeout_seconds: Option<u64>,
}

impl RunJobArgs {
    fn parse(json: &str) -> Result<Self, String> {
        let args: Self = parse_args(json)?;
        let chars = args.command.chars().count();
        if !(1..=MAX_COMMAND_CHARS).contains(&chars) {
            return Err(format!(
                "`command` must have 1 to {MAX_COMMAND_CHARS} characters"
            ));
        }
        if let Some(seconds) = args.timeout_seconds
            && !(1..=MAX_TIMEOUT_SECONDS).contains(&seconds)
        {
            return Err(format!(
                "`timeout_seconds` must be 1 to {MAX_TIMEOUT_SECONDS}"
            ));
        }
        Ok(args)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelJobArgs {
    job_id: String,
}

/// How a job ended.
#[derive(Debug, Clone, Copy)]
struct End {
    exit_code: Option<i32>,
    signal: Option<i32>,
    timed_out: bool,
    duration: Duration,
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.exit_code, self.signal) {
            (Some(code), _) => write!(f, "exit code {code}"),
            (None, Some(signal)) => write!(f, "signal {signal}"),
            (None, None) => f.write_str("an unknown status"),
        }
    }
}

/// One job of the run.
struct Job {
    /// Asks the task that owns the process to stop it.
    stop: Arc<Notify>,
    /// `cancel_job` asked for the end, so it is not reported.
    cancelled: bool,
    /// `None` while the job runs.
    end: watch::Sender<Option<End>>,
    /// The command, cut as `JobEnded` reports it.
    command: String,
    /// The process group, led by the job's shell.
    group: Option<Pid>,
    /// The task that owns the process; taken at run end.
    supervisor: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct State {
    /// Every job of the run; `all[i]` has the id `job-<i + 1>`.
    all: Vec<Job>,
    /// Reported jobs whose `job.ended` message has not reached a turn yet.
    awaiting_message: usize,
    /// The run is ending: no new job.
    closed: bool,
}

/// The jobs of one run.
pub struct Jobs {
    spawn: HarnessSpawn,
    /// The image's `/tmp`; the logs are below it.
    tmp_root: PathBuf,
    outbound_tx: mpsc::Sender<AgentMessage>,
    /// [`KILL_GRACE`]; tests shorten it.
    pub(crate) kill_grace: Duration,
    state: Arc<Mutex<State>>,
    /// [`RUN_END_GRACE`]; tests shorten it.
    pub(crate) run_end_grace: Duration,
}

impl Jobs {
    pub fn new(
        spawn: HarnessSpawn,
        tmp_root: PathBuf,
        outbound_tx: mpsc::Sender<AgentMessage>,
    ) -> Self {
        Self {
            spawn,
            tmp_root,
            outbound_tx,
            kill_grace: KILL_GRACE,
            state: Arc::default(),
            run_end_grace: RUN_END_GRACE,
        }
    }

    /// Whether the run waits for a job: one runs, or one ended and its message has not arrived.
    pub fn is_pending(&self) -> bool {
        let state = lock(&self.state);
        state.awaiting_message > 0 || state.all.iter().any(|job| job.end.borrow().is_none())
    }

    /// Counts off the `job.ended` messages among the prompts of a turn, one per reported job.
    pub fn delivered(&self, prompts: &[Prompt]) {
        let messages = prompts
            .iter()
            .filter(|prompt| {
                matches!(
                    prompt.author.as_ref().and_then(|author| author.kind.as_ref()),
                    Some(principal::Kind::System(system)) if system.reason == JOB_ENDED_REASON
                )
            })
            .count();
        let mut state = lock(&self.state);
        // A message of an earlier run's job counts for none of this run's.
        state.awaiting_message = state.awaiting_message.saturating_sub(messages);
    }

    /// The `run_job` tool: starts the command and returns without waiting for it.
    pub fn run_job(&self, arguments_json: &str) -> ToolCallResult {
        RunJobArgs::parse(arguments_json)
            .and_then(|args| self.start(args))
            .unwrap_or_else(error_result)
    }

    /// The `cancel_job` tool: stops a running job and returns once it has ended.
    pub async fn cancel_job(&self, arguments_json: &str) -> ToolCallResult {
        self.cancel(arguments_json)
            .await
            .unwrap_or_else(error_result)
    }

    /// Run end: stops every running job and returns a `job.killed` notice for each. No
    /// `JobEnded` is sent for them, and `run_job` fails from now on.
    pub async fn stop_all(&self) -> Vec<Notice> {
        let (stopping, supervisors) = {
            let mut state = lock(&self.state);
            state.closed = true;
            let mut stopping = Vec::new();
            let mut supervisors = Vec::new();
            for (number, job) in (1..).zip(state.all.iter_mut()) {
                supervisors.extend(job.supervisor.take());
                if job.end.borrow().is_none() {
                    job.cancelled = true;
                    job.stop.notify_one();
                    let end = job.end.subscribe();
                    stopping.push((job_id(number), job.command.clone(), job.group, end));
                }
            }
            (stopping, supervisors)
        };
        let deadline = tokio::time::Instant::now() + self.run_end_grace;
        let mut notices = Vec::new();
        for (id, command, group, mut end) in stopping {
            let ignored_sigterm = tokio::time::timeout_at(deadline, end.wait_for(Option::is_some))
                .await
                .is_err();
            if ignored_sigterm && let Some(group) = group {
                // `ESRCH`: nothing is left in the group.
                kill_process_group(group, Signal::KILL).ok();
            }
            let duration = end
                .wait_for(Option::is_some)
                .await
                .ok()
                .and_then(|end| *end)
                .map_or_default(|end| end.duration);
            notices.push(Notice {
                level: NoticeLevel::Warning.into(),
                code: "job.killed".to_string(),
                message: format!(
                    "Job `{id}` (`{command}`) was stopped because the run ended, after {}.",
                    short_duration(duration)
                ),
            });
        }
        // Reports of jobs that ended on their own go out before the run report.
        for supervisor in supervisors {
            supervisor.await.ok();
        }
        notices
    }

    fn start(&self, args: RunJobArgs) -> Result<ToolCallResult, String> {
        // Held until the job is listed, so two calls cannot take the same slot.
        let mut state = lock(&self.state);
        if state.closed {
            return Err("the run is ending, no new job starts".to_string());
        }
        let jobs = &mut state.all;
        let running: Vec<String> = (1..)
            .zip(jobs.iter())
            .filter(|(_, job)| job.end.borrow().is_none())
            .map(|(number, _)| job_id(number))
            .collect();
        if running.len() >= MAX_RUNNING_JOBS {
            return Err(format!(
                "{MAX_RUNNING_JOBS} jobs are running already ({}); wait for one to end or cancel \
                 one",
                running.join(", ")
            ));
        }
        let id = job_id(jobs.len() + 1);
        let log_path = self.tmp_root.join("df-jobs").join(&id).join("output.log");
        let (child, log) = self.spawn_shell(&args.command, &id).map_err(|e| {
            format!(
                "cannot start the job with the log `{}`: {e}",
                log_path.display()
            )
        })?;
        tracing::info!(job_id = %id, "job started");

        let stop = Arc::new(Notify::new());
        let command = cut_command(args.command);
        let group = child
            .id()
            .and_then(|pid| i32::try_from(pid).ok())
            .and_then(Pid::from_raw);
        let supervisor = Supervisor {
            state: Arc::clone(&self.state),
            index: jobs.len(),
            stop: Arc::clone(&stop),
            kill_grace: self.kill_grace,
            outbound_tx: self.outbound_tx.clone(),
            report: JobEnded {
                job_id: id.clone(),
                command: command.clone(),
                log_path: log_path.display().to_string(),
                ..Default::default()
            },
        };
        let timeout = args.timeout_seconds.map(Duration::from_secs);
        // It reads its entry only after the job ended, and then under the lock held here.
        let supervisor = tokio::spawn(supervisor.run(child, group, log, timeout));
        jobs.push(Job {
            stop,
            cancelled: false,
            end: watch::Sender::new(None),
            command,
            group,
            supervisor: Some(supervisor),
        });

        let text = format!(
            "Started {id}. Its output goes to {}. You get a message when it ends, so you can end \
             your turn.",
            log_path.display()
        );
        Ok(ok_result(
            text,
            &serde_json::json!({ "job_id": id, "log_path": log_path }),
        ))
    }

    /// Starts `/bin/sh -c command` with its output in the new log of the job `id`.
    fn spawn_shell(&self, command: &str, id: &str) -> std::io::Result<(Child, File)> {
        let log = create_log(&self.tmp_root, id)?;
        let child = self
            .spawn
            .command("/bin/sh", &["-c".to_string(), command.to_string()])
            .stdin(Stdio::null())
            // One descriptor for both, so the log keeps the order the job wrote in.
            .stdout(log.try_clone()?)
            .stderr(log.try_clone()?)
            .spawn()?;
        Ok((child, log))
    }

    async fn cancel(&self, arguments_json: &str) -> Result<ToolCallResult, String> {
        let CancelJobArgs { job_id: id } = parse_args(arguments_json)?;
        let mut end = {
            let mut state = lock(&self.state);
            let (_, job) = (1..)
                .zip(state.all.iter_mut())
                .find(|(number, _)| job_id(*number) == id)
                .ok_or_else(|| format!("there is no job `{id}`"))?;
            if let Some(end) = *job.end.borrow() {
                return Err(format!("{id} already ended with {end}"));
            }
            job.cancelled = true;
            job.stop.notify_one();
            job.end.subscribe()
        };
        let end = end
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|end| *end)
            .ok_or_else(|| format!("{id} was lost"))?;

        let mut out = serde_json::json!({
            "job_id": id,
            "duration_ms": u64::try_from(end.duration.as_millis()).unwrap_or(u64::MAX),
        });
        if let Some(out) = out.as_object_mut() {
            out.extend(end.exit_code.map(|code| ("exit_code".into(), code.into())));
            out.extend(end.signal.map(|signal| ("signal".into(), signal.into())));
        }
        Ok(ok_result(format!("Cancelled {id}: {end}."), &out))
    }
}

/// Owns the process of one job until it has ended.
struct Supervisor {
    state: Arc<Mutex<State>>,
    index: usize,
    stop: Arc<Notify>,
    kill_grace: Duration,
    outbound_tx: mpsc::Sender<AgentMessage>,
    /// The report with what is known at the start.
    report: JobEnded,
}

impl Supervisor {
    async fn run(self, mut child: Child, group: Option<Pid>, log: File, timeout: Option<Duration>) {
        let started = Instant::now();
        let (status, timed_out) =
            wait_or_stop(&mut child, group, timeout, &self.stop, self.kill_grace).await;
        let status = status
            .inspect_err(|error| tracing::warn!(error = %error, "cannot wait for a job"))
            .ok();
        let end = End {
            exit_code: status.and_then(|s| s.code()),
            signal: status.and_then(|s| s.signal()),
            timed_out,
            duration: started.elapsed(),
        };
        // Ended and cancelled are decided under one lock: `cancel_job` either gets the end and
        // there is no report, or finds the job ended. A reported job stays pending from here.
        let report = {
            let mut state = lock(&self.state);
            let report = state.all.get(self.index).is_some_and(|job| {
                job.end.send_replace(Some(end));
                !job.cancelled
            });
            state.awaiting_message += usize::from(report);
            report
        };
        if report {
            self.report(&log, end).await;
        }
    }

    async fn report(self, log: &File, end: End) {
        let output_tail = read_tail(log).unwrap_or_else(|error| {
            tracing::warn!(error = %error, "cannot read a job log");
            String::new()
        });
        let kind = if end.timed_out {
            JobEnd::TimedOut
        } else {
            JobEnd::Exited
        };
        let report = JobEnded {
            end: kind.into(),
            exit_code: end.exit_code,
            signal: end.signal,
            duration: Some(duration_to_proto(end.duration)),
            output_tail,
            ..self.report
        };
        crate::runner::send_body(&self.outbound_tx, agent_message::Body::JobEnded(report)).await;
    }
}

/// Waits for the job's shell. At the timeout or on `stop` the job's process group gets SIGTERM,
/// and SIGKILL if the shell has not exited `grace` later. Whatever is left of the group once the
/// shell has exited is killed. The flag says that the timeout stopped the job.
async fn wait_or_stop(
    child: &mut Child,
    group: Option<Pid>,
    timeout: Option<Duration>,
    stop: &Notify,
    grace: Duration,
) -> (std::io::Result<ExitStatus>, bool) {
    let signal = |signal| {
        if let Some(group) = group {
            // `ESRCH`: nothing is left in the group.
            kill_process_group(group, signal).ok();
        }
    };
    let deadline = async {
        match timeout {
            Some(timeout) => tokio::time::sleep(timeout).await,
            None => std::future::pending().await,
        }
    };
    let (exited, timed_out) = tokio::select! {
        biased;
        status = child.wait() => (Some(status), false),
        () = deadline => (None, true),
        () = stop.notified() => (None, false),
    };
    let status = if let Some(status) = exited {
        status
    } else {
        signal(Signal::TERM);
        if let Ok(status) = tokio::time::timeout(grace, child.wait()).await {
            status
        } else {
            signal(Signal::KILL);
            child.wait().await
        }
    };
    signal(Signal::KILL);
    (status, timed_out)
}

/// The end of the log as `JobEnded.output_tail`: the last lines, at most [`MAX_TAIL_BYTES`].
///
/// Reads the open file, not its path: the agent can put something else there.
fn read_tail(mut log: &File) -> std::io::Result<String> {
    // Some bytes more than the tail, so a character split at the start is cut off below.
    let window = MAX_TAIL_BYTES as u64 + 4;
    let start = log.metadata()?.len().saturating_sub(window);
    log.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    log.take(window).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.split_inclusive('\n').count();
    let mut tail: String = text
        .split_inclusive('\n')
        .skip(lines.saturating_sub(MAX_TAIL_LINES))
        .collect();
    let mut cut = tail.len().saturating_sub(MAX_TAIL_BYTES);
    while !tail.is_char_boundary(cut) {
        cut += 1;
    }
    Ok(tail.split_off(cut))
}

fn cut_command(command: String) -> String {
    if command.len() <= MAX_REPORTED_COMMAND_BYTES {
        return command;
    }
    let (head, _) = truncate_utf8(&command, MAX_REPORTED_COMMAND_BYTES - '…'.len_utf8());
    format!("{head}…")
}

/// "45 s", "12 min", "2 h 5 min": whole units, as a notice needs them.
fn short_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match (seconds / 3600, seconds / 60) {
        (0, 0) => format!("{seconds} s"),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {} min", minutes % 60),
    }
}

fn job_id(number: usize) -> String {
    format!("job-{number}")
}

fn parse_args<T: DeserializeOwned>(json: &str) -> Result<T, String> {
    serde_json::from_str(json).map_err(|e| format!("invalid arguments: {e}"))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every update is complete before the guard drops, so a poisoned value is still consistent.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ok_result(text: String, structured: &serde_json::Value) -> ToolCallResult {
    ToolCallResult {
        content: vec![ContentBlock::text(text)],
        structured_content_json: structured.to_string(),
        ..Default::default()
    }
}

fn error_result(message: String) -> ToolCallResult {
    ToolCallResult {
        is_error: true,
        content: vec![ContentBlock::text(message)],
        ..Default::default()
    }
}

/// Creates `<tmp_root>/df-jobs/<id>/output.log` and opens it for reading and appending.
///
/// The agent can write to `/tmp` and the runtime is not confined, so no symlink below `tmp_root`
/// is followed: each directory is opened relative to the one before, and the file is new.
fn create_log(tmp_root: &Path, id: &str) -> std::io::Result<File> {
    if !std::fs::symlink_metadata(tmp_root)?.is_dir() {
        return Err(std::io::Error::other(format!(
            "`{}` is not a directory",
            tmp_root.display()
        )));
    }
    let dir_flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = rustix::fs::open(tmp_root, dir_flags, Mode::empty())?;
    for name in ["df-jobs", id] {
        match rustix::fs::mkdirat(&dir, name, Mode::from_raw_mode(0o755)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
        dir = rustix::fs::openat(&dir, name, dir_flags, Mode::empty())?;
    }
    match rustix::fs::unlinkat(&dir, "output.log", AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => {}
        Err(e) => return Err(e.into()),
    }
    let flags = OFlags::CREATE | OFlags::EXCL | OFlags::RDWR | OFlags::APPEND | OFlags::CLOEXEC;
    let mode = Mode::from_raw_mode(0o644);
    let file = rustix::fs::openat(&dir, "output.log", flags, mode)?;
    rustix::fs::fchmod(&file, mode)?; // whatever the umask says
    Ok(file.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_is_shown_in_whole_seconds_minutes_or_hours() {
        for (seconds, shown) in [
            (0, "0 s"),
            (59, "59 s"),
            (60, "1 min"),
            (3599, "59 min"),
            (7500, "2 h 5 min"),
        ] {
            assert_eq!(short_duration(Duration::from_secs(seconds)), shown);
        }
    }
}
