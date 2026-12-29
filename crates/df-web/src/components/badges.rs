//! Status badges and chips.

use df_core::config::{CLAUDE_CODE_HARNESS, MISTRAL_VIBE_HARNESS, OPENCODE_HARNESS};
use df_core::{ImageBuildState, RunState, TaskStatus};
use df_db::memories::ChangeLabel;
use maud::{Markup, html};

const BADGE: &str =
    "inline-flex shrink-0 items-center rounded-full px-2 py-0.5 text-xs font-medium";

/// Color family of a badge; each has a background and a foreground token pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Running,
    Waiting,
    Queued,
    Completed,
    Failed,
    /// A cancelled task or run: outlined, no fill.
    Cancelled,
    /// Rate limited or limit reached.
    Limited,
    /// The agent is done and the PR waits for review.
    Review,
}

impl Tone {
    pub(crate) const fn class(self) -> &'static str {
        match self {
            Self::Running => "bg-status-running-bg text-status-running-fg",
            Self::Waiting => "bg-status-waiting-bg text-status-waiting-fg",
            Self::Queued => "bg-status-queued-bg text-status-queued-fg",
            Self::Completed => "bg-status-completed-bg text-status-completed-fg",
            Self::Failed => "bg-status-failed-bg text-status-failed-fg",
            Self::Cancelled => "border border-border-strong bg-panel text-muted",
            Self::Limited => "bg-status-limited-bg text-status-limited-fg",
            Self::Review => "bg-status-review-bg text-status-review-fg",
        }
    }

    /// Background of a status dot: the foreground token of the tone.
    pub const fn dot_class(self) -> &'static str {
        match self {
            Self::Running => "bg-status-running-fg",
            Self::Waiting => "bg-status-waiting-fg",
            Self::Queued => "bg-status-queued-fg",
            Self::Completed => "bg-status-completed-fg",
            Self::Failed => "bg-status-failed-fg",
            Self::Cancelled => "bg-muted",
            Self::Limited => "bg-status-limited-fg",
            Self::Review => "bg-status-review-fg",
        }
    }

    /// Border of a status circle: the foreground token of the tone.
    pub const fn ring_class(self) -> &'static str {
        match self {
            Self::Running => "border-status-running-fg",
            Self::Waiting => "border-status-waiting-fg",
            Self::Queued => "border-status-queued-fg",
            Self::Completed => "border-status-completed-fg",
            Self::Failed => "border-status-failed-fg",
            Self::Cancelled => "border-muted",
            Self::Limited => "border-status-limited-fg",
            Self::Review => "border-status-review-fg",
        }
    }

    /// Tone of a task status.
    pub const fn of_status(status: TaskStatus) -> Self {
        match status {
            TaskStatus::Queued | TaskStatus::AwaitingDependencies => Self::Queued,
            TaskStatus::Running => Self::Running,
            TaskStatus::Waiting | TaskStatus::Blocked => Self::Waiting,
            TaskStatus::InReview => Self::Review,
            TaskStatus::Completed => Self::Completed,
            TaskStatus::RateLimited | TaskStatus::LimitReached => Self::Limited,
            TaskStatus::Cancelled => Self::Cancelled,
            TaskStatus::Failed => Self::Failed,
        }
    }

    /// Tone of a run state.
    pub const fn of_run(state: RunState) -> Self {
        match state {
            RunState::Running | RunState::AwaitingJob | RunState::Finalizing => Self::Running,
            RunState::Succeeded => Self::Completed,
            RunState::Failed => Self::Failed,
            RunState::AwaitingInput => Self::Waiting,
            RunState::Pending
            | RunState::Provisioning
            | RunState::Connecting
            | RunState::Preparing => Self::Queued,
            RunState::Cancelled => Self::Cancelled,
        }
    }
}

impl Tone {
    /// Tone of an image build state; `queued` and `preparing` share one.
    pub const fn of_build(state: ImageBuildState) -> Self {
        match state {
            ImageBuildState::Queued | ImageBuildState::Preparing => Self::Queued,
            ImageBuildState::Running => Self::Running,
            ImageBuildState::Succeeded => Self::Completed,
            ImageBuildState::Failed => Self::Failed,
            ImageBuildState::Cancelled => Self::Cancelled,
        }
    }
}

