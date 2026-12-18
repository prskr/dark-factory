# Dark Factory developer commands. Run `just` to list them.
# `just` is optional: every recipe is a plain command you can copy into a shell.
# Details: docs/development.md

set shell := ["bash", "-euo", "pipefail", "-c"]

# Container CLI for `db`: docker if installed, else podman. Override with CONTAINER_CLI.
container := env("CONTAINER_CLI", `command -v docker >/dev/null 2>&1 && echo docker || echo podman`)

# Socket for testcontainers: DOCKER_HOST if set, else the rootless Podman socket if it exists, else
# empty (testcontainers then uses /var/run/docker.sock).
docker_host := env("DOCKER_HOST", `s="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/podman/podman.sock"; [ -S "$s" ] && echo "unix://$s" || true`)

# Environment prefix for cargo test runs: exports DOCKER_HOST only when a socket was found.
docker_env := if docker_host == "" { "" } else { "DOCKER_HOST=" + docker_host }

# Bazel flags that let sandboxed tests reach that socket.
bazel_test_socket := if docker_host == "" { "" } else { "--test_env=DOCKER_HOST=" + docker_host + if docker_host =~ "^unix://" { " --sandbox_writable_path=" + parent_directory(trim_start_match(docker_host, "unix://")) } else { "" } }

# `user:password` of the PostgreSQL in compose.yml.
local_db_login := "postgres" + ":" + "postgres"

default:
    @just --list

# --- Setup ---------------------------------------------------------------------------------------

# Install the pinned linters on PATH (needs direnv) and the git hooks
tools:
    bazel run //:bazel_env
    LEFTHOOK_BIN=$PWD/.bazel_env/bin/lefthook .bazel_env/bin/lefthook install

# Local services from compose.yml: PostgreSQL 17 on :5432 and Dex (OIDC) on :5556. Tests do not use them.
db:
    {{container}} compose up -d
    for _ in $(seq 60); do {{container}} compose exec postgres pg_isready -q -U postgres 2>/dev/null && exit 0; sleep 1; done; \
        {{container}} compose logs postgres; echo "PostgreSQL not ready after 60 s" >&2; exit 1

# Stop and remove the local services and their data
db-rm:
    {{container}} compose down -v

# Fail early when the tools that compile the web UI's scripts (swc) and stylesheet (tailwindcss) are missing
[private]
web-tools:
    @command -v "${SWC_BIN:-swc}" >/dev/null && command -v "${TAILWIND_BIN:-tailwindcss}" >/dev/null \
        || { echo "swc and tailwindcss must be on PATH or set in SWC_BIN / TAILWIND_BIN (the web UI needs the compiled scripts and stylesheet): bazel run //:bazel_env && direnv allow" >&2; exit 1; }

# Run the control plane with the web UI on http://127.0.0.1:8080 without a Kubernetes cluster and with scripted network traffic (login: admin@example.com / password). Needs the `dev-tools` feature.
serve-local: web-tools db plugins
    mkdir -p target/local-dev
    printf 'postgres\n' > target/local-dev/owner-password
    printf 'app-local-password\n' > target/local-dev/app-password
    printf 'local-dev-secret\n' > target/local-dev/oidc-client-secret
    [ -f target/local-dev/agent.crt ] || openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
        -days 365 -subj /CN=localhost -keyout target/local-dev/agent.key -out target/local-dev/agent.crt 2>/dev/null
    # Ed25519 PKCS#8 (RFC 8410 prefix + 32 random bytes); macOS' LibreSSL cannot `genpkey` Ed25519.
    # Generates a fresh key, contains no key material: kingfisher:ignore
    [ -f target/local-dev/lifecycle-events.key ] || { echo '-----BEGIN PRIVATE KEY-----'; \
        { printf '\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20'; head -c 32 /dev/urandom; } | openssl base64; \
        echo '-----END PRIVATE KEY-----'; } > target/local-dev/lifecycle-events.key
    cargo run -p dark-factory --features dev-tools -- --config dev/config.yaml migrate
    cargo run -p dark-factory --features dev-tools -- --config dev/config.yaml serve --no-cluster --demo-flows

