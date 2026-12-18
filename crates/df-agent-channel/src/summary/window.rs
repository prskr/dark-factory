//! The recent window of the continuation summary: which items belong to it and how the output of
//! a tool call is shown (design D2).

use std::collections::HashMap;

use df_core::RunId;
use df_db::transcript::ToolOutput;
use df_proto::transcript::v1::{Diff, content_block, tool_call_content};

use super::fit::Slot;
use super::input;

/// The first bytes of an output that are kept.
const OUTPUT_HEAD_BYTES: usize = 512;
/// The last bytes of an output that are kept.
const OUTPUT_TAIL_BYTES: usize = 1536;
/// The outputs of the whole window together.
pub(super) const WINDOW_OUTPUT_MAX_BYTES: usize = 24 * 1024;
/// How many `(run, turn)` groups, counted from the end, form the window.
const WINDOW_TURNS: usize = 2;

/// The number of the `(run, turn)` group of each item of `turns` (oldest first), counted from 0.
/// An item without a turn id belongs to the turn before it.
pub(super) fn turn_groups(turns: &[(RunId, &str)]) -> Vec<usize> {
    let mut group = 0usize;
    let mut current: Option<(RunId, &str)> = None;
    turns
        .iter()
        .map(|&(run, turn)| {
            if !turn.is_empty() && current != Some((run, turn)) {
                group += usize::from(current.is_some());
                current = Some((run, turn));
            }
            group
        })
        .collect()
}

/// Per item whether it belongs to the recent window: the last [`WINDOW_TURNS`] [`turn_groups`].
pub(super) fn recent_flags(turns: &[(RunId, &str)]) -> Vec<bool> {
    let groups = turn_groups(turns);
    let last = groups.last().copied().unwrap_or(0);
    groups.iter().map(|g| g + WINDOW_TURNS > last).collect()
}

