//! Domain status vocabularies (`TaskStatus`, `RunState`, `RunOutcome`) and `Principal`.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::{PersonaId, RoutineId, RunId, TaskId, UserId};

/// Longest persona description, in characters (`personas.description`).
pub const PERSONA_DESCRIPTION_MAX_CHARS: usize = 500;

/// Error parsing a domain enum from a string.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid {kind} `{value}`")]
pub struct ParseEnumError {
    pub kind: &'static str,
    pub value: String,
}

/// The three coarse groups of task statuses ([`TaskStatus::group`]). The task list's Active
/// filter is not this group's `Active`: it is [`StatusSet::Active`], every open status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusGroup {
    /// Queued, running or rate limited: the work is moving without a human. Not the list's
    /// Active filter ([`StatusSet::Active`]).
    Active,
    /// Awaiting dependencies, waiting, blocked, in review or limit reached: the work waits for
    /// a human or for other tasks.
    Waiting,
    /// Completed, cancelled or failed.
    Done,
}

/// The sets of statuses the task list, its live updates and the project counters select: every
/// open status (`Active`), the [`StatusGroup`]s `Waiting` and `Done`, and two narrower sets that
/// only links select (`queued`, `running`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusSet {
    /// Every status outside [`TaskStatus::DONE`].
    Active,
    /// Awaiting dependencies, waiting, blocked, in review, limit reached.
    Waiting,
    /// Completed, cancelled, failed.
    Done,
    /// Queued only.
    Queued,
    /// Running and rate limited: the agent is working or about to continue on its own.
    Running,
}

impl StatusSet {
    /// The statuses of the set.
    pub const fn statuses(self) -> &'static [TaskStatus] {
        match self {
            Self::Active => &[
                TaskStatus::AwaitingDependencies,
                TaskStatus::Queued,
                TaskStatus::Running,
                TaskStatus::Waiting,
                TaskStatus::Blocked,
                TaskStatus::InReview,
                TaskStatus::RateLimited,
                TaskStatus::LimitReached,
            ],
            Self::Waiting => &[
                TaskStatus::AwaitingDependencies,
                TaskStatus::Waiting,
                TaskStatus::Blocked,
                TaskStatus::InReview,
                TaskStatus::LimitReached,
            ],
            Self::Done => TaskStatus::DONE,
            Self::Queued => &[TaskStatus::Queued],
            Self::Running => &[TaskStatus::Running, TaskStatus::RateLimited],
        }
    }
}

/// The order of the task list. The URL carries it as `sort` (`updated` is the default and left
/// out).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TaskSort {
    /// Last update, newest first (`tasks.updated_at`: creation, status changes and renames).
    #[default]
    Updated,
    /// Last update, oldest first.
    UpdatedAsc,
    /// Creation, newest first.
    Created,
}

impl TaskSort {
    pub const ALL: [Self; 3] = [Self::Updated, Self::UpdatedAsc, Self::Created];

    /// The sort of a `sort` query value; an unknown value (a stale link) is the default.
    pub fn from_query(value: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|sort| sort.as_query() == value)
            .unwrap_or_default()
    }

    /// The `sort` query value.
    pub const fn as_query(self) -> &'static str {
        match self {
            Self::Updated => "updated",
            Self::UpdatedAsc => "updated-asc",
            Self::Created => "created",
        }
    }

    /// The name of the option in the sort menu.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Updated => "Recently updated",
            Self::UpdatedAsc => "Least recently updated",
            Self::Created => "Newest created",
        }
    }
}

/// Shared task status vocabulary (`tasks.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Created with an unsatisfied dependency; has never started.
    AwaitingDependencies,
    Queued,
    Running,
    Waiting,
    /// The last run waited for an answer or approval that did not arrive in time.
    Blocked,
    /// The agent called `complete_task`; the PR waits for review.
    InReview,
    /// A human marked the task done, or its pull request was merged.
    Completed,
    /// A human cancelled the task; a new message reopens it.
    Cancelled,
    RateLimited,
    LimitReached,
    Failed,
}

impl TaskStatus {
    /// The final statuses (`StatusGroup::Done`). For SQL, bound as `status = ANY($n)` /
    /// `<> ALL($n)` through [`Self::as_str`]; the partial index `tasks_open_branch` repeats the
    /// list and a `df-db` test pins it.
    pub const DONE: &'static [Self] = &[Self::Completed, Self::Cancelled, Self::Failed];

