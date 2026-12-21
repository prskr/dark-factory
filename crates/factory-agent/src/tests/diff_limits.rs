//! Size limits of stored diffs (design D3 of `transcript-edit-diff`).

use std::fmt::Write as _;

use agent_client_protocol::v1::schema::{
    Diff as AcpDiff, ToolCall as AcpToolCall, ToolCallContent as AcpToolCallContent, ToolCallId,
    ToolCallUpdate as AcpToolCallUpdate, ToolCallUpdateFields,
};
use df_proto::transcript::v1::{
    Diff, event::Kind as EventKind, tool_call_content::Kind as ContentKind,
};

use crate::transcript::MAX_RAW_IO_BYTES;
use crate::transcript::TranscriptTranslator;
use crate::transcript::diff_limits::{EventDiffBudget, MAX_DIFF_EVENT_BYTES, limit_diff};

/// `count` numbered lines (`line 0000\n`, ...), 10 bytes each.
fn lines(count: usize) -> String {
    (0..count).fold(String::new(), |mut text, i| {
        writeln!(text, "line {i:04}").expect("writing to a String cannot fail");
        text
    })
}

fn acp_diff(path: &str, old: Option<&str>, new: &str) -> AcpDiff {
    AcpDiff::new(path, new).old_text(old.map(str::to_owned))
}

fn diffs_of_call(content: Vec<AcpDiff>) -> (Vec<Diff>, bool) {
    let mut call = AcpToolCall::new(ToolCallId::new("c"), "Edit");
    call.content = content.into_iter().map(AcpToolCallContent::Diff).collect();
    let Some(EventKind::ToolCall(tc)) = TranscriptTranslator::new("t", &[])
        .translate_tool_call(&call)
        .kind
    else {
        panic!("tool call expected");
    };
    let diffs = tc
        .content
        .into_iter()
        .map(|c| match c.kind {
            Some(ContentKind::Diff(d)) => d,
            other => panic!("diff expected, got {other:?}"),
        })
        .collect();
    (diffs, tc.truncated)
}

/// One diff through the whole tool call translation: the stored diff and the call's `truncated`.
fn translated(diff: AcpDiff) -> (Diff, bool) {
    let (mut diffs, call_truncated) = diffs_of_call(vec![diff]);
    (diffs.remove(0), call_truncated)
}

#[test]
fn a_diff_that_fits_is_kept_unchanged() {
    let diff = limit_diff(&acp_diff("src/lib.rs", Some("a\nb"), "a\nc"));
    assert_eq!(diff.path, "src/lib.rs");
    assert_eq!(diff.old_text.as_deref(), Some("a\nb"));
    assert_eq!(diff.new_text, "a\nc");
    assert!(!diff.truncated);
}

#[test]
fn one_line_changed_in_a_large_file_keeps_three_shared_lines_around_it() {
    // 200 KiB: 20 480 lines of 10 bytes; line 10 000 changes.
    let old = lines(20_480);
    let new = old.replacen("line 10000\n", "CHANGED 10\n", 1);
    assert!(old.len() > MAX_RAW_IO_BYTES);

    let (diff, call_truncated) = translated(acp_diff("big.txt", Some(&old), &new));

    assert!(diff.truncated && call_truncated);
    assert_eq!(
        diff.old_text.as_deref(),
        Some("line 9997\nline 9998\nline 9999\nline 10000\nline 10001\nline 10002\nline 10003\n")
    );
    assert_eq!(
        diff.new_text,
        "line 9997\nline 9998\nline 9999\nCHANGED 10\nline 10001\nline 10002\nline 10003\n"
    );
}

#[test]
fn a_large_file_with_every_line_rewritten_keeps_the_path_and_no_text() {
    let old = lines(20_480);
    let new = old.replace("line", "LINE");

    let (diff, call_truncated) = translated(acp_diff("big.txt", Some(&old), &new));

    assert!(call_truncated);
    assert_eq!(diff.path, "big.txt");
    assert_eq!(
        diff.old_text.as_deref(),
        Some(""),
        "present: not a new file"
    );
    assert_eq!(diff.new_text, "");
    assert!(diff.truncated);
}

