//! Task retention (change `task-retention`, design D3): the effective period of a project and
//! the due date of a closed task, with the 7-day grace after turning retention on or shortening
//! a period.

use jiff::{SignedDuration, Timestamp};

/// The grace after a change that turns retention on or shortens a period: no task is deleted
/// earlier, so the deletion date can be shown for 7 days first.
pub const GRACE: SignedDuration = SignedDuration::from_hours(24 * 7);

/// The window before the due date in which a task shows its deletion date and the project
/// settings list the tree (spec "Deletion preview"): 7 days, as long as [`GRACE`].
pub const DUE_SOON_WINDOW: SignedDuration = GRACE;

/// The effective retention period of a project in days: its own `task_retention_days`
/// (`None` = the instance default, `Some(0)` = never), else the instance period (`0` = off).
/// `None` means retention never deletes the project's tasks.
pub fn effective_period_days(project_days: Option<u32>, instance_days: u32) -> Option<u32> {
    match project_days {
        None => (instance_days != 0).then_some(instance_days),
        Some(0) => None,
        Some(days) => Some(days),
    }
}

/// Whether a change of the effective period from `before` to `after` starts the grace: it turns
/// retention on or shortens the period. A change that only lengthens the period or turns
/// retention off stores the new value without touching the changed-at time. The comparison is
/// over the effective periods, so switching the source (a project moving to the instance
/// default) starts the grace exactly when the inherited period is shorter.
pub fn change_starts_grace(before: Option<u32>, after: Option<u32>) -> bool {
    match (before, after) {
        (None, Some(_)) => true,
        (Some(before), Some(after)) => after < before,
        _ => false,
    }
}

/// The due date of a task closed at `closed_at`: the closed time plus the effective period,
/// but never earlier than the grace of a change (`instance_changed_at` / `project_changed_at`
/// plus [`GRACE`]). Both changed-at times apply whichever source is effective, so a later
/// switch of the source cannot skip a grace that already started. `None` without an effective
/// period: retention never deletes the task.
pub fn due_date(
    closed_at: Timestamp,
    period_days: Option<u32>,
    instance_changed_at: Option<Timestamp>,
    project_changed_at: Option<Timestamp>,
) -> Option<Timestamp> {
    let days = period_days?;
    let due = closed_at + SignedDuration::from_hours(24 * i64::from(days));
    Some(
        [instance_changed_at, project_changed_at]
            .into_iter()
            .flatten()
            .fold(due, |due, changed_at| due.max(changed_at + GRACE)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` days after the epoch.
    fn days(n: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH + SignedDuration::from_hours(24 * n)
    }

    // Scenario "Off by default" and "Project override" (`task-retention`, "Retention period").
    #[test]
    fn the_instance_period_applies_unless_a_project_overrides_it() {
        assert_eq!(effective_period_days(None, 180), Some(180));
        // Off by default: no task is deleted automatically.
        assert_eq!(effective_period_days(None, 0), None);
    }

    #[test]
    fn a_project_period_overrides_the_instance_period() {
        assert_eq!(effective_period_days(Some(30), 180), Some(30));
    }

    // Scenario "Project never".
    #[test]
    fn a_project_can_opt_out_with_never() {
        assert_eq!(effective_period_days(Some(0), 180), None);
        assert_eq!(effective_period_days(Some(0), 0), None);
        // Without an effective period there is no due date, whatever the changed-at times say.
        assert_eq!(due_date(days(0), None, Some(days(400)), None), None);
    }

    // Scenario "Retention turned on" (`task-retention`, "Grace after a period change"): a task
    // closed 400 days ago under a period of 180 days is not due at once, but 7 days after the
    // change.
    #[test]
    fn turning_retention_on_starts_the_grace() {
        assert!(change_starts_grace(None, Some(180)));
        let changed_at = days(400);
        let due = due_date(days(0), Some(180), Some(changed_at), None).unwrap();
        assert_eq!(due, changed_at + GRACE);
    }

    // Scenario "Project period shortened": closed 60 days ago, period 180 -> 30: due 7 days
    // after the change, not at once (closed + 30 days is already past).
    #[test]
    fn shortening_a_period_starts_the_grace() {
        assert!(change_starts_grace(Some(180), Some(30)));
        let changed_at = days(60);
        let due = due_date(days(0), Some(30), None, Some(changed_at)).unwrap();
        assert_eq!(due, changed_at + GRACE);
    }

    // Scenario "Period made longer": closed 100 days ago, period 30 -> 90: due at once, with no
    // added grace. Turning retention off starts no grace either.
    #[test]
    fn lengthening_a_period_or_turning_it_off_starts_no_grace() {
        assert!(!change_starts_grace(Some(30), Some(90)));
        assert!(!change_starts_grace(Some(30), None));
        assert!(!change_starts_grace(None, None));
        let due = due_date(days(0), Some(90), None, None).unwrap();
        assert_eq!(due, days(90));
    }

    // Scenario "Project switches to the instance default" from "never": the instance period is
    // 30 days, the task closed 60 days ago: due 7 days after the project change.
    #[test]
    fn a_project_switching_from_never_to_the_instance_default_starts_the_grace() {
        let before = effective_period_days(Some(0), 30);
        let after = effective_period_days(None, 30);
        assert_eq!((before, after), (None, Some(30)));
        assert!(change_starts_grace(before, after));
        let changed_at = days(60);
        let due = due_date(days(0), Some(30), None, Some(changed_at)).unwrap();
        assert_eq!(due, changed_at + GRACE);
    }

    // Scenario "Project switches to the instance default" from its own period, with a shorter
    // instance period: 180 -> 30 shortens the effective period, so the grace starts at the
    // project change.
    #[test]
    fn a_project_switching_to_a_shorter_instance_default_starts_the_grace() {
        let before = effective_period_days(Some(180), 30);
        let after = effective_period_days(None, 30);
        assert_eq!((before, after), (Some(180), Some(30)));
        assert!(change_starts_grace(before, after));
        let changed_at = days(60);
        let due = due_date(days(0), Some(30), None, Some(changed_at)).unwrap();
        assert_eq!(due, changed_at + GRACE);
    }

    // Design D3: both changed-at times apply whichever source is effective, so a later switch of
    // the source cannot skip a grace that already started. A project with its own period is
    // still held by the grace of the instance change.
    #[test]
    fn the_grace_of_the_instance_applies_to_a_project_with_its_own_period() {
        let changed_at = days(40);
        let due = due_date(days(0), Some(30), Some(changed_at), None).unwrap();
        assert_eq!(due, changed_at + GRACE);
        // And the later of the two graces wins.
        let later = days(50);
        let due = due_date(days(0), Some(30), Some(changed_at), Some(later)).unwrap();
        assert_eq!(due, later + GRACE);
    }

    // Without any grace the due date is the closed time plus the period.
    #[test]
    fn without_a_change_the_due_date_is_the_closed_time_plus_the_period() {
        let due = due_date(days(0), Some(30), None, None).unwrap();
        assert_eq!(due, days(30));
    }
}
