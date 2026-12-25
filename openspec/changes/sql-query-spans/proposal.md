# Proposal

## Why

With tracing on, a page of the UI is one span (`http.request`) with its total time. An operator sees that a view is slow, but not which SQL query takes the time, how many queries the view runs or how many rows they return.

## What Changes

- **A span per query:** each SQL query that runs inside another span (for example `http.request`) becomes a child span with its real start and duration, the SQL text and the number of rows returned. The text contains placeholders (`$1`), never the bound values.
- **A span per wait for a connection:** a wait of 1 ms or longer for a connection of the database pool becomes a child span too. A page can be slow because the pool is busy although every query is fast.
- **No extra log lines:** the spans do not depend on `RUST_LOG=…,sqlx::query=debug`, and they do not change what the log contains at the default level.
- **No new setting:** the spans come with `telemetry.traces.enabled` (`OTEL_TRACES_EXPORTER=otlp`) and follow its sampler.

Out of scope:
- **Bytes loaded per query:** rejected, `sqlx` does not report them. The number of rows is the measure for the amount of data.
- **Queries outside of a span** (background loops): rejected. Each one would be a trace of its own and hide the traces of the views.
- **Marking failed queries in their span:** rejected, `sqlx` does not report the error with the query. The error is in the log.
- **Query plans and metrics per query:** rejected until the spans turn out not to be enough.
- **A switch only for query spans:** rejected. The sampler limits the volume.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `telemetry`: new requirements for spans of SQL queries, for spans of connection waits and for their independence from the log level.

## Impact

- **Code:** `df-telemetry` (a layer that turns `sqlx` events into spans; the `RUST_LOG` filter moves from the whole subscriber to the log and the existing span layer), `crates/df-db/src/pool.rs` (reports the wait for a connection), `crates/dark-factory/src/main.rs` (installs the layers).
- **Dependencies:** one new in the workspace: `log` for `df-db`. `sqlx`'s `acquire_time_level` takes a `log::LevelFilter`, which `sqlx` does not re-export and `tracing` cannot convert.
- **Volume:** a trace gets one more span per query. `agent.session` and `agent.persist_batch` get query spans as well. Operators with much traffic lower it with the sampler.
- **Security:** SQL text reaches the tracing backend. The control plane binds every value, and `migrate`, which builds SQL with a password, exports nothing.
- **Docs:** `docs/content/observability/telemetry.md`.
- **Domain model:** unchanged, no ADR.