#[test]
fn a_large_new_file_is_cut_at_a_line_end() {
    let new = lines(20_480);

    let (diff, call_truncated) = translated(acp_diff("big.txt", None, &new));

    assert!(call_truncated);
    assert_eq!(diff.old_text, None);
    assert!(diff.new_text.len() <= MAX_RAW_IO_BYTES);
    assert!(diff.new_text.ends_with('\n'));
    assert!(new.starts_with(&diff.new_text));
    assert!(diff.truncated);
}

#[test]
fn a_new_file_is_not_cut_inside_a_multi_byte_character() {
    // One line without a line end: the cut falls inside the 3-byte "€" characters.
    let new = "€".repeat(30_000);

    let diff = limit_diff(&acp_diff("big.txt", None, &new));

    assert!(diff.new_text.len() <= MAX_RAW_IO_BYTES);
    assert!(diff.new_text.chars().all(|c| c == '€'));
    assert!(diff.truncated);
}

#[test]
fn twenty_diffs_of_sixty_kib_keep_text_while_they_fit_into_one_mib() {
    let text = "x".repeat(60 * 1024);
    let diffs: Vec<_> = (0..20)
        .map(|i| acp_diff(&format!("f{i}.txt"), Some(&text), &format!("{text}y")))
        .collect();

    let (stored, call_truncated) = diffs_of_call(diffs);

    assert_eq!(stored.len(), 20);
    let kept = stored.iter().take_while(|d| !d.new_text.is_empty()).count();
    assert_eq!(kept, MAX_DIFF_EVENT_BYTES / (2 * 60 * 1024 + 1));
    for (i, d) in stored.iter().enumerate() {
        assert_eq!(d.path, format!("f{i}.txt"), "send order");
        assert_eq!(d.truncated, i >= kept);
        if i >= kept {
            assert_eq!(d.old_text.as_deref(), Some(""));
            assert_eq!(d.new_text, "");
        }
    }
    assert!(call_truncated);
}

#[test]
fn the_budget_counts_the_diffs_of_one_update() {
    let text = "x".repeat(60 * 1024);
    let content: Vec<_> = (0..20)
        .map(|i| {
            AcpToolCallContent::Diff(acp_diff(
                &format!("f{i}.txt"),
                Some(&text),
                &format!("{text}y"),
            ))
        })
        .collect();
    let update = AcpToolCallUpdate::new(
        ToolCallId::new("c"),
        ToolCallUpdateFields::new().content(content),
    );

    let Some(EventKind::ToolCallUpdate(u)) = TranscriptTranslator::new("t", &[])
        .translate_tool_call_update(&update)
        .kind
    else {
        panic!("update expected");
    };

    assert_eq!(u.truncated, Some(true));
    let items = u.content.expect("content").items;
    let empty = items
        .iter()
        .filter(|c| matches!(&c.kind, Some(ContentKind::Diff(d)) if d.new_text.is_empty()))
        .count();
    assert_eq!(empty, 12);
}

#[test]
fn every_diff_after_the_first_refused_one_loses_its_text_even_a_small_one() {
    let mut budget = EventDiffBudget::default();
    let big = "x".repeat(MAX_RAW_IO_BYTES);
    for _ in 0..7 {
        budget.admit(limit_diff(&acp_diff("a", Some(&big), &big)));
    }
    // 100 KiB of the last 128 KiB: 28 KiB remain, so a full-size diff is refused.
    let medium = "y".repeat(50 * 1024);
    assert!(
        !budget
            .admit(limit_diff(&acp_diff("m", Some(&medium), &medium)))
            .truncated
    );
    let refused = budget.admit(limit_diff(&acp_diff("b", Some(&big), &big)));
    assert_eq!(refused.new_text, "");
    let small = budget.admit(limit_diff(&acp_diff("c", Some("1"), "2")));
    assert_eq!(small.path, "c");
    assert_eq!(small.new_text, "");
    assert_eq!(small.old_text.as_deref(), Some(""));
    assert!(small.truncated);
}

#[test]
fn a_diff_over_the_remaining_budget_loses_its_text() {
    let mut budget = EventDiffBudget::default();
    let big = "x".repeat(MAX_RAW_IO_BYTES);
    // 8 diffs of 128 KiB fill the 1 MiB exactly.
    for _ in 0..8 {
        let d = budget.admit(limit_diff(&acp_diff("a", Some(&big), &big)));
        assert!(!d.truncated);
    }
    let d = budget.admit(limit_diff(&acp_diff("a", Some("1"), "2")));
    assert!(d.truncated);
    assert_eq!(d.new_text, "");
}