/// The label of a run state in a run badge (`task-ui`, "Run state labels").
pub const fn run_state_label(state: RunState) -> &'static str {
    match state {
        RunState::Pending => "Pending",
        RunState::Provisioning => "Provisioning",
        RunState::Connecting => "Connecting",
        RunState::Preparing => "Preparing",
        RunState::Running => "Running",
        RunState::AwaitingInput => "Waiting for input",
        RunState::AwaitingJob => "Waiting for job",
        RunState::Finalizing => "Finalizing",
        RunState::Succeeded => "Succeeded",
        RunState::Failed => "Failed",
        RunState::Cancelled => "Cancelled",
    }
}

/// The badge of an image build state: "Queued", "Preparing", "Running", "Succeeded", "Failed" or
/// "Cancelled".
pub fn build_badge(state: ImageBuildState) -> Markup {
    let label = match state {
        ImageBuildState::Queued => "Queued",
        ImageBuildState::Preparing => "Preparing",
        ImageBuildState::Running => "Running",
        ImageBuildState::Succeeded => "Succeeded",
        ImageBuildState::Failed => "Failed",
        ImageBuildState::Cancelled => "Cancelled",
    };
    tone_badge(Tone::of_build(state), label)
}

/// A badge with an arbitrary label.
pub fn tone_badge(tone: Tone, label: &str) -> Markup {
    html! { span class={(BADGE) " " (tone.class())} { (label) } }
}

/// The word the views show for what a run did to a memory.
pub fn change_label_text(label: ChangeLabel) -> &'static str {
    match label {
        ChangeLabel::Created => "Created",
        ChangeLabel::Replaced => "Replaced",
        ChangeLabel::Deleted => "Deleted",
    }
}

/// The badge of what a run did to a memory.
pub fn change_label_badge(label: ChangeLabel) -> Markup {
    let tone = match label {
        ChangeLabel::Created => Tone::Completed,
        ChangeLabel::Replaced => Tone::Running,
        ChangeLabel::Deleted => Tone::Failed,
    };
    tone_badge(tone, change_label_text(label))
}

/// Marks a pull request that was opened outside the factory (`task-branches`, "Attached pull
/// requests stay untouched"), in the neutral status-badge style.
pub fn attached_badge() -> Markup {
    html! {
        span class={(BADGE) " " (Tone::Queued.class())}
            title="Opened outside the factory; the factory comments but never changes it" { "attached" }
    }
}

/// The badge of a task status: the status name without underscores in the status's tone.
pub fn status_badge(status: TaskStatus) -> Markup {
    tone_badge(Tone::of_status(status), &status.as_str().replace('_', " "))
}

/// A plain count after a label (a tab, a list entry): 13 px, faint, no pill (`PenPot`: the `count`
/// layer of `Tab` and the count of the "Archived chats" row).
pub fn count_label(label: &str) -> Markup {
    html! { span class="ml-1.5 text-meta font-normal text-faint" { (label) } }
}

/// An outlined pill with a count or a fraction (`PenPot`: `subtasks chip`): the `done/total` of a
/// task with subtasks.
pub fn count_pill(label: &str) -> Markup {
    html! {
        span class="inline-flex shrink-0 items-center rounded-full border border-border px-1.5 py-px font-mono text-2xs text-muted" { (label) }
    }
}

/// Sizes of a [`StatusDot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotSize {
    /// 6 px: the live dot inside a badge.
    Small,
    /// 8 px: next to a status line, a count or a table heading.
    Regular,
    /// 10 px: the needs-you dot of a row.
    Medium,
    /// 12 px: the status of a task or chat in the details strip.
    Large,
}

impl DotSize {
    const fn class(self) -> &'static str {
        match self {
            Self::Small => "size-1.5",
            Self::Regular => "size-2",
            Self::Medium => "size-2.5",
            Self::Large => "size-3",
        }
    }
}

/// A dot in the color of a tone. With a `label` it is an image with that name, without one it is
/// decoration for screen readers (the text next to it says the same).
#[derive(Debug, Clone, Copy)]
pub struct StatusDot<'a> {
    pub tone: Tone,
    pub size: DotSize,
    pub label: Option<&'a str>,
}

impl StatusDot<'_> {
    pub fn render(&self) -> Markup {
        let class = format!(
            "inline-block shrink-0 rounded-full {} {}",
            self.size.class(),
            self.tone.dot_class()
        );
        html! {
            @if let Some(label) = self.label {
                span role="img" aria-label=(label) title=(label) class=(class) {}
            } @else {
                span aria-hidden="true" class=(class) {}
            }
        }
    }
}

