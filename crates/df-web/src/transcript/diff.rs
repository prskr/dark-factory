//! The line diff of a tool call's file changes (design D4 of `transcript-edit-diff`): from the
//! stored old and new text to the hunks the diff block shows.

use std::ffi::OsStr;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use imara_diff::sources::lines;
use imara_diff::{Algorithm, Diff, InternedInput};
use maud::{Markup, html};

use crate::components::transcript::{DiffBlock, DiffLine, DiffNote, DiffRow, LineKind};
use crate::emphasis::{ByteRanges, Emphasis};
use crate::highlight;
use crate::markdown;
use crate::render_timing as timing;

/// Unchanged lines shown around a change.
const CONTEXT_LINES: usize = 3;

/// One stored diff.
pub(super) struct Part<'a> {
    pub path: &'a str,
    pub old: Option<&'a str>,
    pub new: &'a str,
    pub truncated: bool,
}

impl Part<'_> {
    /// The runtime kept no text of the change.
    fn too_large(&self) -> bool {
        self.truncated && self.old.is_none_or(str::is_empty) && self.new.is_empty()
    }
}

/// The block of consecutive stored diffs of one path (`parts` all have the path of the first):
/// their hunks follow each other, separated by a gap row without a count (the distance between
/// diffs is unknown), and their counts add up.
pub(super) fn diff_block(parts: &[Part<'_>]) -> DiffBlock {
    diff_block_with_limit(parts, highlight::TIME_LIMIT)
}

/// Like [`diff_block`] with the time limit of one stored diff set by the caller. Both sides of
/// one diff share one budget (D4: they are one text); a test sets a small limit to exercise the
/// stop.
fn diff_block_with_limit(parts: &[Part<'_>], limit: Duration) -> DiffBlock {
    let mut rows: Vec<DiffRow> = Vec::new();
    let (mut added, mut removed) = (0, 0);
    for part in parts {
        let (part_rows, part_added, part_removed) = part_rows(part, limit);
        if !rows.is_empty() && !part_rows.is_empty() {
            rows.push(DiffRow::Gap(None));
        }
        rows.extend(part_rows);
        added += part_added;
        removed += part_removed;
    }
    let note = if parts.iter().any(Part::too_large) {
        Some(if rows.is_empty() {
            DiffNote::TooLarge
        } else {
            DiffNote::PartTooLarge
        })
    } else if parts.iter().any(|part| part.truncated) {
        Some(DiffNote::Shortened)
    } else {
        None
    };
    DiffBlock {
        path: parts
            .first()
            .map_or_else(String::new, |p| p.path.to_owned()),
        new_file: parts.first().is_some_and(|p| p.old.is_none()),
        added,
        removed,
        rows,
        note,
    }
}

/// The text of one side, split into lines, with the highlighted HTML of each line if the
/// extension is known, and the emphasised words of each line.
struct Side<'a> {
    lines: Vec<&'a str>,
    emphasis: Emphasis,
    html: Option<Vec<Markup>>,
}

impl<'a> Side<'a> {
    fn new(
        extension: &str,
        text: &'a str,
        lines: Vec<&'a str>,
        emphasis: Emphasis,
        budget: &highlight::Budget,
    ) -> Self {
        Self {
            html: markdown::highlight_lines(extension, text, Some(&emphasis), budget),
            lines,
            emphasis,
        }
    }

    fn row(&self, index: usize, kind: LineKind) -> DiffRow {
        let text = self
            .lines
            .get(index)
            .map_or("", |line| line.trim_end_matches(['\n', '\r']));
        let html = self
            .html
            .as_ref()
            .and_then(|html| html.get(index))
            .cloned()
            .unwrap_or_else(|| self.plain_html(index, text));
        DiffRow::Line(DiffLine {
            kind,
            text: text.to_owned(),
            html,
        })
    }

    /// The line escaped as it is, with its emphasised words wrapped.
    fn plain_html(&self, index: usize, text: &str) -> Markup {
        let class = self.emphasis.class;
        html! {
            @for (part, emphasised) in self.emphasis.segments(index, text.len()) {
                // The emphasis ranges come from the tokens of this very text: a part off the text
                // would be a bug here, and shows as a missing part, not a panic.
                @let part = text.get(part).unwrap_or_default();
                @if emphasised { span class=(class) { (part) } } @else { (part) }
            }
        }
    }

    fn rows(&self, range: Range<usize>, kind: LineKind) -> impl Iterator<Item = DiffRow> {
        range.map(move |index| self.row(index, kind))
    }
}

/// The rows of one stored diff and its counts of added and removed lines. Both sides highlight
/// within one time budget (D4: both sides of one diff are one text).
fn part_rows(part: &Part<'_>, limit: Duration) -> (Vec<DiffRow>, usize, usize) {
    if part.too_large() {
        return (Vec::new(), 0, 0);
    }
    let extension = Path::new(part.path)
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    let budget = highlight::Budget::new(limit);
    let old_text = part.old.unwrap_or_default();
    let (old_lines, new_lines): (Vec<&str>, Vec<&str>) =
        (lines(old_text).collect(), lines(part.new).collect());

    let diff = {
        let _phase = timing::track(timing::Phase::DiffLine);
        let input = InternedInput::new(old_text, part.new);
        let mut diff = Diff::compute(Algorithm::Histogram, &input);
        diff.postprocess_lines(&input);
        diff
    };

    let (removed_words, added_words) = {
        let _phase = timing::track(timing::Phase::DiffWord);
        paired_words(&diff, &old_lines, &new_lines)
    };
    let old = Side::new(extension, old_text, old_lines, removed_words, &budget);
    let new = Side::new(extension, part.new, new_lines, added_words, &budget);

    let mut rows = Vec::new();
    let (mut added, mut removed) = (0, 0);
    // The first line of the new text that no hunk has handled yet.
    let mut handled = 0;
    for (index, hunk) in diff.hunks().enumerate() {
        let before = hunk.before.start as usize..hunk.before.end as usize;
        let after = hunk.after.start as usize..hunk.after.end as usize;
        let unchanged = after.start - handled;
        if index == 0 {
            rows.extend(new.rows(
                after.start.saturating_sub(CONTEXT_LINES)..after.start,
                LineKind::Context,
            ));
        } else if unchanged <= 2 * CONTEXT_LINES {
            rows.extend(new.rows(handled..after.start, LineKind::Context));
        } else {
            rows.extend(new.rows(handled..handled + CONTEXT_LINES, LineKind::Context));
            rows.push(DiffRow::Gap(Some(unchanged - 2 * CONTEXT_LINES)));
            rows.extend(new.rows(after.start - CONTEXT_LINES..after.start, LineKind::Context));
        }
        removed += before.len();
        added += after.len();
        rows.extend(old.rows(before, LineKind::Removed));
        rows.extend(new.rows(after.clone(), LineKind::Added));
        handled = after.end;
    }
    if !rows.is_empty() {
        let end = (handled + CONTEXT_LINES).min(new.lines.len());
        rows.extend(new.rows(handled..end, LineKind::Context));
    }
    (rows, added, removed)
}

/// The changed words of every line of the old and the new text (the removed and the added
/// emphasis): in each hunk, the n-th removed line is paired with the n-th added line (design D7).
fn paired_words(diff: &Diff, old_lines: &[&str], new_lines: &[&str]) -> (Emphasis, Emphasis) {
    let mut old_words = vec![ByteRanges::new(); old_lines.len()];
    let mut new_words = vec![ByteRanges::new(); new_lines.len()];
    for hunk in diff.hunks() {
        let (before, after) = (hunk.before.start as usize, hunk.after.start as usize);
        let removed = old_lines.iter().skip(before).take(hunk.before.len());
        let added = new_lines.iter().skip(after).take(hunk.after.len());
        for (n, (old, new)) in removed.zip(added).enumerate() {
            let pair = word_ranges(
                old.trim_end_matches(['\n', '\r']),
                new.trim_end_matches(['\n', '\r']),
            );
            if let (Some((old_ranges, new_ranges)), Some(old_slot), Some(new_slot)) = (
                pair,
                old_words.get_mut(before + n),
                new_words.get_mut(after + n),
            ) {
                *old_slot = old_ranges;
                *new_slot = new_ranges;
            }
        }
    }
    (
        Emphasis {
            class: "diff-del-word",
            lines: old_words,
        },
        Emphasis {
            class: "diff-add-word",
            lines: new_words,
        },
    )
}

/// The byte ranges of the words that differ between two lines of a pair, or `None` if they share
/// less than half of their text (leading indentation not counted).
fn word_ranges(old: &str, new: &str) -> Option<(ByteRanges, ByteRanges)> {
    let (old_start, new_start) = (
        old.len() - old.trim_start().len(),
        new.len() - new.trim_start().len(),
    );
    let (old_tokens, new_tokens) = (tokens(&old[old_start..]), tokens(&new[new_start..]));
    let mut input = InternedInput::default();
    input.update_before(old_tokens.iter().map(|t| &old[old_start..][t.clone()]));
    input.update_after(new_tokens.iter().map(|t| &new[new_start..][t.clone()]));
    let diff = Diff::compute(Algorithm::Histogram, &input);

    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for hunk in diff.hunks() {
        push_range(&mut removed, &old_tokens, &hunk.before, old_start);
        push_range(&mut added, &new_tokens, &hunk.after, new_start);
    }
    let shared = |ranges: &[Range<usize>], len: usize, start: usize| {
        let changed: usize = ranges.iter().map(ExactSizeIterator::len).sum();
        (len - start - changed) * 2 >= len - start
    };
    (shared(&removed, old.len(), old_start) && shared(&added, new.len(), new_start))
        .then_some((removed, added))
}

/// The bytes of the tokens `tokens[span]` as one range, shifted by `offset`; nothing for an
/// empty span.
fn push_range(out: &mut ByteRanges, tokens: &[Range<usize>], span: &Range<u32>, offset: usize) {
    if let Some(range) = tokens
        .get(span.start as usize..span.end as usize)
        .and_then(|t| Some(t.first()?.start..t.last()?.end))
    {
        out.push(range.start + offset..range.end + offset);
    }
}

/// The words of a line: a run of letters, digits and `_`, a run of whitespace, or one other
/// character, as byte ranges.
fn tokens(text: &str) -> ByteRanges {
    let mut tokens = ByteRanges::new();
    let mut previous = CharClass::Other;
    for (start, c) in text.char_indices() {
        let class = CharClass::of(c);
        let end = start + c.len_utf8();
        match tokens.last_mut() {
            Some(last) if class != CharClass::Other && class == previous => last.end = end,
            _ => tokens.push(start..end),
        }
        previous = class;
    }
    tokens
}

/// What a character is to the tokenizer: runs of words and of whitespace stay together, any
/// other character is a token of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Other,
}

impl CharClass {
    fn of(c: char) -> Self {
        if c.is_alphanumeric() || c == '_' {
            Self::Word
        } else if c.is_whitespace() {
            Self::Whitespace
        } else {
            Self::Other
        }
    }
}

#[cfg(test)]
mod render_tests;
#[cfg(test)]
mod tests;
