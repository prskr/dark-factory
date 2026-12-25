# Design

## Context

Read in the code of this repository and in the source of `sqlx` 0.9.0, `tracing-opentelemetry` 0.34.0 and `tracing-subscriber` 0.3.24, and proven by running the tests of the implementation: a layer with its own filter gets the DEBUG events of `sqlx::query` while the log stays at `info`, and the current OpenTelemetry context inside `on_event` is the entered span.

- `sqlx` has no spans. At the end of each query it emits one event with the target `sqlx::query`: `summary` (the first four words, with ` …` when the text is longer), `db.statement` (the full text, empty when `summary` is already the full text), `rows_returned` and `elapsed_secs`. The level is DEBUG, or WARN from 1 s. The time starts before the statement is prepared and ends when the rows are read.
- The pool emits an event with the target `sqlx::pool::acquire` and `acquired_after_secs`, but only when `PoolOptions::acquire_time_level` is set (default off), or as WARN above 2 s. The time contains the ping of an idle connection and the opening of a new one.
- `sqlx` skips the event when no subscriber wants it. `crates/df-telemetry/src/logging.rs` puts the `RUST_LOG` filter on the whole subscriber, so at `info` the events never exist.
- `tracing-opentelemetry` makes the span that is entered the current OpenTelemetry context (`context_activation`, on by default).

## Goals / Non-Goals

**Goals:**
- See per view which query costs the time, with no change to the queries in `df-db`.
- The log stays as it is.

**Non-Goals:**
- Bytes, failed queries, query plans, a switch of its own: rejected (proposal).

## Decisions

### D1: A layer in `df-telemetry` turns the events of `sqlx` into spans

A new layer (`crates/df-telemetry/src/otel/queries.rs`) handles only the two targets above. For an event it computes `start = now - elapsed`, takes the current OpenTelemetry context as the parent, and creates a span with that start that ends at once.

| | Query | Connection wait |
|---|---|---|
| Name | `summary` | `db.acquire` |
| Attributes | `db.system.name` = `postgresql`, `db.query.text`, `db.response.returned_rows` | `db.system.name` = `postgresql` |
| Condition | the context has a valid span | the context has a valid span, and the wait is 1 ms or longer (a constant) |

The kind of both is `Client`. `db.query.text` is `db.statement` without the surrounding blank lines, or `summary` when `db.statement` is empty. The names of the query attributes are those of the OpenTelemetry conventions for databases. The text of a query is fixed at compile time, so the number of span names stays small.

The span uses the tracer of the existing layer, so the sampler decides with the parent: no parent span in the trace, no query span.

Alternatives:
- `#[tracing::instrument]` on the functions of `df-db`: rejected. There are about 375 of them, a new one is easily forgotten, and a function is not a query.
- A crate that wraps the pool: rejected. A new dependency, and every function takes a `PgPool` or a `Transaction` today.
- The events as they are, attached to `http.request`: rejected. They have no duration in the timeline, need DEBUG in the log, and a span keeps only 128 of them.

### D2: `RUST_LOG` filters per layer, not the whole subscriber

The subscriber gets three layers, each with its own filter:

| Layer | Filter |
|---|---|
| Log (`fmt`) | `RUST_LOG` |
| Spans (`tracing_opentelemetry`) | `RUST_LOG`, without the exporters' own targets and without `sqlx::query` and `sqlx::pool::acquire` |
| Queries (D1) | fixed: the two `sqlx` targets from DEBUG (`filter_fn` with a max level hint of DEBUG, so that TRACE callsites stay disabled process-wide) |

The extra layers reach the registry as one `Option<Vec<BoxedLayer>>` in a single `.with()` (`logging.rs`): an empty `Vec` reports `Interest::never()` for every callsite and would disable all events, so the `Vec` stays `None` when there are no extra layers.

The span layer leaves out the `sqlx` targets, because a slow query would otherwise be in the trace twice, as a span and as an event. Without tracing the subscriber has only the log layer.

A span that `RUST_LOG` disables (for example `RUST_LOG=warn`) is not exported today. Then its queries have no parent and get no span either.

### D3: The pool reports the wait for a connection

`connect_pool` (`crates/df-db/src/pool.rs`) sets `acquire_time_level` to DEBUG. At `RUST_LOG=debug` the log then has one more line per connection taken from the pool. That is acceptable at this level. The level is a `log::LevelFilter`, which `sqlx` does not re-export, so `df-db` depends on the `log` crate directly (the one new workspace dependency, see the proposal).

### D4: One test with the real `sqlx`

The layer reads field names that `sqlx` does not promise to keep. An update could rename one, and the spans would disappear without an error. So one test runs a real query on PostgreSQL inside a span and checks the exported span. It needs a container and therefore runs in CI. The other tests emit events with the same target and fields.

## Risks / Trade-offs

- [A `sqlx` update changes the events] → The test of D4 fails. `sqlx` is pinned to `=0.9.0`.
- [A page with very many queries makes a large trace] → That is what the operator wants to see. The sampler limits the total.
- [Long `agent.session` spans collect many query spans] → Accepted, with the sampler as the limit. The docs name it.
- [Dynamic SQL could carry a value in its text] → In the control plane only `SET search_path` with a validated identifier is built at runtime (`connect_pool`). `migrate` exports nothing.
- [Per-layer filters change which events reach which layer] → Tests check the log at the default level with tracing on, and that the exporters' own targets still make no spans.
- [A full export queue makes the SDK log an event while an event is handled] → A log line may be lost in that moment; the query itself is not affected.
