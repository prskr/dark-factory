# Tasks

## 1. Dependencies and proof over HTTPS

- [x] 1.1 Add the features and the renamed `reqwest` 0.13 dependency of design D1 to `Cargo.toml` and `crates/df-telemetry/Cargo.toml`, and update `Cargo.lock` and `MODULE.bazel.lock` (skill `rust`). Verify that `cargo tree --workspace -i aws-lc-rs` finds no package, and that `cargo deny check`, `cargo machete` and `cargo xtask outdated` pass.
- [x] 1.2 Write the test helper of design D4 and a failing test for "Export over HTTPS with a private CA", then make it pass with the smallest code. If HTTPS or `SSL_CERT_FILE` does not work as design D1 says, stop and report it before you go on. Afterwards remove "(unverified)" from the design. Verify with `cargo nextest run -p df-telemetry`.

## 2. Settings and exporters

- [x] 2.1 Write failing unit tests, then add the protocol per signal to `Settings` (design D2). Verify with tests for the default, an empty value, `http/protobuf`, "Unsupported protocol" for each of the three variables, and a signal variable that wins over the general one.
- [x] 2.2 Write failing unit tests, then add the endpoint check (design D3). Verify with tests for "Endpoint without scheme over HTTP" (general variable and signal variable, the error names the right one), "Endpoint without scheme over gRPC", an unset endpoint, and a signal that is not exported.
- [x] 2.3 Write failing tests, then choose the exporter per signal in `Telemetry::start_with`. Verify in `crates/df-telemetry/tests/` against the stub: "Export over HTTP" (path, `application/x-protobuf`, a header from `OTEL_EXPORTER_OTLP_HEADERS`, both signals flushed by `Telemetry::shutdown`), "Different protocols" and "Untrusted server certificate" (the stub gets no request, the process ends normally).
- [x] 2.4 Update `docs/content/observability/telemetry.md`: the diagram, the row of the `OTEL_EXPORTER_OTLP_*` variables (protocols, port 4317 or 4318, scheme required and `_INSECURE` ignored over HTTP, path of the signal variables) and "How to enable tracing". Verify with `just docs-build`.

## 3. Helm chart

- [x] 3.1 Write failing tests in `deploy/helm/dark-factory/tests/observability_test.yaml`, then extend `values.schema.json` for "Unsupported OTLP protocol", "OTLP over HTTP", "Endpoint without scheme" and "Insecure flag over HTTP". The default values must still render, also with only `protocol: http/protobuf` set. Verify with the chart's Helm unit tests.
- [x] 3.2 Update the comments in `deploy/helm/dark-factory/values.yaml` and the values table and collector example in `deploy/helm/dark-factory/README.md`. Verify with the lefthook pre-commit checks of the chart.

## 4. Integration check

- [x] 4.1 Verify that `cargo clippy --all-targets --all-features -- -D warnings` and `cargo nextest run -p df-telemetry -p dark-factory -p df-gateway` pass, and that the Bazel test target of `df-telemetry` passes. Run in the sandbox per crate and serially (`cargo clippy -p <crate> --all-targets --all-features -- -D warnings` for `df-telemetry`, `dark-factory`, `df-gateway`, all clean; `cargo test -p <crate> --all-features` for the three crates, `nextest` is not installed there; `bazel --bazelrc=.bazelrc.agents test //crates/df-telemetry/...`, 7 of 7 targets pass). The workspace-wide clippy, the container-backed tests of `dark-factory` (no container socket) and the docs build stay with CI.

## Workflow follow-up

- Archive the change after the review.