/// The output of a call as the summary shows it, before indentation: the text blocks of its
/// content, cut to head and tail, then one line per diff; without both the raw output. `None`
/// when the call has no output.
pub(super) fn output_text(output: &ToolOutput) -> Option<String> {
    let mut texts = Vec::new();
    let mut diffs = Vec::new();
    for part in &output.content {
        match &part.kind {
            Some(tool_call_content::Kind::Content(block)) => {
                if let Some(content_block::Kind::Text(text)) = &block.kind {
                    texts.push(text.text.as_str());
                }
            }
            Some(tool_call_content::Kind::Diff(diff)) => diffs.push(diff_line(diff)),
            None => {}
        }
    }
    let text = if texts.is_empty() && diffs.is_empty() {
        output.raw.clone()
    } else {
        texts.join("\n")
    };
    let text = text.trim();
    let shown = (!text.is_empty()).then(|| cut_output(text));
    let lines: Vec<String> = shown.into_iter().chain(diffs).collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The first [`OUTPUT_HEAD_BYTES`] and the last [`OUTPUT_TAIL_BYTES`] of `text`, with a marker
/// that counts the bytes between.
fn cut_output(text: &str) -> String {
    super::cut_middle(text, OUTPUT_HEAD_BYTES, OUTPUT_TAIL_BYTES)
}

/// `diff <path> (+a -b lines)`; never the text of the diff.
fn diff_line(diff: &Diff) -> String {
    let path = input::relative(&diff.path);
    let both_empty = diff.new_text.is_empty() && diff.old_text.as_deref().is_none_or(str::is_empty);
    let detail = match (&diff.old_text, diff.truncated) {
        (_, true) if both_empty => "too large".to_owned(),
        (_, true) => "shortened".to_owned(),
        (None, false) => format!("new, +{} lines", changed_lines("", &diff.new_text).0),
        (Some(old), false) => {
            let (added, removed) = changed_lines(old, &diff.new_text);
            format!("+{added} -{removed} lines")
        }
    };
    format!("diff {path} ({detail})")
}

/// Lines of `new` without a counterpart in `old` and the reverse, matched as multisets.
fn changed_lines(old: &str, new: &str) -> (usize, usize) {
    let mut balance: HashMap<&str, isize> = HashMap::new();
    for line in new.lines() {
        *balance.entry(line).or_default() += 1;
    }
    for line in old.lines() {
        *balance.entry(line).or_default() -= 1;
    }
    let added = balance.values().filter(|n| **n > 0).sum::<isize>();
    let removed = -balance.values().filter(|n| **n < 0).sum::<isize>();
    (added.unsigned_abs(), removed.unsigned_abs())
}

/// Removes the outputs of the oldest slots until the outputs together fit
/// [`WINDOW_OUTPUT_MAX_BYTES`]; the tool lines stay.
pub(super) fn limit_outputs(slots: &mut [Slot]) {
    let mut total: usize = slots
        .iter()
        .filter_map(|s| s.output.as_ref())
        .map(String::len)
        .sum();
    for slot in slots.iter_mut() {
        if total <= WINDOW_OUTPUT_MAX_BYTES {
            break;
        }
        if let Some(output) = slot.output.take() {
            total -= output.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use df_proto::transcript::v1::{ContentBlock, ToolCallContent};

    fn text(text: &str) -> ToolCallContent {
        ToolCallContent {
            kind: Some(tool_call_content::Kind::Content(ContentBlock::text(text))),
        }
    }

    fn diff(path: &str, old: Option<&str>, new: &str, truncated: bool) -> ToolCallContent {
        ToolCallContent {
            kind: Some(tool_call_content::Kind::Diff(Diff {
                path: path.into(),
                old_text: old.map(str::to_owned),
                new_text: new.into(),
                truncated,
            })),
        }
    }

    fn shown(content: Vec<ToolCallContent>, raw: &str) -> Option<String> {
        output_text(&ToolOutput {
            content,
            raw: raw.into(),
        })
    }

    #[test]
    fn the_window_is_the_last_two_run_and_turn_groups() {
        let (a, b) = (RunId::new(), RunId::new());
        let turns = [(a, "t1"), (a, "t1"), (a, "t2"), (b, "t1"), (b, "t1")];

        assert_eq!(
            recent_flags(&turns),
            [false, false, true, true, true],
            "turn t1 of the second run is a group of its own"
        );
    }

    #[test]
    fn an_item_without_a_turn_id_belongs_to_the_turn_before() {
        let run = RunId::new();
        let turns = [(run, "t1"), (run, "t2"), (run, ""), (run, "t3"), (run, "")];

        assert_eq!(recent_flags(&turns), [false, true, true, true, true]);
    }

    #[test]
    fn fewer_than_two_groups_are_all_in_the_window() {
        let run = RunId::new();

        assert_eq!(recent_flags(&[(run, "t1"), (run, "t1")]), [true, true]);
        assert!(recent_flags(&[]).is_empty());
    }

    #[test]
    fn a_short_output_is_shown_whole() {
        assert_eq!(shown(vec![text("ok")], "").as_deref(), Some("ok"));
    }

    #[test]
    fn a_long_output_keeps_its_first_512_and_last_1536_bytes_and_counts_the_cut() {
        let long = format!("{}{}error[E0425]", "a".repeat(5000), "b".repeat(5000));
        let total = long.len();

        let out = shown(vec![text(&long)], "").unwrap();

        let head = "a".repeat(512);
        let tail = &long[total - 1536..];
        assert_eq!(
            out,
            format!("{head}\n[… {} bytes cut …]\n{tail}", total - 512 - 1536)
        );
        assert!(out.ends_with("error[E0425]"));
    }

    #[test]
    fn the_cut_keeps_character_boundaries() {
        let long = "ä".repeat(3000);

        let out = shown(vec![text(&long)], "").unwrap();

        assert!(out.starts_with(&"ä".repeat(256)));
        assert!(out.ends_with(&"ä".repeat(768)));
    }

    #[test]
    fn the_raw_output_stands_in_when_the_content_is_empty() {
        assert_eq!(
            shown(vec![], r#"{"exit":1}"#).as_deref(),
            Some(r#"{"exit":1}"#)
        );
        assert_eq!(shown(vec![], ""), None);
    }

    #[test]
    fn a_diff_shows_its_path_and_line_counts_matched_as_multisets() {
        let old = "keep\nold\nsame\nsame\n";
        let new = "keep\nnew1\nnew2\nsame\nsame\nsame\n";

        let out = shown(
            vec![diff("/data/repo/src/a.rs", Some(old), new, false)],
            "{}",
        );

        assert_eq!(out.as_deref(), Some("diff src/a.rs (+3 -1 lines)"));
    }

    #[test]
    fn a_new_file_shows_its_line_count() {
        let out = shown(vec![diff("src/new.rs", None, "a\nb\n", false)], "");

        assert_eq!(out.as_deref(), Some("diff src/new.rs (new, +2 lines)"));
    }

    #[test]
    fn a_truncated_diff_is_shortened_without_counts_and_too_large_when_both_texts_are_empty() {
        let shortened = shown(vec![diff("a.rs", Some("x\n"), "y\n", true)], "");
        let too_large = shown(vec![diff("b.rs", Some(""), "", true)], "");

        assert_eq!(shortened.as_deref(), Some("diff a.rs (shortened)"));
        assert_eq!(too_large.as_deref(), Some("diff b.rs (too large)"));
    }

    #[test]
    fn the_outputs_of_the_oldest_calls_go_first_when_the_window_is_over_its_limit() {
        let mut slots: Vec<Slot> = (0..20)
            .map(|i| Slot::tool_with_output(&format!("call-{i}"), "x".repeat(2048)))
            .collect();

        limit_outputs(&mut slots);

        let kept: Vec<usize> = slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.output.is_some())
            .map(|(i, _)| i)
            .collect();
        assert_eq!(kept, (8..20).collect::<Vec<_>>());
    }
}
