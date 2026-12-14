# Spec Delta

## ADDED Requirements

### Requirement: Delegate flag in the project link editor
The project link editor on the project settings page SHALL offer a `delegate` checkbox per link next to `read`. Saving a link with neither flag set SHALL remove the link. Changing the flag SHALL require the same permission as editing the project and SHALL write an audit entry with the old and new flags.

#### Scenario: Allow delegation
- **WHEN** a board member checks `delegate` on the link from `HOME` to `WEB` and saves
- **THEN** the link has `delegate` set and an audit entry names `HOME`, `WEB` and the change

#### Scenario: Both flags cleared
- **WHEN** a board member clears `read` and `delegate` on the link from `HOME` to `WEB` and saves
- **THEN** the link no longer exists

#### Scenario: Delegate only
- **WHEN** a board member adds a link from `HOME` to `OPS` with `delegate` set and `read` cleared
- **THEN** the link exists, runs of `HOME` get no clone of `OPS`, and agents of `HOME` may request tasks in `OPS`
