# Tasks

## 1. Filters per layer

- [x] 1.1 Write failing tests, then move the `RUST_LOG` filter from the whole subscriber to the log layer and the span layer (design D2, `crates/df-telemetry/src/logging.rs`, `src/otel.rs`, and the caller in `crates/dark-factory/src/main.rs`). Verify with tests that a DEBUG event of `sqlx::query` reaches a layer with its own filter while the log at the default level has no line for it, that an invalid `RUST_LOG` still falls back to `info` with a warning, and that the existing tests in `crates/df-telemetry/tests/spans.rs` pass.

## 2. Query and wait spans

- [ ] 2.1 Write failing tests, then add the layer of design D1 in `crates/df-telemetry/src/otel/queries.rs` for `sqlx::query`. Verify with emitted events and the in-memory exporter: "Queries of a view" (parent, name, `db.query.text` for a short and a long query, row count, start and duration from `elapsed_secs`, order), "Query outside of a span", "Request that is not sampled" and "Default log level".
- [ ] 2.2 Write failing tests, then add the wait for a connection (`sqlx::pool::acquire`) to the layer. Verify the span at 50 ms and "Free connection" at less than 1 ms.
- [ ] 2.3 Leave the two `sqlx` targets out of the span layer. Verify with a test that a slow query (WARN) is in the trace once, as a span, and in the log once.
- [ ] 2.4 Set `acquire_time_level` in `connect_pool` (design D3). Verify with the test of task 3.1.

## 3. Real database

- [ ] 3.1 Write one container-backed test in the crate `dark-factory` that installs the layers with an in-memory exporter, uses `df_db::connect_pool` with one connection, and checks "Queries of a view", "Bound values" and "Busy pool" with real queries (design D4). Register it for Bazel (skill `rust`). Without a container socket it cannot run in the sandbox: say so in the report and check the CI result of the pull request.

## 4. Docs

- [ ] 4.1 Update `docs/content/observability/telemetry.md`: the two spans in the table of spans; the sentence about the `RUST_LOG` filter; the volume and the sampler; and a short section "Find out why a view is slow" (enable tracing, open the `http.request` span of the route, then look for one long query, many queries, a high row count or `db.acquire`). Verify with `just docs-build`.

## 5. Integration check

- [ ] 5.1 Verify per crate that `cargo clippy -p <crate> --all-targets --all-features -- -D warnings` and the tests of `df-telemetry`, `df-db` and `dark-factory` pass, as far as they need no container, and that the Bazel test targets of `df-telemetry` pass. CI runs the rest.

## Workflow follow-up

- Archive the change after the review.