# Write the end-to-end fixtures (credential references, persona "e2e" and the projects of the suite, no tasks) into the `just serve-local` database; idempotent. Override the target with E2E_DATABASE_URL.
seed:
    E2E_DATABASE_URL="${E2E_DATABASE_URL:-postgres://{{local_db_login}}@127.0.0.1:5432/dark_factory}" cargo run -p df-e2e --bin seed

# Write demo data for screenshots (3 projects, 3 personas, 14 tasks in every state with runs, transcripts and artifacts) into the `just serve-local` database; idempotent, independent of `seed`. Override the target with E2E_DATABASE_URL.
seed-demo:
    E2E_DATABASE_URL="${E2E_DATABASE_URL:-postgres://{{local_db_login}}@127.0.0.1:5432/dark_factory}" cargo run -p df-e2e --bin seed -- --demo

# Run the end-to-end suite through the web UI in a throwaway kind cluster that is created and deleted (E2E_KEEP=1 keeps it). Needs kind, Docker or Podman, and Bazel; see docs/demo.md.
e2e-local:
    deploy/e2e/e2e-local.sh

# Remove the shared test PostgreSQL containers that testcontainers keeps running between test runs
test-db-rm:
    {{container}} ps -aq --filter name=df-test-postgres | xargs -r {{container}} rm -f

# --- Cargo (local; database tests need a Docker or Podman socket) ---------------------------------

build:
    cargo build --workspace

# Build the WebAssembly plugin components the df-plugins and dark-factory tests load. Uses rustup's
# cargo: the `cargo` from .bazel_env only has the host's standard library, not wasm32-wasip2.
plugins:
    RUSTC="$(rustup which rustc)" "$(rustup which cargo)" build --target wasm32-wasip2 -p forgejo-plugin -p test-probe-plugin -p github-plugin
    RUSTC="$(rustup which rustc)" "$(rustup which cargo)" build --target wasm32-wasip2 --no-default-features -p test-probe-plugin --target-dir target/probe-core
    RUSTC="$(rustup which rustc)" "$(rustup which cargo)" build --target wasm32-wasip2 --no-default-features --features contents-only -p test-probe-plugin --target-dir target/probe-contents-only
    RUSTC="$(rustup which rustc)" "$(rustup which cargo)" build --target wasm32-wasip2 --no-default-features --features issues-only -p test-probe-plugin --target-dir target/probe-issues-only

# Run all tests (or the ones whose name contains FILTER) with cargo-nextest, then the doc tests; database tests share one `df-test-postgres` container. Needs `cargo-nextest` (`bazel run //:bazel_env`, docs/development.md).
test *FILTER: plugins
    {{docker_env}} cargo nextest run --workspace {{FILTER}}
    {{docker_env}} cargo test --workspace --doc {{FILTER}}

# Line coverage across the workspace
coverage: plugins
    {{docker_env}} cargo llvm-cov --workspace

clippy:
    cargo clippy --all-targets --all-features -- -D warnings

fmt:
    cargo fmt --all

# Dependency checks: licenses/advisories, unused and outdated dependencies
deps:
    cargo deny check
    cargo machete
    cargo xtask outdated

# Run `dark-factory migrate` against the local database, see docs/development.md section 5
migrate CONFIG="/tmp/dark-factory-dev/config.yaml":
    cargo run -p dark-factory -- --config {{CONFIG}} migrate

# Install sqlx-cli at the version of the sqlx pin in Cargo.toml (sqlx ships no prebuilt binaries, so it is not in .bazel_env)
sqlx-cli:
    #!/usr/bin/env bash
    set -euo pipefail
    version="$(sed -nE 's/^sqlx = \{ version = "=([0-9.]+)".*/\1/p' Cargo.toml)"
    if cargo sqlx --version 2>/dev/null | grep -qx ".* $version"; then exit 0; fi
    cargo install sqlx-cli --version "$version" --locked --no-default-features --features postgres,rustls,sqlx-toml

