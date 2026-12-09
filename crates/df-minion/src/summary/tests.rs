use super::*;

#[test]
fn the_input_has_the_task_and_the_entries_in_order() {
    let entries = ["user: fix it".to_owned(), "agent: done".to_owned()];

    let text = input("Fix login", "Users cannot log in.", &entries);

    assert_eq!(
        text,
        "Task: Fix login\n\nDescription:\nUsers cannot log in.\n\nTranscript:\nuser: fix it\nagent: done\n"
    );
}

#[test]
fn the_oldest_entries_are_dropped_first_when_the_input_is_over_256_kib() {
    let entry = |n: usize| format!("{n:04} {}", "x".repeat(1019));
    let entries: Vec<String> = (0..300).map(entry).collect();

    let text = input("t", "d", &entries);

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
