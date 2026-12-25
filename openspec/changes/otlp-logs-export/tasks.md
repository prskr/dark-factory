# Tasks

## 1. Settings

- [x] 1.1 Add `opentelemetry-appender-tracing` and the feature `logs` of the OpenTelemetry crates to `Cargo.toml` and `crates/df-telemetry/Cargo.toml`, update `Cargo.lock` and `MODULE.bazel.lock` (skill `rust`), and name the dependency in `docs/architecture.md`. Verify that `cargo tree --workspace -i aws-lc-rs` finds no package.
- [x] 1.2 Write failing unit tests, then add `OTEL_LOGS_EXPORTER` and the protocol and endpoint check for logs to `Settings` (design D2). Verify with tests for the default, `otlp`, "Unknown logs exporter", an unsupported `OTEL_EXPORTER_OTLP_LOGS_PROTOCOL`, a logs protocol that wins over the general one, and an endpoint without scheme over HTTP that names the right variable.

## 2. Export

- [x] 2.1 Write failing tests in `crates/df-telemetry/tests/export.rs`, then add the logger provider, `Telemetry::logs_layer` and the flush at shutdown (design D1, D4), and install the layer in `crates/dark-factory/src/main.rs`. Verify against the existing stub: "Export over gRPC and HTTP" (decode the request: message, level, target, one field), "Logs export off by default" and "Last events before the shutdown".
- [x] 2.2 Write failing tests with the in-memory exporters for "Event inside a request" (the IDs are those of the exported span) and "Event outside of a span". Afterwards remove "(unverified)" from the design.
- [x] 2.3 Write failing tests, then add the filter of design D3. Verify "Same events on stdout", "Level", that events with the targets `opentelemetry_sdk`, `hyper_util` and `rustls` are on stdout and not exported, that a slow `sqlx::query` event is exported, and "Unreachable collector for logs" with a child process.
- [x] 2.4 Update `docs/content/observability/telemetry.md` (diagram, variables, a section "Send logs to the collector" with the Helm values, the trace ID, the sampler, and the two ways to collect logs with the risk of duplicates) and link to it from `docs/content/observability/logging.md`. Verify with `just docs-build`.

## 3. Helm chart

- [x] 3.1 Write failing tests in `deploy/helm/dark-factory/tests/observability_test.yaml`, then add `telemetry.logs.enabled` to `values.yaml`, `values.schema.json` and `templates/_helpers.tpl` (design D5). Verify "Logs enabled", "Logs without endpoint" and "Defaults" for the control plane and the gateway with the chart's Helm unit tests.
- [x] 3.2 Update `deploy/helm/dark-factory/README.md` (values table and collector example). Verify with the lefthook pre-commit checks of the chart.

## 4. Integration check

- [x] 4.1 Integration check (steve, review of the branch): run in the sandbox on the final commits — `cargo fmt --all --check`, `cargo test -p df-telemetry --all-features -- --test-threads=2` (66 passed), `cargo clippy -p df-telemetry --all-targets --all-features -- -D warnings`, `cargo xtask check-file-length` and `check-test-names`, `helm lint` and `helm template` for the chart scenarios (the helm-unittest plugin is Bazel-pinned and absent in the sandbox), and the `MODULE.bazel.lock` regeneration (`bazel build --nobuild --lockfile_mode=update //crates/df-telemetry/...`; the lock file is written before the analysis phase, which fails in the sandbox because the hermetic zig toolchain cannot write its cache to /var/tmp). Left to CI: the Bazel lint build and tests of `//crates/df-telemetry/...`, clippy for `dark-factory`, the Helm unit tests with the pinned plugin, and `just docs-build`.

## Workflow follow-up

- Archive the change after the review.