    /// Whether the status is one of [`Self::DONE`].
    pub fn is_done(self) -> bool {
        Self::DONE.contains(&self)
    }

    /// The statuses that wait for the scheduler to start the next run, possibly at a resume time.
    /// For SQL like [`Self::DONE`].
    pub const WAITS_FOR_RESUME: &'static [Self] = &[Self::Queued, Self::RateLimited];

    /// The statuses of a task a board member closed: `completed` and `cancelled`. Retention
    /// deletes the volume of such a task after `volumes.retainAfterCloseSeconds`; a `failed`
    /// task is not in it and waits for the idle time like any other. For SQL like [`Self::DONE`].
    pub const CLOSED: &'static [Self] = &[Self::Completed, Self::Cancelled];

    /// The statuses in which a subtask no longer holds back its parent's completion (unless it
    /// has an unmerged PR into the parent's branch, see `task-tree` "Open subtasks"). For SQL
    /// like [`Self::DONE`].
    pub const SUBTASK_FINISHED: &'static [Self] = &[
        Self::InReview,
        Self::Completed,
        Self::Failed,
        Self::Cancelled,
    ];

    /// The statuses a subtask counts as done in its parent's progress: `in_review` and
    /// `completed`. For SQL like [`Self::DONE`].
    pub const SUBTASK_DONE: &'static [Self] = &[Self::InReview, Self::Completed];

    /// The statuses in which a task can need a board member (`task-ui`, "Needs you"). `in_review`
    /// needs you only if the task is no subtask, or has a pull request or a pending pull-request
    /// job, and its parent agent does not merge it (`subtask_merge: parent-agent`, base task =
    /// parent, parent not final); the list query decides that, see `task-list-tree` design D3.
    /// For SQL like [`Self::DONE`].
    pub const MAY_NEED_YOU: &'static [Self] = &[
        Self::Waiting,
        Self::Blocked,
        Self::LimitReached,
        Self::InReview,
    ];

    pub const fn group(&self) -> StatusGroup {
        // Every variant is named, so a new one fails to compile until it is grouped; a test pins
        // `DONE` to the `Done` arm.
        match self {
            Self::Queued | Self::Running | Self::RateLimited => StatusGroup::Active,
            Self::AwaitingDependencies
            | Self::Waiting
            | Self::Blocked
            | Self::InReview
            | Self::LimitReached => StatusGroup::Waiting,
            Self::Completed | Self::Cancelled | Self::Failed => StatusGroup::Done,
        }
    }

    /// `slice.contains(self)` for a `const fn`.
    const fn is_in(self, slice: &[Self]) -> bool {
        match slice {
            [first, rest @ ..] => *first as u8 == self as u8 || self.is_in(rest),
            [] => false,
        }
    }

    /// Whether a board member may mark a task in this status done: not while a run works or is
    /// about to (`queued`, `running`) and not twice (`completed`).
    pub const fn can_mark_done(&self) -> bool {
        !matches!(self, Self::Queued | Self::Running | Self::Completed)
    }

    /// Whether a board member may cancel a task in this status: any but the two final ones.
    pub const fn can_cancel(&self) -> bool {
        !matches!(self, Self::Completed | Self::Cancelled)
    }

    /// Whether a task in this status waits for the scheduler to start its next run, possibly at
    /// a resume time.
    pub const fn waits_for_resume(&self) -> bool {
        self.is_in(Self::WAITS_FOR_RESUME)
    }

    pub const ALL: &'static [Self] = &[
        Self::AwaitingDependencies,
        Self::Queued,
        Self::Running,
        Self::Waiting,
        Self::Blocked,
        Self::InReview,
        Self::Completed,
        Self::Cancelled,
        Self::RateLimited,
        Self::LimitReached,
        Self::Failed,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::AwaitingDependencies => "awaiting_dependencies",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
            Self::InReview => "in_review",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::RateLimited => "rate_limited",
            Self::LimitReached => "limit_reached",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl TryFrom<String> for TaskStatus {
    type Error = ParseEnumError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl FromStr for TaskStatus {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "awaiting_dependencies" => Ok(Self::AwaitingDependencies),
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "waiting" => Ok(Self::Waiting),
            "blocked" => Ok(Self::Blocked),
            "in_review" => Ok(Self::InReview),
            "completed" => Ok(Self::Completed),
            "cancelled" => Ok(Self::Cancelled),
            "rate_limited" => Ok(Self::RateLimited),
            "limit_reached" => Ok(Self::LimitReached),
            "failed" => Ok(Self::Failed),
            _ => Err(ParseEnumError {
                kind: "TaskStatus",
                value: s.to_string(),
            }),
        }
    }
}

