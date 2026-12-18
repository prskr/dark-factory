use super::*;

#[test]
fn the_input_has_the_task_and_the_entries_in_order() {
    let entries = ["user: fix it".to_owned(), "agent: done".to_owned()];

    let text = input("Fix login", "Users cannot log in.", None, &entries);

    assert_eq!(
        text,
        "Task: Fix login\n\nDescription:\nUsers cannot log in.\n\nTranscript:\nuser: fix it\nagent: done\n"
    );
}

#[test]
fn a_previous_summary_comes_before_the_new_entries() {
    let entries = ["user: next".to_owned()];

    let text = input("t", "d", Some("## Next step\nGo"), &entries);

    assert_eq!(
        text,
        "Task: t\n\nDescription:\nd\n\nPrevious summary:\n## Next step\nGo\n\nNew transcript entries:\nuser: next\n"
    );
}

#[test]
fn the_previous_summary_is_kept_whole_and_the_oldest_entries_go_first() {
    let previous = "p".repeat(30 * 1024);
    let entry = |n: usize| format!("{n:04} {}", "x".repeat(1019));
    let entries: Vec<String> = (0..400).map(entry).collect();

    let text = input("t", "d", Some(&previous), &entries);

    assert!(text.len() <= JobKind::ContinuationSummary.input_cap());
    assert!(text.contains(&previous));
    assert!(text.contains(&entry(399)));
    assert!(!text.contains(&entry(0)));
}

#[test]
fn the_entry_budget_is_what_the_task_and_the_previous_summary_leave_of_the_cap() {
    let previous = "p".repeat(30 * 1024);
    let budget = entry_budget("t", "d", Some(&previous));
    // One entry per line break: this one fills the budget exactly.
    let fitting = vec!["x".repeat(budget - 1)];
    let over = vec!["x".repeat(budget)];

    assert!(input("t", "d", Some(&previous), &fitting).contains(&fitting[0]));
    assert!(!input("t", "d", Some(&previous), &over).contains(&over[0]));
}

#[test]
fn a_huge_description_is_cut_so_the_previous_summary_stays_whole_and_entries_fit() {
    let previous = "p".repeat(64 * 1024);
    let description = "d".repeat(400 * 1024);

    let budget = entry_budget("t", &description, Some(&previous));
    let text = input(
        "t",
        &description,
        Some(&previous),
        &["user: next".to_owned()],
    );

    assert!(budget > 128 * 1024, "{budget}");
    assert!(text.contains(&previous));
    assert!(text.contains("user: next"));
    assert!(text.len() <= JobKind::ContinuationSummary.input_cap());
    assert!(
        !text.contains(&"d".repeat(5 * 1024)),
        "the description is cut to 4 KiB"
    );
}

#[test]
fn a_description_is_cut_on_a_character_boundary() {
    let description = "é".repeat(3 * 1024);

    let text = input("t", &description, None, &[]);

    assert!(text.contains("Description:\né"));
}

#[test]
fn the_oldest_entries_are_dropped_first_when_the_input_is_over_256_kib() {
    let entry = |n: usize| format!("{n:04} {}", "x".repeat(1019));
    let entries: Vec<String> = (0..300).map(entry).collect();

    let text = input("t", "d", None, &entries);

    assert!(text.len() <= JobKind::ContinuationSummary.input_cap());
    assert!(text.contains(&entry(299)), "the newest entry stays");
    assert!(!text.contains(&entry(0)), "the oldest entry is dropped");
    assert!(
        text.contains(&entry(50)),
        "a contiguous tail of the entries stays"
    );
    let positions: Vec<usize> = (100..300).filter_map(|n| text.find(&entry(n))).collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
}
