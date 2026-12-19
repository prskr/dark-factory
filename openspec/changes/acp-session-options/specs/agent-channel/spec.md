## ADDED Requirements

### Requirement: Session options offer stored per project and persona
The runtime SHALL send `SessionOptions` as a sequenced agent message, persisted, acknowledged and replayed like `RuntimeTiming`. The control plane SHALL keep only the first option of category `thought_level` and the first of category `mode`, and store them as the latest offer of the run's persona in the run's project, replacing the previous one and writing nothing when it is unchanged.

#### Scenario: Model option dropped
- **WHEN** a run of persona `ada` in project `DF` reports options `model`, `effort` (category `thought_level`), `fast` (category `speed`) and `mode`
- **THEN** the stored offer of `ada` in `DF` holds `effort` and `mode` only

#### Scenario: Offer of the next run
- **WHEN** a later run of `ada` in `DF` reports `effort` with other choices
- **THEN** the stored offer holds the new choices

#### Scenario: Same offer again
- **WHEN** a run reports the same options as the stored offer
- **THEN** nothing is written

### Requirement: Session options offer bounded
Before storing, the control plane SHALL bound each kept option as agent-controlled input: at most 50 choices; ids, values and categories at most 64 characters, names 100, descriptions 300; control characters removed.

#### Scenario: Oversized report
- **WHEN** a run reports an option with 500 choices and a 2,000-character description
- **THEN** the stored option has 50 choices and a description of 300 characters

### Requirement: Session option command
The control plane SHALL send `SetSessionOption` with the category, the value and the board member's display name to a connected runtime when a board member changes a session option of the run's task. It SHALL NOT store or re-send it after a reconnect.

#### Scenario: Connected runtime
- **WHEN** a board member sets Effort to `high` on `DF-9` while its run's runtime is connected
- **THEN** the runtime receives `SetSessionOption` with `thought_level`, `high` and the board member's name

#### Scenario: Runtime reconnecting
- **WHEN** a board member sets Effort while the run's runtime is reconnecting
- **THEN** no `SetSessionOption` reaches the runtime later in this run, and the task's next run starts with the new value