/// What a task is (`tasks.kind`), fixed at creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// Work on a branch that ends in a pull request.
    Task,
    /// A conversation of a board member with a persona (key suffix `-CHAT`).
    Chat,
}

impl TaskKind {
    /// Whether a task of this kind whose workspace is or is not read-only is a read-only subtask:
    /// a task, not a chat, with a read-only workspace. The one place that rule is written.
    pub const fn is_read_only_subtask(self, read_only_workspace: bool) -> bool {
        matches!(self, Self::Task) && read_only_workspace
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Chat => "chat",
        }
    }
}

impl fmt::Display for TaskKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskKind {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "task" => Ok(Self::Task),
            "chat" => Ok(Self::Chat),
            _ => Err(ParseEnumError {
                kind: "TaskKind",
                value: s.to_string(),
            }),
        }
    }
}

/// How a task depends on another one (`task_dependencies.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    /// The target completed at least once, or is done.
    Completion,
    /// The target is done: a board member marked it done or its pull request was merged.
    Done,
}

impl DependencyKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Completion => "completion",
            Self::Done => "done",
        }
    }
}

impl fmt::Display for DependencyKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DependencyKind {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "completion" => Ok(Self::Completion),
            "done" => Ok(Self::Done),
            _ => Err(ParseEnumError {
                kind: "DependencyKind",
                value: s.to_string(),
            }),
        }
    }
}

/// Whether a dependency of `kind` is satisfied by its target, given the times the target first
/// completed and first became done. A satisfied dependency stays satisfied: both times are set
/// once.
pub const fn is_satisfied(
    kind: DependencyKind,
    first_completed_at: Option<Timestamp>,
    first_done_at: Option<Timestamp>,
) -> bool {
    first_done_at.is_some()
        || matches!(kind, DependencyKind::Completion) && first_completed_at.is_some()
}

/// Run lifecycle state (`runs.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Pending,
    Provisioning,
    Connecting,
    Preparing,
    Running,
    AwaitingInput,
    /// The turn ended and a job is pending.
    AwaitingJob,
    Finalizing,
    Succeeded,
    Failed,
    Cancelled,
}

impl RunState {
    pub const ALL: &'static [Self] = &[
        Self::Pending,
        Self::Provisioning,
        Self::Connecting,
        Self::Preparing,
        Self::Running,
        Self::AwaitingInput,
        Self::AwaitingJob,
        Self::Finalizing,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
    ];

    /// The terminal states, for SQL (`state = ANY($n)`); pinned against [`Self::is_terminal`].
    pub const TERMINAL: &'static [&'static str] = &["succeeded", "failed", "cancelled"];

    /// The states a board member can no longer command: [`Self::TERMINAL`] and `finalizing`;
    /// pinned against [`Self::can_stop`].
    pub const NOT_COMMANDABLE: &'static [&'static str] =
        &["succeeded", "failed", "cancelled", "finalizing"];

    /// The states of a run whose runtime is up and that is not ending yet; a stop moves them to
    /// `finalizing`. For SQL; pinned against the enum.
    pub const RUNTIME_UP: &'static [&'static str] =
        &["preparing", "running", "awaiting_input", "awaiting_job"];

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Provisioning => "provisioning",
            Self::Connecting => "connecting",
            Self::Preparing => "preparing",
            Self::Running => "running",
            Self::AwaitingInput => "awaiting_input",
            Self::AwaitingJob => "awaiting_job",
            Self::Finalizing => "finalizing",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Returns `true` if the run has reached a terminal state.
    pub const fn is_terminal(&self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    /// Returns `true` if the runtime has not opened its stream yet (`pending`, `provisioning`,
    /// `connecting`).
    pub const fn is_unconnected(&self) -> bool {
        matches!(self, Self::Pending | Self::Provisioning | Self::Connecting)
    }

    /// Returns `true` if the runtime is up and the run is not ending; pinned against
    /// [`Self::RUNTIME_UP`].
    pub const fn is_runtime_up(&self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Running | Self::AwaitingInput | Self::AwaitingJob
        )
    }

    /// Returns `true` if a board member can still stop the run: it is neither over nor ending.
    pub const fn can_stop(&self) -> bool {
        !self.is_terminal() && !matches!(self, Self::Finalizing)
    }
}

