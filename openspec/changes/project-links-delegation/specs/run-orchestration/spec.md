# Spec Delta

## ADDED Requirements

### Requirement: Delegate links in the instructions
The instructions of a run that is offered `create_task` SHALL list each delegate link of the run's project with the linked project's key and name, and say that `create_task` with `project` raises a request a board member decides. A project without delegate links SHALL get no such section.

#### Scenario: Home project
- **WHEN** a run of `HOME-12` starts and `HOME` links to `WEB` ("Website") and `OPS` ("Cluster manifests") with `delegate`
- **THEN** its instructions list `WEB` "Website" and `OPS` "Cluster manifests" as projects it may delegate to

#### Scenario: No links
- **WHEN** a run of a project without delegate links starts
- **THEN** its instructions contain no delegation section

#### Scenario: Link added later
- **WHEN** a board member sets `delegate` on a link of `HOME` while a run of `HOME-12` is live
- **THEN** the next run of a `HOME` task lists the new link, and `create_task` with that project already works in the live run
