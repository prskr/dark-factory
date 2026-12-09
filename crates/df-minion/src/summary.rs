//! The input of the `continuation-summary` job (factory-minion design D5, D13): the task and the
//! already folded transcript entries, the oldest dropped first when they do not fit.

use crate::jobs::JobKind;

/// The user text of the summary job: title and description of the task, then as many of the
/// newest `entries` as fit into the input cap of the job, in their original order.
pub(crate) fn input(title: &str, description: &str, entries: &[String]) -> String {
    let head = format!("Task: {title}\n\nDescription:\n{description}\n\nTranscript:\n");
    let mut budget = JobKind::ContinuationSummary
        .input_cap()
        .saturating_sub(head.len());
    let mut kept = Vec::new();
    for entry in entries.iter().rev() {
        // Each entry is followed by a line break.
        let Some(left) = budget.checked_sub(entry.len() + 1) else {
            break;
        };
        budget = left;
        kept.push(entry.as_str());
    }
    kept.reverse();
    let mut text = head;
    for entry in kept {
        text.push_str(entry);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests;
