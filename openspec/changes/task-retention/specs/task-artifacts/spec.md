# Spec Delta

## MODIFIED Requirements

### Requirement: Replacing artifacts
Writing an existing name SHALL replace the artifact's content, type and update time. The earlier content SHALL NOT be kept. Agents SHALL NOT delete artifacts. Artifacts SHALL stay as long as their task is not deleted, whatever its status, and SHALL NOT be removed with the task volume. Deleting the task (`task-retention`) SHALL remove its artifacts.

#### Scenario: Replace text by an image
- **WHEN** an agent writes `result.md` as text and later writes PNG bytes as `result.md`
- **THEN** `result.md` is an image and its text is gone

#### Scenario: Cancelled task
- **WHEN** a task with artifacts is cancelled and its volume is deleted
- **THEN** its artifacts are still listed and readable

#### Scenario: Same content written again
- **WHEN** an agent writes `findings.md` with exactly the content it already has
- **THEN** `findings.md` is still listed and readable with that content

#### Scenario: Deleted task
- **WHEN** a board member deletes `DF-1`, which has the artifact `findings.md`
- **THEN** `findings.md` is no longer listed or readable