/// A decorative 8 px dot in the color of `tone`.
pub fn status_dot(tone: Tone) -> Markup {
    StatusDot {
        tone,
        size: DotSize::Regular,
        label: None,
    }
    .render()
}

/// The dot of a chat or task that needs a board member, named `name` ("Needs you" without one).
pub fn needs_you_dot(name: Option<&str>) -> Markup {
    StatusDot {
        tone: Tone::Limited,
        size: DotSize::Medium,
        label: Some(name.unwrap_or("Needs you")),
    }
    .render()
}

/// A harness by its product name, shown for a persona.
pub fn harness_label(harness: &str) -> &str {
    match harness {
        CLAUDE_CODE_HARNESS => "Claude Code",
        OPENCODE_HARNESS => "OpenCode",
        MISTRAL_VIBE_HARNESS => "Mistral Vibe",
        other => other,
    }
}

/// A neutral label, for example the project or persona of a task.
pub fn chip(label: &str) -> Markup {
    html! { span class="inline-flex items-center rounded-full bg-sunk px-2.5 py-0.5 text-xs text-muted" { (label) } }
}

/// The "deleted" marker after the title of a link to a deleted task (`task-retention` 7.3): a
/// grey pill. The link itself stays, muted instead of the link colour.
pub fn deleted_marker() -> Markup {
    html! { span class="inline-flex items-center rounded-full bg-sunk px-2 py-0.5 text-2xs text-faint" { "deleted" } }
}

/// The class of a link to a task page: the link colour, muted when the task was deleted
/// (`task-retention` 7.3, spec `task-ui`, "Links to deleted tasks").
pub fn task_link_class(deleted: bool) -> &'static str {
    if deleted {
        "text-muted hover:underline"
    } else {
        "text-accent-strong hover:underline"
    }
}

/// A link to a task page that stays when the task was deleted: [`task_link_class`] plus the
/// "deleted" marker after its title. `extra` carries site-specific classes (empty for most
/// links).
pub fn task_link(href: &str, title: Markup, deleted: bool, extra: &str) -> Markup {
    let class = if extra.is_empty() {
        task_link_class(deleted).to_string()
    } else {
        format!("{extra} {}", task_link_class(deleted))
    };
    html! {
        a href=(href) class=(class) { (title) }
        @if deleted { " " (deleted_marker()) }
    }
}

