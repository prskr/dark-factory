# Spec Delta

## ADDED Requirements

### Requirement: Memory section of a deleted task's run
For a run of a deleted task, the "Memory" section of the run view SHALL show only "Changed" and the link "Open in Memory tab", without the counts and "Show block", because the stored block was removed with the task's content. This narrows "Memory on the run view" for deleted tasks.

#### Scenario: Run of a deleted task
- **WHEN** `DF-31` is deleted and a board member opens its run 2, which created `m57`
- **THEN** the Memory section lists `m57` as "Created" with the link "Open in Memory tab", and shows no counts and no "Show block"