# Regenerate the checked-in sqlx offline metadata after changing a query! macro (needs DATABASE_URL, see docs/development.md section 2)
sqlx-prepare: sqlx-cli
    cargo sqlx prepare --workspace -- --all-targets
    SQLX_OFFLINE=true cargo build --workspace

# --- Bazel ---------------------------------------------------------------------------------------

# Build everything (Linux: static musl; add --config=cache to .bazelrc.user for the BuildBuddy cache)
bazel-build:
    bazel build //...

# Run all tests (or TARGETS); database tests reach the Docker or Podman socket from the sandbox
bazel-test *TARGETS="//...":
    bazel test {{bazel_test_socket}} {{TARGETS}}

# Run all tests (or TARGETS) with BuildBuddy remote execution (needs BUILDBUDDY_API_KEY, docs/development.md).
# The tests that start containers (tag no-remote-exec) run on this machine: on amd64 Linux in the same
# invocation, elsewhere (the workers are amd64) in a second one that builds only them for this host.
bazel-test-rbe *TARGETS="//...":
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ "{{os()}}-{{arch()}}" == linux-x86_64 ]]; then
        bazel test --config=rbe {{bazel_test_socket}} {{TARGETS}}
    else
        bazel test --config=rbe-cross {{TARGETS}}
        bazel test --config=cache --build_tests_only --test_tag_filters=no-remote-exec {{bazel_test_socket}} {{TARGETS}}
    fi

# Clippy and rustfmt through Bazel (pinned, hermetic)
bazel-lint:
    bazel build --config=lint //crates/... //plugins/...
    bazel build --config=fmt //crates/... //plugins/...

# Proto lint
buf-lint:
    bazel test //contract:buf_lint_test

# Format the protos in place
buf-format:
    bazel run //contract:format

# Re-lock the pinned tools to the latest upstream releases (set GITHUB_TOKEN to avoid rate limits)
update-tools:
    cargo xtask update-tools

# --- Docs site (Hugo + Hextra, see docs/releasing.md) ----------------------------------------------

# Serve the docs on http://localhost:1313 with live reload
docs-serve:
    build/with_tools.sh hugo server --source docs

# Build the site as `publish.sh main` would publish it into target/docs-site (landing page at /, docs at /docs/dev/)
docs-build:
    rm -rf target/docs-site
    mkdir -p target/docs-site
    build/with_tools.sh docs/publish.sh target/docs-site main

# Update the vendored Hextra theme to a release tag, e.g. `just docs-theme-update v0.13.0` (needs Go; check light and dark afterwards)
docs-theme-update TAG:
    cd docs && ../build/with_tools.sh hugo mod get github.com/imfing/hextra@{{TAG}}
    cd docs && ../build/with_tools.sh hugo mod vendor

# --- Deployment ----------------------------------------------------------------------------------

# Push the images and deploy the Helm chart to the dev cluster (DARK_FACTORY_REGISTRY/_RELEASE/_NAMESPACE override the defaults)
dev:
    bazel run //deploy:dev

# Chart lint and unit tests
chart-test:
    bazel test //deploy:helm_chart_test //deploy:helm_chart_unittest

# --- Release (static musl binaries for amd64 and arm64) -------------------------------------------

# Build the OCI image layouts
release-build:
    bazel build //deploy:control_plane_oci_layout //deploy:runtime_oci_layout //deploy:test_project_oci_layout

# Check that the images are multi-arch and the binaries are static (Linux hosts only, skipped on macOS)
release-test:
    bazel test --skip_incompatible_explicit_targets //deploy:images_structure_test

# Preview the release notes of the commits since the latest release tag (digests are placeholders; needs `just tools`)
release-notes:
    build/with_tools.sh git-cliff --unreleased --tag vPREVIEW --strip all

# Push the release images to ghcr.io/prskr/dark-factory (log in with `docker login ghcr.io` first)
release-push TAG="dev":
    bazel run --//build:version={{TAG}} //deploy:push_images
