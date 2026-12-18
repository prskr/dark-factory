//! The size cap of the continuation summary: the drop order (design D3) and the line that names
//! the dropped entries.

use super::{Entry, SEPARATOR, truncate_utf8};

/// An entry with what the drop order needs to know about it.
#[derive(Debug, Clone)]
pub(super) struct Slot {
    pub entry: Entry,
    /// The item is in the recent window.
    pub recent: bool,
    /// The cut output of a tool call, not indented yet.
    pub output: Option<String>,
}

#[cfg(test)]
impl Slot {
    pub(super) fn tool_with_output(title: &str, output: String) -> Self {
        Self {
            entry: Entry::Tool {
                title: title.into(),
                kind: None,
                input: None,
                status: None,
                interrupted: false,
            },
            recent: true,
            output: Some(output),
        }
    }
}

/// What [`fit`] kept.
pub(super) struct Fitted {
    pub entries: Vec<String>,
    /// Entries removed as a whole; outputs removed from a kept tool line do not count.
    pub dropped: usize,
}

struct Cell {
    line: String,
    /// Indented, with its leading line break; empty when there is none.
    output: String,
    user: bool,
    recent: bool,
    gone: bool,
}

impl Cell {
    fn new(slot: &Slot) -> Self {
        let output = slot.output.as_deref().unwrap_or_default().lines().fold(
            String::new(),
            |mut out, line| {
                out.push_str("\n  ");
                out.push_str(line);
                out
            },
        );
        Self {
            line: slot.entry.render(),
            output,
            user: slot.entry.is_user(),
            recent: slot.recent,
            gone: false,
        }
    }

    fn cost(&self) -> usize {
        if self.gone {
            0
        } else {
            self.line.len() + self.output.len() + SEPARATOR.len()
        }
    }
}

/// The order of the drops, each oldest first: tool lines and agent messages outside the window,
/// outputs inside it, user messages outside it, then entries inside it.
#[derive(Clone, Copy)]
enum Step {
    OldMessagesAndTools,
    WindowOutputs,
    OldUserMessages,
    WindowEntries,
}

const STEPS: [Step; 4] = [
    Step::OldMessagesAndTools,
    Step::WindowOutputs,
    Step::OldUserMessages,
    Step::WindowEntries,
];

/// Drops entries until the rest fits `budget` bytes (separators included). The newest entry is
/// never dropped, shortened if it alone exceeds the budget; its output may go.
pub(super) fn fit(slots: &[Slot], budget: usize) -> Fitted {
    let mut cells: Vec<Cell> = slots.iter().map(Cell::new).collect();
    let mut total: usize = cells.iter().map(Cell::cost).sum();
    let newest = cells.len().saturating_sub(1);
    let mut dropped = 0;
    for step in STEPS {
        for (i, cell) in cells.iter_mut().enumerate() {
            if total <= budget {
                break;
            }
            let before = cell.cost();
            match step {
                Step::WindowOutputs if cell.recent => cell.output.clear(),
                Step::OldMessagesAndTools if i != newest && !cell.recent && !cell.user => {
                    cell.gone = true;
                }
                Step::OldUserMessages if i != newest && !cell.recent && cell.user => {
                    cell.gone = true;
                }
                Step::WindowEntries if i != newest && cell.recent => cell.gone = true,
                _ => {}
            }
            total -= before - cell.cost();
            dropped += usize::from(cell.gone && before > 0);
        }
    }
    let mut entries: Vec<String> = cells
        .into_iter()
        .filter(|c| !c.gone)
        .map(|c| c.line + &c.output)
        .collect();
    if total > budget
        && let Some(last) = entries.pop()
    {
        entries.push(truncate_utf8(last, budget.saturating_sub(SEPARATOR.len())));
    }
    Fitted { entries, dropped }
}

/// The line after the task header that tells the agent where earlier messages are.
pub(super) fn dropped_line(dropped: usize, task_key: &str) -> String {
    format!(
        "[{dropped} older entries left out. The factory tool search_history finds earlier messages of the project; hits of this task carry the key {task_key}.]"
    )
}

/// The entries that fit `budget` bytes together with the dropped-entries line, which counts
/// against the budget and is `None` when nothing was dropped, and the number of dropped entries.
pub(super) fn fit_with_line(
    slots: &[Slot],
    budget: usize,
    task_key: &str,
) -> (Option<String>, Vec<String>, usize) {
    let mut reserve = 0;
    loop {
        let fitted = fit(slots, budget.saturating_sub(reserve));
        if fitted.dropped == 0 {
            return (None, fitted.entries, 0);
        }
        let line = dropped_line(fitted.dropped, task_key);
        let need = line.len() + SEPARATOR.len();
        if need <= reserve {
            return (Some(line), fitted.entries, fitted.dropped);
        }
        reserve = need;
    }
}