/// A filter choice: a link that is marked as current when `active`.
pub fn filter_chip(label: &str, href: &str, active: bool) -> Markup {
    let class = if active {
        "bg-accent-soft text-accent-strong border-accent-strong font-medium"
    } else {
        "bg-panel text-muted border-border hover:bg-sunk"
    };
    html! {
        a href=(href) aria-current=[active.then_some("true")]
            class={"inline-flex min-h-11 items-center rounded-full border px-3 text-sm lg:min-h-8 " (class)} { (label) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_has_its_own_tone_colors() {
        let expected = [
            (TaskStatus::Queued, "status-queued"),
            (TaskStatus::AwaitingDependencies, "status-queued"),
            (TaskStatus::Running, "status-running"),
            (TaskStatus::Waiting, "status-waiting"),
            (TaskStatus::Blocked, "status-waiting"),
            (TaskStatus::InReview, "status-review"),
            (TaskStatus::Completed, "status-completed"),
            (TaskStatus::RateLimited, "status-limited"),
            (TaskStatus::LimitReached, "status-limited"),
            (TaskStatus::Failed, "status-failed"),
        ];
        // Cancelled is outlined, not filled (see `a_cancelled_task_is_outlined`).
        assert_eq!(expected.len() + 1, TaskStatus::ALL.len());
        for (status, token) in expected {
            let html = status_badge(status).into_string();
            assert!(
                html.contains(&format!("bg-{token}-bg text-{token}-fg")),
                "{html}"
            );
            assert!(html.contains(&format!(">{}<", status.as_str().replace('_', " "))));
        }
    }

    #[test]
    fn a_cancelled_task_is_outlined_in_muted_colors() {
        let html = status_badge(TaskStatus::Cancelled).into_string();
        assert!(
            html.contains("border border-border-strong bg-panel text-muted"),
            "{html}"
        );
        assert!(html.contains(">cancelled<"));
        assert_eq!(Tone::of_run(RunState::Cancelled), Tone::Cancelled);
    }

    #[test]
    fn the_harness_is_shown_by_its_product_name() {
        assert_eq!(harness_label(CLAUDE_CODE_HARNESS), "Claude Code");
        assert_eq!(harness_label(OPENCODE_HARNESS), "OpenCode");
        assert_eq!(harness_label(MISTRAL_VIBE_HARNESS), "Mistral Vibe");
        assert_eq!(harness_label("other"), "other");
    }

    #[test]
    fn a_count_label_is_plain_faint_text_without_a_pill() {
        let html = count_label("3").into_string();

        assert_eq!(
            html,
            "<span class=\"ml-1.5 text-meta font-normal text-faint\">3</span>"
        );
    }

    #[test]
    fn a_count_pill_is_outlined_mono_text_with_the_label() {
        let html = count_pill("2/3").into_string();

        assert!(html.ends_with(">2/3</span>"), "{html}");
        for class in [
            "rounded-full",
            "border border-border",
            "px-1.5 py-px",
            "font-mono text-2xs text-muted",
        ] {
            assert!(html.contains(class), "{class}: {html}");
        }
        assert!(!html.contains("bg-"), "no fill: {html}");
    }

    #[test]
    fn a_status_dot_without_a_label_is_decoration_in_the_color_of_its_tone() {
        let html = status_dot(Tone::Failed).into_string();

        assert_eq!(
            html,
            "<span aria-hidden=\"true\" class=\"inline-block shrink-0 rounded-full size-2 bg-status-failed-fg\"></span>"
        );
    }

    #[test]
    fn a_labelled_status_dot_is_an_image_with_that_name_in_every_size() {
        for (size, class) in [
            (DotSize::Small, "size-1.5"),
            (DotSize::Regular, "size-2"),
            (DotSize::Medium, "size-2.5"),
            (DotSize::Large, "size-3"),
        ] {
            let html = StatusDot {
                tone: Tone::Running,
                size,
                label: Some("Status: running"),
            }
            .render()
            .into_string();

            assert!(
                html.contains(
                    "role=\"img\" aria-label=\"Status: running\" title=\"Status: running\""
                ),
                "{html}"
            );
            assert!(
                html.contains(class) && html.contains("bg-status-running-fg"),
                "{html}"
            );
            assert!(!html.contains("aria-hidden"), "{html}");
        }
    }

    #[test]
    fn the_needs_you_dot_is_a_labelled_medium_limited_dot() {
        let html = needs_you_dot(None).into_string();
        assert!(
            html.contains("aria-label=\"Needs you\"") && html.contains("size-2.5"),
            "{html}"
        );
        assert!(html.contains("bg-status-limited-fg"), "{html}");
        assert!(
            needs_you_dot(Some("2 subtasks need you"))
                .into_string()
                .contains("aria-label=\"2 subtasks need you\"")
        );
    }

    #[test]
    fn run_states_map_to_tones() {
        assert_eq!(Tone::of_run(RunState::Succeeded), Tone::Completed);
        assert_eq!(Tone::of_run(RunState::Failed), Tone::Failed);
        assert_eq!(Tone::of_run(RunState::AwaitingInput), Tone::Waiting);
    }

    #[test]
    fn every_run_state_has_its_label() {
        let expected = [
            (RunState::Pending, "Pending"),
            (RunState::Provisioning, "Provisioning"),
            (RunState::Connecting, "Connecting"),
            (RunState::Preparing, "Preparing"),
            (RunState::Running, "Running"),
            (RunState::AwaitingInput, "Waiting for input"),
            (RunState::AwaitingJob, "Waiting for job"),
            (RunState::Finalizing, "Finalizing"),
            (RunState::Succeeded, "Succeeded"),
            (RunState::Failed, "Failed"),
            (RunState::Cancelled, "Cancelled"),
        ];
        assert_eq!(expected.len(), RunState::ALL.len());
        for (state, label) in expected {
            assert_eq!(run_state_label(state), label, "{state:?}");
        }
    }

    #[test]
    fn filter_chip_marks_the_current_choice_and_is_touch_sized() {
        let on = filter_chip("Active", "/tasks", true).into_string();
        let off = filter_chip("Done", "/tasks?status=done", false).into_string();
        assert!(on.contains("aria-current=\"true\"") && !off.contains("aria-current"));
        assert!(on.contains("min-h-11"));
        assert!(chip("DF").into_string().contains(">DF<"));
    }
}
