# Spec Delta

## ADDED Requirements

### Requirement: Run state labels
The run badges of the task and chat details SHALL show a readable label for the run state: `pending` "Pending", `provisioning` "Provisioning", `connecting` "Connecting", `preparing` "Preparing", `running` "Running", `awaiting_input` "Waiting for input", `awaiting_job` "Waiting for job", `finalizing` "Finalizing", `succeeded` "Succeeded", `failed` "Failed", `cancelled` "Cancelled". A run in `awaiting_job` SHALL have the tone of a running run.

#### Scenario: Run waiting for input
- **WHEN** a board member opens a task whose run is `awaiting_input`
- **THEN** the run's badge reads "Waiting for input"

#### Scenario: Run waiting for a job
- **WHEN** a board member opens `DF-7` while its run is `awaiting_job`
- **THEN** the run's badge reads "Waiting for job" in the tone of a running run, and the message box offers no Interrupt button
