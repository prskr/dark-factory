//! Size limits of stored diffs (design D3 of `transcript-edit-diff`).
//!
//! No diff algorithm: shared lines are found by comparing the start and the end of both texts, so
//! the sandbox runtime stays small (`docs/architecture.md`, rule 5).

use agent_client_protocol::v1::schema::Diff as AcpDiff;
use df_proto::transcript::v1::Diff;

use super::{MAX_RAW_IO_BYTES, truncate_utf8};

/// Text that the diffs of one event keep together (1 MiB).
pub const MAX_DIFF_EVENT_BYTES: usize = 1024 * 1024;

/// Shared lines kept next to a change when the runtime drops the rest.
const CONTEXT_LINES: usize = 3;

/// The text budget of the diffs of one event, spent in send order.
#[derive(Debug)]
pub struct EventDiffBudget {
    remaining: usize,
}

impl Default for EventDiffBudget {
    fn default() -> Self {
        Self {
            remaining: MAX_DIFF_EVENT_BYTES,
        }
    }
}

impl EventDiffBudget {
    /// Keeps `diff` while its texts fit into the remaining budget; otherwise it loses its text.
    pub fn admit(&mut self, diff: Diff) -> Diff {
        let size = diff.old_text.as_deref().map_or(0, str::len) + diff.new_text.len();
        if size <= self.remaining {
            self.remaining -= size;
            return diff;
        }
        // Once a diff is refused, every later one loses its text too, so the kept diffs are a
        // prefix in send order.
        self.remaining = 0;
        without_text(diff.path)
    }
}

/// Applies the per-text limit of 64 KiB to one diff.
pub fn limit_diff(diff: &AcpDiff) -> Diff {
    let path = diff.path.to_string_lossy().into_owned();
    let new = diff.new_text.as_str();
    let fits = |text: &str| text.len() <= MAX_RAW_IO_BYTES;

    let Some(old) = diff.old_text.as_deref() else {
        if fits(new) {
            return diff_of(path, None, new.to_owned(), false);
        }
        return diff_of(path, None, cut_at_line_end(new).to_owned(), true);
    };
    if fits(old) && fits(new) {
        return diff_of(path, Some(old.to_owned()), new.to_owned(), false);
    }

    let (old, new) = drop_shared_lines(old, new);
    if fits(old) && fits(new) {
        return diff_of(path, Some(old.to_owned()), new.to_owned(), true);
    }
    without_text(path)
}

fn diff_of(path: String, old_text: Option<String>, new_text: String, truncated: bool) -> Diff {
    Diff {
        path,
        old_text,
        new_text,
        truncated,
    }
}

/// The old text is present but empty, so the diff does not read as a new file.
fn without_text(path: String) -> Diff {
    diff_of(path, Some(String::new()), String::new(), true)
}

/// The longest start of `text` within the limit that ends at a line end (the plain character
/// boundary cut if the start holds no line end).
fn cut_at_line_end(text: &str) -> &str {
    let (kept, _) = truncate_utf8(text, MAX_RAW_IO_BYTES);
    kept.rfind('\n')
        .and_then(|end| kept.get(..=end))
        .unwrap_or(kept)
}

/// Drops the leading and trailing lines both texts share, except `CONTEXT_LINES` next to the
/// change.
fn drop_shared_lines<'a>(old: &'a str, new: &'a str) -> (&'a str, &'a str) {
    let shared_start = old
        .split_inclusive('\n')
        .zip(new.split_inclusive('\n'))
        .take_while(|(a, b)| a == b)
        .count();
    let skip = shared_start.saturating_sub(CONTEXT_LINES);
    let (old, new) = (skip_lines(old, skip), skip_lines(new, skip));

    // Only the lines after the shared start: the two ends must not overlap.
    let (old_rest, new_rest) = (
        skip_lines(old, shared_start - skip),
        skip_lines(new, shared_start - skip),
    );
    let shared_end = old_rest
        .split_inclusive('\n')
        .rev()
        .zip(new_rest.split_inclusive('\n').rev())
        .take_while(|(a, b)| a == b)
        .count();
    let drop_end = shared_end.saturating_sub(CONTEXT_LINES);
    (
        skip_last_lines(old, drop_end),
        skip_last_lines(new, drop_end),
    )
}

/// `text` without its first `count` lines.
fn skip_lines(text: &str, count: usize) -> &str {
    let offset: usize = text.split_inclusive('\n').take(count).map(str::len).sum();
    text.get(offset..).unwrap_or_default()
}

/// `text` without its last `count` lines.
fn skip_last_lines(text: &str, count: usize) -> &str {
    let offset: usize = text
        .split_inclusive('\n')
        .rev()
        .take(count)
        .map(str::len)
        .sum();
    text.get(..text.len().saturating_sub(offset))
        .unwrap_or_default()
}
