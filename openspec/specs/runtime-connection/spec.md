# runtime-connection Specification

## Purpose

The runtime end of the agent protocol v1: dialling the control plane with the pod's identity and delivering every message reliably across reconnects and control plane restarts (ADR-0006, ADR-0027).

## Requirements

### Requirement: Dial back with the pod certificate
The runtime SHALL connect to the control plane address from its environment, verify the server certificate against the instance CA and the configured server name, and present the pod certificate. It SHALL reload certificate files when they change and use the new ones for new connections.

#### Scenario: Certificate rotated
- **WHEN** csi-driver replaces the certificate files and the stream later drops
- **THEN** the reconnect uses the new certificate

### Requirement: Hello and resume
On every connect the runtime SHALL send `Hello` with its version, capabilities and the run id stored in `/data/runtime`, then replay every unacknowledged message after `HelloAck.last_persisted_seq` in order.

#### Scenario: Control plane restart
- **WHEN** the stream drops after the runtime sent seq 1–20 and the control plane persisted 1–15
- **THEN** after reconnecting the runtime sends 16–20 and continues with 21

#### Scenario: Leftover from a crashed run
- **WHEN** `HelloAck.run_id` differs from the stored run id
- **THEN** the old outbox is discarded; if it held unacknowledged messages, a `Notice` with code `runtime.outbox_discarded` names how many were lost

#### Scenario: Fully acknowledged leftover
- **WHEN** `HelloAck.run_id` differs from the stored run id and the old outbox holds no unacknowledged messages
- **THEN** the old outbox is discarded without a `Notice`

#### Scenario: Unreadable leftover
- **WHEN** `HelloAck.run_id` differs from the stored run id and the old outbox cannot be read
- **THEN** the old outbox is discarded and a `Notice` with code `runtime.outbox_discarded` says that unsent messages may have been lost

### Requirement: Durable outbox
Every message except `Hello` SHALL get a per-run sequence number starting at 1 and SHALL be written to the on-disk outbox before sending; acknowledged messages SHALL be removed. The outbox SHALL be bounded; when full, the runtime SHALL pause the harness until acknowledgements free space.

#### Scenario: Runtime restarted in the same pod
- **WHEN** the runtime process restarts mid-run
- **THEN** unacknowledged messages from the outbox are replayed after reconnect

### Requirement: Reconnect with backoff
On stream failure the runtime SHALL reconnect with exponential backoff (capped at 30 s) and continue the run while the harness keeps working.

#### Scenario: Short outage
- **WHEN** the control plane is unreachable for 60 seconds
- **THEN** the harness keeps working, events queue in the outbox and are delivered after reconnect

### Requirement: Idempotent command handling
The runtime SHALL ignore duplicate `Assign`, `Prompt` (same prompt id) and `ToolCallResult` messages, and SHALL re-send pending tool-call requests with the same ids after reconnecting. A tool call whose 30-minute wait for a result has ended SHALL NOT be re-sent.

#### Scenario: Prompt re-sent after reconnect
- **WHEN** the control plane re-sends a prompt the runtime already holds
- **THEN** it is delivered to the harness once

#### Scenario: Timed-out tool call
- **WHEN** a tool call got no result within 30 minutes and the stream reconnects afterwards
- **THEN** the call is not re-sent

### Requirement: Final report delivery
After finalize the runtime SHALL keep reconnecting with the usual backoff until every outbox message including the `RunReport` is acknowledged, for up to 10 minutes, and only then exit. If the window passes, it SHALL exit with the unacknowledged messages left in the outbox. The window does not extend the run's wall-clock budget: the control plane's timeout enforcement applies unchanged.

#### Scenario: Control plane restarts during finalize
- **WHEN** the control plane is unreachable for 60 seconds while the runtime finalizes, within the run's remaining wall-clock budget and grace
- **THEN** the runtime keeps the pod alive, reconnects, delivers the `RunReport` and exits afterwards

#### Scenario: Flush window exceeded
- **WHEN** the control plane stays unreachable for more than 10 minutes after finalize
- **THEN** the runtime exits; the control plane later ends the run `sandbox_lost` and resumes the task
