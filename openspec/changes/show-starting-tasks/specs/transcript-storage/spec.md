# Spec Delta

## MODIFIED Requirements

### Requirement: Run-end notice
When a run end marks at least one item `interrupted`, or a run ends `sandbox_lost`, `connect_timeout` or `provisioning_failed` (other than with detail `capacity`), the same transaction SHALL write a control-plane notice item of the run with code `run.ended`, level `error` and the message "<outcome label>: <detail>", or only "<outcome label>" when the detail is empty.

#### Scenario: Sandbox lost notice
- **WHEN** the sandbox pod of run 3 is lost while a message streams and the run ends with detail "pod df-run-3 was evicted (node shutdown)"
- **THEN** a notice item `run.ended` with the message "Sandbox lost: pod df-run-3 was evicted (node shutdown)" follows the interrupted message

#### Scenario: Run ends without open items
- **WHEN** run 3 is stopped after its last turn ended and no item of run 3 is open
- **THEN** no item is marked `interrupted` and no `run.ended` notice is written

#### Scenario: Restart that never connected
- **WHEN** run 2 of `DF-8` ends `connect_timeout` with detail "the sandbox did not connect within 600 s" and has no transcript items
- **THEN** the last item of the transcript is a `run.ended` notice of run 2 with the message "Runtime did not connect: the sandbox did not connect within 600 s"

#### Scenario: Sandbox could not be created
- **WHEN** run 2 of `DF-8` ends `provisioning_failed` with detail "failed to create Pod `df-run-2`: forbidden"
- **THEN** a `run.ended` notice of run 2 has the message "Provisioning failed: failed to create Pod `df-run-2`: forbidden"

#### Scenario: Idle sandbox lost
- **WHEN** the sandbox of run 3 is lost while the run is `awaiting_input` and no item is open
- **THEN** a `run.ended` notice of run 3 begins with "Sandbox lost: "

#### Scenario: No capacity
- **WHEN** runs 2, 3 and 4 of `DF-8` end `provisioning_failed` with detail `capacity`
- **THEN** no `run.ended` notice is written for them