impl fmt::Display for RunState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl TryFrom<String> for RunState {
    type Error = ParseEnumError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl FromStr for RunState {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(Self::Pending),
            "provisioning" => Ok(Self::Provisioning),
            "connecting" => Ok(Self::Connecting),
            "preparing" => Ok(Self::Preparing),
            "running" => Ok(Self::Running),
            "awaiting_input" => Ok(Self::AwaitingInput),
            "awaiting_job" => Ok(Self::AwaitingJob),
            "finalizing" => Ok(Self::Finalizing),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(ParseEnumError {
                kind: "RunState",
                value: s.to_string(),
            }),
        }
    }
}

/// Detail of a `provisioning_failed` run that the provider rejected for lack of capacity (an
/// exceeded quota). The task is re-queued without counting a resume.
pub const CAPACITY_DETAIL: &str = "capacity";

/// Run end outcome (`runs.outcome`), covering both runtime-reported outcomes
/// and control-plane-side failure outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Completed,
    EndTurn,
    Blocked,
    LimitReached,
    RateLimited,
    Cancelled,
    Failed,
    ProvisioningFailed,
    ConnectTimeout,
    SandboxLost,
}

impl RunOutcome {
    pub const ALL: &'static [Self] = &[
        Self::Completed,
        Self::EndTurn,
        Self::Blocked,
        Self::LimitReached,
        Self::RateLimited,
        Self::Cancelled,
        Self::Failed,
        Self::ProvisioningFailed,
        Self::ConnectTimeout,
        Self::SandboxLost,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::EndTurn => "end_turn",
            Self::Blocked => "blocked",
            Self::LimitReached => "limit_reached",
            Self::RateLimited => "rate_limited",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
            Self::ProvisioningFailed => "provisioning_failed",
            Self::ConnectTimeout => "connect_timeout",
            Self::SandboxLost => "sandbox_lost",
        }
    }

    /// Run state for a finished run (design D4).
    pub const fn run_state(self) -> RunState {
        match self {
            Self::Completed
            | Self::EndTurn
            | Self::Blocked
            | Self::LimitReached
            | Self::RateLimited => RunState::Succeeded,
            Self::Cancelled => RunState::Cancelled,
            Self::Failed | Self::ProvisioningFailed | Self::ConnectTimeout | Self::SandboxLost => {
                RunState::Failed
            }
        }
    }
}

impl fmt::Display for RunOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RunOutcome {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "completed" => Ok(Self::Completed),
            "end_turn" => Ok(Self::EndTurn),
            "blocked" => Ok(Self::Blocked),
            "limit_reached" => Ok(Self::LimitReached),
            "rate_limited" => Ok(Self::RateLimited),
            "cancelled" => Ok(Self::Cancelled),
            "failed" => Ok(Self::Failed),
            "provisioning_failed" => Ok(Self::ProvisioningFailed),
            "connect_timeout" => Ok(Self::ConnectTimeout),
            "sandbox_lost" => Ok(Self::SandboxLost),
            _ => Err(ParseEnumError {
                kind: "RunOutcome",
                value: s.to_string(),
            }),
        }
    }
}

