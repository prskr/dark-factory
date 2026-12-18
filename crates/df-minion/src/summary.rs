//! The input of the `continuation-summary` job (factory-minion design D5, D13): the task, an
//! optional previous summary and the already folded transcript entries, the oldest dropped first
//! when they do not fit.

use crate::jobs::JobKind;

/// The task description in the job input, like the task header of the mechanical summary
/// (4 KiB): a description has no size limit, and the input must keep room for the previous
/// summary (at most 64 KiB) and the entries.
const DESCRIPTION_MAX_BYTES: usize = 4 * 1024;
/// The task title in the job input.
const TITLE_MAX_BYTES: usize = 1024;

/// `text` cut to `max` bytes on a character boundary.
fn cut_to(text: &str, max: usize) -> &str {
    let end = (0..=max.min(text.len()))
        .rev()
        .find(|end| text.is_char_boundary(*end))
        .unwrap_or(0);
    text.get(..end).unwrap_or_default()
}

fn head(title: &str, description: &str, previous: Option<&str>) -> String {
    let (title, description) = (
        cut_to(title, TITLE_MAX_BYTES),
        cut_to(description, DESCRIPTION_MAX_BYTES),
    );
    let task = format!("Task: {title}\n\nDescription:\n{description}\n\n");
    match previous {
        Some(previous) => {
            format!("{task}Previous summary:\n{previous}\n\nNew transcript entries:\n")
        }
        None => format!("{task}Transcript:\n"),
    }
}

/// The bytes the entries of the summary job may take together, a line break after each included:
/// the input cap minus the task and the `previous` summary. A caller that packs entries by this
/// budget loses none to the cut of [`input`].
pub fn entry_budget(title: &str, description: &str, previous: Option<&str>) -> usize {
    JobKind::ContinuationSummary
        .input_cap()
        .saturating_sub(head(title, description, previous).len())
}

/// The user text of the summary job: title and description of the task, the `previous` summary
/// (never cut), then as many of the newest `entries` as fit into the input cap of the job, in their
/// original order.
pub(crate) fn input(
    title: &str,
    description: &str,
    previous: Option<&str>,
    entries: &[String],
) -> String {
    let head = head(title, description, previous);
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
