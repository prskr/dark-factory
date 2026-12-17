# ADR-0079: The transcript stores items; chunks are only live

- **Status:** Proposed (change `transcript-items`)
- **Date:** 2026-12-17
- **Related:** [ADR-0012](0012-postgresql-and-blob-store.md), [ADR-0017](0017-transcript-schema-and-versioning.md), [ADR-0042](0042-live-views-resume-only-from-an-authoritative-sequence.md), [ADR-0046](0046-forge-activity-in-the-transcript.md), [ADR-0057](0057-factory-activity-in-the-transcript.md)

## Context

ADR-0012 stores transcript events in one append-only table keyed by `(run_id, seq)`. The runtime sends one event per streaming chunk, so an agent message is many rows. Every reader joins them back into messages and merges tool call updates into tool calls: the transcript UI, the chat list, history search (a second copy of every message), the continuation summary, and the planned export and minion summary. Each new reader adds one more reassembly.

## Decision

- The transcript is stored as **transcript items**: one row per user message, agent message, thought, tool call (with its updates and result merged), plan, notice, turn start or end, forge activity and factory activity. Chunks are not stored.
- The **control plane builds items** from the runtime's events; the agent protocol and the runtime are unchanged. The stored payload stays a versioned protobuf message as canonical JSON (ADR-0017), the new `transcript.v1.Item`.
- An agent message or thought that is still streaming is a **draft item**, written by the replica that holds the agent stream about once per second. The control plane **acknowledges an event only when its effect is stored**, so a failing replica loses no text: the runtime replays the rest to another replica. Every write that advances a run's stored sequence number is a compare-and-set on it and requires a run that has not ended, so a replica that lost its stream without noticing cannot overwrite newer text or reopen an ended run's items.
- Live text goes only over PostgreSQL `NOTIFY` as deltas `{task_id, item_id, offset, delta}`, at most one per item every 150 ms, split below the 8,000-byte payload limit. A viewer on any replica applies deltas past the draft it read and re-reads on a gap.
- Every item write takes a new **revision** from one sequence under the run and task row locks. The revision is the live view's cursor (ADR-0042 holds: one authoritative sequence that becomes visible in order).
- Run end marks open items `interrupted` and freezes the run's items.
- The change is shipped in one release that drops the old tables, a one-time exception to ADR-0012's expand/contract rule: during the rollout, old replicas fail transcript writes, and the runtime replays the unacknowledged events to new replicas.

## Consequences

- Readers read items; no reader joins chunks. History search indexes the item table directly.
- A message that streams for a minute is rewritten about 60 times; text is capped at 1 MiB per item.
- A viewer can lag up to one second behind after a missed notification.
- Every replica receives every delta; throughput is watched by a metric. No Redis, NATS or sticky routing.
- The ack to the runtime comes up to one second later; the outbox holds that much more.

## Alternatives considered

- **Keep storing chunks** and add more reader-side reassembly: the status quo; every reader repeats the work.
- **The runtime builds items** and sends them with separate live deltas: protocol change, two streams to match, and the control plane would still need the logic for older runtimes.
- **Ack at once**, accepting up to one second of lost text when a replica fails: same code size, worse result.
- **Snapshot on every connection** instead of a revision cursor: the SSE stream ends at every token refresh, so the whole transcript would be re-sent each time.
- **One notification per chunk**: 5 to 20 times more notifications for no visible difference.
- **Redis or NATS for live text**: new infrastructure for a homelab-scale load.