/// Reasons of system principals that [`Principal::display_name`] names for the UI.
pub mod system_reason {
    pub const TASK_ASSIGNED: &str = "task.assigned";
    pub const RUN_RESUMED: &str = "run.resumed";
    pub const REQUEST_DECIDED: &str = "request.decided";
    pub const PUSH_REJECTED: &str = "push.rejected";
    pub const WEBHOOK: &str = "webhook";
    /// The message a parent gets when a subtask ends.
    pub const CHILD_ENDED: &str = "task.child_ended";
    /// The message a parent gets when a subtask stalls (design D4 of
    /// `wake-parent-on-stopped-subtask`).
    pub const CHILD_STALLED: &str = "task.child_stalled";
    /// The message a parent gets when a subtask asks it a question.
    pub const QUESTION_ASKED: &str = "question.asked";
    /// The message a task gets when the issue of an approved `create-issue` request exists, or
    /// could not be created.
    pub const ISSUE_CREATED: &str = "issue.created";
    /// The message a task gets when a job of its run ends (change `run-job-tool`).
    pub const JOB_ENDED: &str = "job.ended";
    /// The principal that deletes a task by the retention policy (`task-retention` D10).
    pub const RETENTION: &str = "retention";

    /// The name shown for a system reason that is not in [`NAMES`].
    pub const FALLBACK_NAME: &str = "Dark Factory";

    /// Every reason above with the author name shown for it.
    pub const NAMES: [(&str, &str); 11] = [
        (JOB_ENDED, "Job"),
        (TASK_ASSIGNED, "Task assignment"),
        (RUN_RESUMED, "Resume"),
        (REQUEST_DECIDED, "Request decision"),
        (PUSH_REJECTED, "Push check"),
        (WEBHOOK, "Forge events"),
        (CHILD_ENDED, "Subtask update"),
        (CHILD_STALLED, "Subtask stalled"),
        (QUESTION_ASKED, "Subtask question"),
        (ISSUE_CREATED, "Issue"),
        (RETENTION, "Task retention"),
    ];
}

/// Identifies who performed an action or authored a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Principal {
    Human {
        user_id: UserId,
        display_name: String,
    },
    Agent {
        persona_id: PersonaId,
        display_name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        run_id: Option<RunId>,
        task_id: TaskId,
    },
    System {
        reason: String,
    },
    /// A routine that created a task. `name` is the routine's name at firing time.
    Routine {
        routine_id: RoutineId,
        name: String,
    },
}

impl Principal {
    /// Creates a routine principal.
    pub fn routine(routine_id: RoutineId, name: impl Into<String>) -> Self {
        Self::Routine {
            routine_id,
            name: name.into(),
        }
    }

    /// Creates a human principal.
    pub fn human(user_id: UserId, display_name: impl Into<String>) -> Self {
        Self::Human {
            user_id,
            display_name: display_name.into(),
        }
    }

    /// Creates an agent principal.
    pub fn agent(
        persona_id: PersonaId,
        display_name: impl Into<String>,
        run_id: Option<RunId>,
        task_id: TaskId,
    ) -> Self {
        Self::Agent {
            persona_id,
            display_name: display_name.into(),
            run_id,
            task_id,
        }
    }

    /// Creates a system principal with a machine-readable reason (e.g. `"task.assigned"`).
    pub fn system(reason: impl Into<String>) -> Self {
        Self::System {
            reason: reason.into(),
        }
    }

    /// The author name used in the UI and harness prompts.
    pub fn display_name(&self) -> &str {
        match self {
            Self::Human { display_name, .. } | Self::Agent { display_name, .. } => display_name,
            Self::Routine { name, .. } => name,
            Self::System { reason } => system_reason::NAMES
                .iter()
                .find(|(known, _)| known == reason)
                .map_or(system_reason::FALLBACK_NAME, |(_, name)| name),
        }
    }

    /// The author name of an agent or the system, `None` for a human.
    pub fn non_human_name(&self) -> Option<&str> {
        match self {
            Self::Human { .. } => None,
            Self::Agent { .. } | Self::System { .. } | Self::Routine { .. } => {
                Some(self.display_name())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_run_outcome_maps_to_its_run_state() {
        let expected = [
            (RunOutcome::Completed, RunState::Succeeded),
            (RunOutcome::EndTurn, RunState::Succeeded),
            (RunOutcome::Blocked, RunState::Succeeded),
            (RunOutcome::LimitReached, RunState::Succeeded),
            (RunOutcome::RateLimited, RunState::Succeeded),
            (RunOutcome::Cancelled, RunState::Cancelled),
            (RunOutcome::Failed, RunState::Failed),
            (RunOutcome::ProvisioningFailed, RunState::Failed),
            (RunOutcome::ConnectTimeout, RunState::Failed),
            (RunOutcome::SandboxLost, RunState::Failed),
        ];
        assert_eq!(expected.len(), RunOutcome::ALL.len());
        for (outcome, state) in expected {
            assert_eq!(outcome.run_state(), state, "{outcome}");
        }
    }

    #[test]
    fn task_kind_roundtrips_through_its_string() {
        for kind in [TaskKind::Task, TaskKind::Chat] {
            assert_eq!(TaskKind::from_str(kind.as_str()).unwrap(), kind);
        }
        assert!(TaskKind::from_str("epic").is_err());
    }

    #[test]
    fn task_status_string_and_serde_roundtrip() {
        let expected = [
            (TaskStatus::Queued, "queued"),
            (TaskStatus::Running, "running"),
            (TaskStatus::Waiting, "waiting"),
            (TaskStatus::Blocked, "blocked"),
            (TaskStatus::InReview, "in_review"),
            (TaskStatus::Completed, "completed"),
            (TaskStatus::Cancelled, "cancelled"),
            (TaskStatus::RateLimited, "rate_limited"),
            (TaskStatus::LimitReached, "limit_reached"),
            (TaskStatus::Failed, "failed"),
            (TaskStatus::AwaitingDependencies, "awaiting_dependencies"),
        ];
        assert_eq!(expected.len(), TaskStatus::ALL.len());

        for (status, s) in expected {
            assert_eq!(status.as_str(), s);
            assert_eq!(status.to_string(), s);
            assert_eq!(TaskStatus::from_str(s).unwrap(), status);

            let json = serde_json::to_string(&status).unwrap();
            assert_eq!(json, format!("\"{s}\""));
            let parsed: TaskStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, status);
        }

        assert!(TaskStatus::from_str("unknown").is_err());
    }

    #[test]
    fn task_sorts_parse_from_the_url_and_unknown_values_are_the_default() {
        assert_eq!(TaskSort::default(), TaskSort::Updated);
        for sort in TaskSort::ALL {
            assert_eq!(TaskSort::from_query(sort.as_query()), sort);
        }
        assert_eq!(TaskSort::from_query("updated-asc"), TaskSort::UpdatedAsc);
        assert_eq!(TaskSort::from_query("created"), TaskSort::Created);
        for stale in ["", "bogus", "Created", "created-asc"] {
            assert_eq!(TaskSort::from_query(stale), TaskSort::Updated, "{stale}");
        }
    }

    #[test]
    fn status_sets_select_the_statuses_of_the_filters_and_counters() {
        use TaskStatus::*;
        assert_eq!(StatusSet::Queued.statuses(), [Queued]);
        assert_eq!(StatusSet::Running.statuses(), [Running, RateLimited]);
        assert_eq!(
            StatusSet::Waiting.statuses(),
            [
                AwaitingDependencies,
                Waiting,
                Blocked,
                InReview,
                LimitReached
            ]
        );
        assert_eq!(StatusSet::Done.statuses(), [Completed, Cancelled, Failed]);
        // Active is every status outside Done.
        let open: Vec<_> = TaskStatus::ALL
            .iter()
            .filter(|s| !TaskStatus::DONE.contains(s))
            .copied()
            .collect();
        assert_eq!(StatusSet::Active.statuses(), open);
        // The Waiting and Done sets are the statuses `TaskStatus::group` assigns to them.
        for (set, group) in [
            (StatusSet::Waiting, StatusGroup::Waiting),
            (StatusSet::Done, StatusGroup::Done),
        ] {
            let by_group: Vec<_> = TaskStatus::ALL
                .iter()
                .filter(|s| s.group() == group)
                .collect();
            assert_eq!(set.statuses().len(), by_group.len(), "{group:?}");
            assert!(
                set.statuses().iter().all(|s| s.group() == group),
                "{group:?}"
            );
        }
    }

    #[test]
    fn only_idle_or_ended_statuses_can_be_marked_done() {
        use TaskStatus::*;
        for status in [
            AwaitingDependencies,
            Waiting,
            Blocked,
            InReview,
            RateLimited,
            LimitReached,
            Failed,
            Cancelled,
        ] {
            assert!(status.can_mark_done(), "{status}");
        }
        for status in [Queued, Running, Completed] {
            assert!(!status.can_mark_done(), "{status}");
        }
    }

    #[test]
    fn the_done_statuses_are_the_members_of_the_done_group_and_set() {
        let done: Vec<_> = TaskStatus::ALL
            .iter()
            .filter(|s| s.group() == StatusGroup::Done)
            .collect();
        assert_eq!(done, TaskStatus::DONE.iter().collect::<Vec<_>>());
        assert_eq!(TaskStatus::DONE, StatusSet::Done.statuses());
    }

    #[test]
    fn the_statuses_that_may_need_you_are_pinned() {
        assert_eq!(
            TaskStatus::MAY_NEED_YOU,
            [
                TaskStatus::Waiting,
                TaskStatus::Blocked,
                TaskStatus::LimitReached,
                TaskStatus::InReview
            ]
        );
    }

    #[test]
    fn closed_statuses_are_completed_and_cancelled_but_not_failed() {
        assert_eq!(
            TaskStatus::CLOSED,
            [TaskStatus::Completed, TaskStatus::Cancelled]
        );
    }

    #[test]
    fn the_resume_statuses_are_those_that_wait_for_resume() {
        use TaskStatus::*;
        assert_eq!(TaskStatus::WAITS_FOR_RESUME, [Queued, RateLimited]);
        for status in TaskStatus::ALL {
            assert_eq!(
                status.waits_for_resume(),
                TaskStatus::WAITS_FOR_RESUME.contains(status),
                "{status}"
            );
        }
    }

    #[test]
    fn only_final_statuses_cannot_be_cancelled() {
        for status in TaskStatus::ALL {
            let final_status = matches!(status, TaskStatus::Completed | TaskStatus::Cancelled);
            assert_eq!(status.can_cancel(), !final_status, "{status}");
        }
    }

    #[test]
    fn every_status_has_a_group() {
        use StatusGroup::*;
        let expected = [
            (TaskStatus::Queued, Active),
            (TaskStatus::Running, Active),
            (TaskStatus::RateLimited, Active),
            (TaskStatus::Waiting, Waiting),
            (TaskStatus::Blocked, Waiting),
            (TaskStatus::InReview, Waiting),
            (TaskStatus::LimitReached, Waiting),
            (TaskStatus::Completed, Done),
            (TaskStatus::Cancelled, Done),
            (TaskStatus::Failed, Done),
            (TaskStatus::AwaitingDependencies, Waiting),
        ];
        assert_eq!(expected.len(), TaskStatus::ALL.len());
        for (status, group) in expected {
            assert_eq!(status.group(), group, "{status}");
        }
    }

    #[test]
    fn run_state_sql_lists_match_the_predicates() {
        for state in RunState::ALL {
            let s = state.as_str();
            assert_eq!(RunState::TERMINAL.contains(&s), state.is_terminal(), "{s}");
            assert_eq!(
                RunState::NOT_COMMANDABLE.contains(&s),
                !state.can_stop(),
                "{s}"
            );
            assert_eq!(
                RunState::RUNTIME_UP.contains(&s),
                state.is_runtime_up(),
                "{s}"
            );
        }
    }

    #[test]
    fn run_state_string_and_terminal_checks() {
        let expected = [
            (RunState::Pending, "pending", false),
            (RunState::Provisioning, "provisioning", false),
            (RunState::Connecting, "connecting", false),
            (RunState::Preparing, "preparing", false),
            (RunState::Running, "running", false),
            (RunState::AwaitingInput, "awaiting_input", false),
            (RunState::AwaitingJob, "awaiting_job", false),
            (RunState::Finalizing, "finalizing", false),
            (RunState::Succeeded, "succeeded", true),
            (RunState::Failed, "failed", true),
            (RunState::Cancelled, "cancelled", true),
        ];
        assert_eq!(expected.len(), RunState::ALL.len());

        for (state, s, terminal) in expected {
            assert_eq!(state.as_str(), s);
            assert_eq!(state.to_string(), s);
            assert_eq!(state.is_terminal(), terminal);
            assert_eq!(RunState::from_str(s).unwrap(), state);

            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(json, format!("\"{s}\""));
            let parsed: RunState = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, state);
        }

        assert!(RunState::from_str("invalid").is_err());
    }

    #[test]
    fn run_outcome_string_and_serde_roundtrip() {
        let expected = [
            (RunOutcome::Completed, "completed"),
            (RunOutcome::EndTurn, "end_turn"),
            (RunOutcome::Blocked, "blocked"),
            (RunOutcome::LimitReached, "limit_reached"),
            (RunOutcome::RateLimited, "rate_limited"),
            (RunOutcome::Cancelled, "cancelled"),
            (RunOutcome::Failed, "failed"),
            (RunOutcome::ProvisioningFailed, "provisioning_failed"),
            (RunOutcome::ConnectTimeout, "connect_timeout"),
            (RunOutcome::SandboxLost, "sandbox_lost"),
        ];
        assert_eq!(expected.len(), RunOutcome::ALL.len());

        for (outcome, s) in expected {
            assert_eq!(outcome.as_str(), s);
            assert_eq!(outcome.to_string(), s);
            assert_eq!(RunOutcome::from_str(s).unwrap(), outcome);

            let json = serde_json::to_string(&outcome).unwrap();
            assert_eq!(json, format!("\"{s}\""));
            let parsed: RunOutcome = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, outcome);
        }

        assert!(RunOutcome::from_str("bogus").is_err());
    }

    #[test]
    fn dependency_kind_string_and_serde_roundtrip() {
        for (kind, s) in [
            (DependencyKind::Completion, "completion"),
            (DependencyKind::Done, "done"),
        ] {
            assert_eq!(kind.as_str(), s);
            assert_eq!(DependencyKind::from_str(s).unwrap(), kind);
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{s}\""));
            assert_eq!(serde_json::from_str::<DependencyKind>(&json).unwrap(), kind);
        }
        assert!(DependencyKind::from_str("start").is_err());
    }

    #[test]
    fn a_dependency_is_satisfied_by_the_event_of_its_kind_or_by_done() {
        let at = Some(Timestamp::now());
        let cases = [
            // (kind, first completed, first done, satisfied)
            (DependencyKind::Completion, None, None, false),
            (DependencyKind::Completion, at, None, true),
            (DependencyKind::Completion, None, at, true),
            (DependencyKind::Done, None, None, false),
            (DependencyKind::Done, at, None, false),
            (DependencyKind::Done, None, at, true),
            (DependencyKind::Done, at, at, true),
        ];
        for (kind, completed, done, satisfied) in cases {
            assert_eq!(is_satisfied(kind, completed, done), satisfied, "{kind:?}");
        }
    }

    #[test]
    fn principal_display_name_preserves_human_and_agent_names() {
        let human = Principal::human(UserId::new(), "Peter Kurfer");
        let agent = Principal::agent(PersonaId::new(), "Linus", Some(RunId::new()), TaskId::new());

        assert_eq!(human.display_name(), "Peter Kurfer");
        assert_eq!(agent.display_name(), "Linus");
    }

    #[test]
    fn non_human_name_is_only_set_for_agents_and_the_system() {
        let human = Principal::human(UserId::new(), "Peter Kurfer");
        let agent = Principal::agent(PersonaId::new(), "Linus", None, TaskId::new());

        assert_eq!(human.non_human_name(), None);
        assert_eq!(agent.non_human_name(), Some("Linus"));
        assert_eq!(
            Principal::system(system_reason::TASK_ASSIGNED).non_human_name(),
            Some("Task assignment")
        );
    }

    #[test]
    fn every_system_reason_has_its_own_display_name() {
        for (reason, name) in system_reason::NAMES {
            assert_eq!(Principal::system(reason).display_name(), name, "{reason}");
            assert_ne!(name, system_reason::FALLBACK_NAME, "{reason}");
        }
    }

    #[test]
    fn principal_display_name_falls_back_for_unknown_reasons() {
        for reason in ["", "unknown", "task.assigned.extra"] {
            assert_eq!(
                Principal::system(reason).display_name(),
                system_reason::FALLBACK_NAME,
                "{reason}"
            );
        }
    }

    #[test]
    fn principal_json_roundtrip() {
        let principals = [
            Principal::human(UserId::new(), "Peter"),
            Principal::agent(PersonaId::new(), "Linus", Some(RunId::new()), TaskId::new()),
            Principal::system("task.assigned"),
            Principal::routine(RoutineId::new(), "Nightly deps"),
        ];

        for p in principals {
            let json = serde_json::to_string(&p).unwrap();
            let decoded: Principal = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, p);
        }
    }
}
