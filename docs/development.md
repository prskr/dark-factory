# Local Development Guide

This guide covers setting up a local development environment for Dark Factory, running database-backed tests, updating `sqlx` offline query metadata, and running `dark-factory migrate`.

## 1. Prerequisites

- **Rust toolchain**: pinned via [`rust-toolchain.toml`](../rust-toolchain.toml) (1.100.0, edition 2024, with targets `x86_64-unknown-linux-musl` and `wasm32-wasip2`, and `llvm-tools-preview`).
- **Protobuf compiler**: `protoc` (`>= 29.x`) on `PATH` (or set via `PROTOC`).
- **C compiler** for plain `cargo` (`cc`/`gcc`/`clang`, as for any Rust project): `cargo` on aarch64 Linux links with it, using the `rust-lld` of the Rust toolchain instead of GNU ld (`.cargo/cc-lld.sh`, [ADR-0058](adr/0058-hermetic-c-toolchain.md)). Bazel needs no C compiler or linker on Linux.
- **Cargo subcommands**:
  - `cargo-deny` (`cargo deny check`)
  - `cargo-nextest` (`cargo nextest run`, `just test`; pinned in `.bazel_env/bin`, see "Pinned linters")
  - `sqlx-cli` (`cargo sqlx migrate`, `cargo sqlx prepare`): `just sqlx-cli` installs the version of the `sqlx` pin in `Cargo.toml`
  - `cargo-llvm-cov` (`cargo llvm-cov --workspace`)
- **Docker / OrbStack or Podman** with compose (`docker compose`, or `podman compose` with `podman-compose`): for the local services in [`compose.yml`](../compose.yml).
- **OpenSSL**: `just serve-local` generates a throwaway agent certificate and lifecycle event signing key with it.

## 2. Local Services (PostgreSQL and Dex)

Tests do not need these: they start their own PostgreSQL (section 3). [`compose.yml`](../compose.yml) runs the services for `sqlx` tooling (`cargo sqlx prepare`, `migrate run`) and running `dark-factory` by hand:

| Service | Address | Purpose |
| --- | --- | --- |
| `postgres` | `127.0.0.1:5432` | PostgreSQL 17, user and password `postgres`, database `dark_factory` |
| `dex` | `http://127.0.0.1:5556/dex` | OIDC provider for the web UI, static users from [`dev/dex.yaml`](../dev/dex.yaml) |

Earlier versions of this guide started PostgreSQL as a standalone container named `dark-factory-pg`. It still holds port `5432` and blocks `just db`; `just db-rm` does not remove it. Remove it first (export data you want to keep with `docker exec dark-factory-pg pg_dump -U postgres dark_factory > dump.sql`):

```bash
docker rm -f dark-factory-pg
```

`just db` starts both and waits up to 60 s for PostgreSQL (with `docker`, or `podman` when Docker is not installed; `CONTAINER_CLI` overrides). `just db-rm` removes them and their data. Without `just`:

```bash
docker compose up -d
docker compose down -v
```

Export `DATABASE_URL` for the `sqlx` tooling:

```bash
export DATABASE_URL="postgres://postgres:postgres@127.0.0.1:5432/dark_factory" # local dev database, kingfisher:ignore
```

Run migrations directly with `sqlx-cli`:

```bash
cargo sqlx migrate run --source crates/df-db/migrations
```

## 3. Running Tests and Coverage

Database tests need no `DATABASE_URL`. They use a Docker socket by default, or an existing PostgreSQL server when `DF_TEST_POSTGRES_URL` is set. The local loop uses [`cargo nextest`](https://nextest.rs) (pinned, in `.bazel_env/bin`; settings in `.config/nextest.toml`), which does not run doc tests:

```bash
cargo nextest run --workspace      # all tests
cargo test --workspace --doc       # doc tests
cargo nextest run -p df-db name    # one crate, tests whose name contains `name`
```

Without `cargo-nextest` on `PATH`, `cargo test --workspace` runs the same tests. The e2e suite always runs through `cargo test` (`just e2e-local`).

An agent sandbox can provide a PostgreSQL sidecar on `localhost:5432`. Probe it first, for example with `timeout 3 bash -c 'echo > /dev/tcp/localhost/5432'`; if it answers, set `DF_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/postgres` for the test command (the role must be a superuser). While working, run only the tests of the module you change, and run the whole crate once at the end. A set but invalid or unreachable URL fails without starting a container. Without a socket or sidecar, select the tests that need no database as described in skill `rust`.

`just test [FILTER]` runs both commands and also builds the plugin components first (see the end of this section). It sets `DOCKER_HOST` to the rootless Podman socket (`$XDG_RUNTIME_DIR/podman/podman.sock`) when that socket exists and `DOCKER_HOST` is unset; `just bazel-test [TARGETS]` passes the same socket into the Bazel sandbox (`--test_env=DOCKER_HOST=…`, `--sandbox_writable_path=…`). `just test-db-rm` removes the shared `df-test-postgres` containers.

The `df-test-postgres` crate (a dev-dependency, never linked into a binary) starts one `postgres:17-alpine` container on first use by default, or uses the existing server of `DF_TEST_POSTGRES_URL`, and creates a database per test: `df_test_postgres::migrated_pool(&df_db::MIGRATOR)`. testcontainers has no reaper and does not drop statics at process exit, so the container is marked reusable: all test binaries on the machine share it and it keeps running after the tests. `migrated_pool` migrates a template database once per migration set and clones it per test; templates (`df_tpl_<hash>`) stay on the server. Test databases older than 1 minute (the creation time is in the UUIDv7 of the name) are dropped when a test binary starts and, while tests create databases, at most every 30 s per test process. A database whose pool is still open survives (`DROP DATABASE` without `FORCE`), also across test processes, and test pools keep one connection open for their lifetime. The databases of the last tests of a run stay until the next run. The container name carries the image tag and a config revision (see `crates/df-test-postgres/src/lib.rs`); remove old ones with `docker ps -a --filter name=df-test-postgres` and `docker rm -f`.

### Debug info of the dev profile

`[profile.dev]` in the root `Cargo.toml` keeps line tables only for workspace crates (`debug = "line-tables-only"`) and no debug info for dependencies, which shrinks `target/` to about a third (33 GB to 12 GB after a clean `cargo test --workspace --no-run`) and builds 18 to 31 % faster (clean, warm low crate, warm leaf crate). Panics and `RUST_BACKTRACE` output keep file and line; a debugger sees no local variables. For a debugger session set `CARGO_PROFILE_DEV_DEBUG=true` in that shell (a rebuild of the workspace follows). Bazel and CI keep their own settings.

To measure line coverage across `df-core` and `df-db`:

```bash
cargo llvm-cov --workspace
```

Tests of `df-plugins` and `dark-factory` use prebuilt WebAssembly plugin components and do not build them. Build them first (Bazel sets `FORGEJO_PLUGIN_WASM` / `GITHUB_PLUGIN_WASM` / `TEST_PROBE_WASM` itself):

```bash
cargo build --target wasm32-wasip2 -p forgejo-plugin -p test-probe-plugin -p github-plugin
# The probe without the optional exports `ci` and `contents` (`TEST_PROBE_CORE_WASM` under Bazel):
cargo build --target wasm32-wasip2 --no-default-features -p test-probe-plugin --target-dir target/probe-core
# The probe exporting only `contents` (`TEST_PROBE_CONTENTS_ONLY_WASM` under Bazel):
cargo build --target wasm32-wasip2 --no-default-features --features contents-only -p test-probe-plugin --target-dir target/probe-contents-only
# The probe as an issue tracker without pull requests (`TEST_PROBE_ISSUES_ONLY_WASM` under Bazel):
cargo build --target wasm32-wasip2 --no-default-features --features issues-only -p test-probe-plugin --target-dir target/probe-issues-only
```

With direnv, `cargo` and `rustc` on `PATH` are the Bazel-managed wrappers from `.bazel_env/bin`, which only have the host's standard library. Build the plugins with rustup's toolchain instead, as `just plugins` does: `RUSTC="$(rustup which rustc)" "$(rustup which cargo)" build --target wasm32-wasip2 -p forgejo-plugin -p test-probe-plugin -p github-plugin`.

The `#[ignore]` tests of `df-k8s` need a cluster with a Dark Factory release and the `DF_LIVE_*` variables (`DF_LIVE_RUNTIME_IMAGE` is required); see "Live cluster tests" in `crates/df-k8s/README.md`, which includes a command for the kind cluster of `just e2e-local`.

## 4. Updating `sqlx` Offline Metadata

All compile-time checked queries in `df-db` have their metadata checked into `.sqlx/` so the workspace builds without a live database (e.g. in Bazel and CI).

After adding or changing any `sqlx::query!` / `sqlx::query_as!` macro, regenerate `.sqlx/`:

```bash
export DATABASE_URL="postgres://postgres:postgres@127.0.0.1:5432/dark_factory" # local dev database, kingfisher:ignore
cargo sqlx prepare --workspace -- --all-targets
```

Verify that offline compilation succeeds without `DATABASE_URL`:

```bash
SQLX_OFFLINE=true cargo build --workspace
```

`just sqlx-prepare` runs both steps and installs the pinned `sqlx-cli` first. The pre-commit hook `sqlx-offline` checks `df-db` and `df-e2e` offline whenever their Rust files, migrations or `.sqlx/` are staged, so a commit with stale metadata fails.

## 5. Local Configuration File and Running `dark-factory migrate`

Secrets are referenced via file paths (`*File`), never inline in YAML. To test `dark-factory migrate` locally:

```bash
mkdir -p /tmp/dark-factory-dev
printf "postgres\n" > /tmp/dark-factory-dev/owner-password
printf "app-local-password\n" > /tmp/dark-factory-dev/app-password

cat <<'EOF' > /tmp/dark-factory-dev/config.yaml
instanceName: local-dev
database:
  host: 127.0.0.1
  port: 5432
  database: dark_factory
  user: postgres
  passwordFile: /tmp/dark-factory-dev/owner-password
  schema: dark_factory
  maxConnections: 10
  migrate:
    appRole: dark_factory_app
    manageAppRole: true
    appPasswordFile: /tmp/dark-factory-dev/app-password
sandbox:
  # Required in every configuration, though `migrate` uses none of them.
  runtimeImage: ghcr.io/prskr/dark-factory/runtime:dev
  issuerName: dark-factory-ca-issuer
  readOnlyDataSizeLimit: 10Gi
  gitNetworkTimeoutSeconds: 1800
  sharedDirSizeLimit: 1Gi
  sidecarDefaultResources: {}
runs:
  chatKeepAliveSeconds: 1800
EOF

cargo run -p dark-factory -- --config /tmp/dark-factory-dev/config.yaml migrate
```

### Existing dev database after the harness-images change

The initial migration `20261017000001_initial_schema.sql` was edited in place: `personas.adapter_command` is gone and `projects.adapter_command` is new. `sqlx` stores a checksum per applied migration, so `migrate` on an existing database fails naming `20261017000001`. Either reset the database (`docker compose down -v && docker compose up -d`) or change it once by hand (schema `dark_factory`; adjust it to `database.schema`):

```bash
sum="$(sha384sum crates/df-db/migrations/20261017000001_initial_schema.sql | cut -d' ' -f1)"
docker compose exec -T postgres psql -U postgres dark_factory <<EOF
ALTER TABLE dark_factory.personas DROP COLUMN adapter_command;
ALTER TABLE dark_factory.projects ADD COLUMN adapter_command TEXT[] NOT NULL DEFAULT '{}'::TEXT[];
UPDATE dark_factory._sqlx_migrations SET checksum = decode('$sum', 'hex') WHERE version = 20261017000001;
EOF
```

The checksum is the SHA-384 of the migration file; run the `UPDATE` again after every further edit of that file. Set the adapter command on projects whose image brings its own adapter afterwards (project form, "Adapter command").

## 6. Running the Web UI Locally

The end-to-end suite and the seed data (`just seed` for the e2e fixtures, `just seed-demo` for demo data with tasks in every state) are described in [`demo.md`](demo.md).

`just serve-local` runs the control plane against the compose services without a Kubernetes cluster:

1. starts the compose services (`just db`) and builds the plugin components (`just plugins`),
2. writes the password files, the OIDC client secret, a self-signed agent certificate and an Ed25519 lifecycle event signing key to `target/local-dev/`,
3. runs `migrate` and `serve --no-cluster --demo-flows` with [`dev/config.yaml`](../dev/config.yaml), built with the Cargo feature `dev-tools`.

Open <http://127.0.0.1:8080> and log in at Dex:

| User | Password | Result |
| --- | --- | --- |
| `admin@example.com` | `password` | Member of the groups `board-member` and `admin`: full UI, including the lifecycle event subscriptions of projects |
| `viewer@example.com` | `password` | No role: `403` page |

The flags `--no-cluster`, `--demo-flows` and `--unrestricted-project-subscriptions` exist only in a build with the Cargo feature `dev-tools` (`cargo run -p dark-factory --features dev-tools -- serve --no-cluster`). A default or release build and the Bazel release images have none of them; `cargo clippy --all-targets --all-features` keeps the gated code linted.

`--unrestricted-project-subscriptions` lets project lifecycle event subscriptions use plain `http://` and internal addresses (loopback, private ranges, cluster DNS names), for a test receiver in the same cluster or on the developer machine. The tab "Lifecycle events" of a project shows a warning, and the control plane logs one at startup. Without it, project receiver URLs must be `https://` with a public address.

Limits of `serve --no-cluster` (local development only):

- Every sandbox operation fails, so starting a run fails. Tasks, projects, personas, credentials and `host` allowlist entries can be created and edited.
- Egress allowlist: adding a `cluster-service` entry fails ("Services cannot be checked"), because there is no Kubernetes API to look the Service up.
- Network traffic (`/egress/log`) answers `503 Network traffic unavailable` without `--demo-flows`: without `gateway.headlessService` and gateway pods there is nothing to stream. `--demo-flows` replays scripted events (`--demo-flows=script`, the default: allowed, blocked and open connections, a gap, three runs, one new event every 3 s) or `--demo-flows=bulk` (10,000 events, to see how the page copes with a full buffer). It needs `--no-cluster`.
- Project host icons: the script connects to `intranet.example.com` and `ghcr.io`. Create a credential reference, then a project with repository `https://intranet.example.com/org/df.git`, issue tracker `https://ghcr.io/org/df/issues` and that credential, and reload `/egress/log` (the lookup is built per connection) and `/egress/allowlist`: `intranet.example.com` shows the Forgejo icon and `ghcr.io` the issue icon instead of the GitHub glyph. Without the credential it shows the generic Git icon.
- The agent port (`9443`) and the internal port (`9444`, `PolicyWatch` for the gateway) use the throwaway certificate; no sandbox or gateway connects.
- The health port (`8081`, `/healthz` and `/readyz`, plain HTTP) is next to them; the UI port (`8080`) serves no probes.

Dex cannot add custom claims, so the local configuration reads the role from the `groups` claim: `auth.rolesClaim: groups` and `auth.extraScopes: [groups, offline_access]` (`offline_access` returns a refresh token). Because the top-level `publicUrl` is `http://` on loopback, the session cookie is sent without `Secure`. Plain `http://` is accepted on any host (TLS is the operator's choice, for example the throwaway e2e cluster); on a non-loopback host the control plane logs a startup warning. With an `https://` URL the cookie always carries `Secure`.

```mermaid
sequenceDiagram
    participant B as Browser
    participant C as dark-factory :8080
    participant D as Dex :5556
    participant P as PostgreSQL :5432
    B->>C: GET /tasks
    C-->>B: 303 /login?next=/tasks
    B->>C: GET /login?next=/tasks
    C->>D: GET /.well-known/openid-configuration
    C-->>B: 303 Dex /auth (scope openid profile groups offline_access)
    B->>D: log in (admin@example.com)
    D-->>B: 302 /auth/callback?code
    B->>C: GET /auth/callback
    C->>D: POST /token
    D-->>C: ID token (groups: [board-member, admin])
    C->>P: store session
    C-->>B: 303 /tasks + df_session cookie
```

## Bazel: platforms, cache and images

Day-to-day commands are collected in the [`Justfile`](../Justfile) (`just` lists them; the file also works as a plain command reference).

By default everything builds on the machine that runs Bazel. `--config=rbe` runs build and test actions on BuildBuddy remote execution (below; decision and measurements: [ADR-0058](adr/0058-hermetic-c-toolchain.md)). The same commands work on macOS (arm64) and Linux (amd64, arm64).

| Host | Target platform of `bazel build/test //...` | Images (`//deploy:*_image`) |
|------|---------------------------------------------|------------------------------|
| Linux amd64/arm64 | `//build/platforms:host_musl`: static musl for the host's cpu (`build:linux` in `.bazelrc`) | amd64 + arm64 static musl |
| Linux with `--config=linux-<arch>-musl` (CI) | `//build/platforms:linux_<arch>_musl` | amd64 + arm64 static musl, the host arch reuses the test build |
| macOS arm64 | native macOS | amd64 + arm64 static musl, cross-compiled |

```mermaid
flowchart LR
  src[crates/*] -->|"--platforms (host_musl or linux_&lt;arch&gt;_musl)"| tests[tests, static musl]
  src -->|image_index transition| amd64[linux_amd64_musl]
  src -->|image_index transition| arm64[linux_arm64_musl]
  amd64 --> img[OCI index]
  arm64 --> img
```

The images transition to `linux_amd64_musl` and `linux_arm64_musl`. `host_musl` is a different platform label and therefore a separate configuration: on a Linux host the host arch is compiled twice (tests and image). Setting `--config=linux-amd64-musl` (or `linux-arm64-musl`) for the host's arch makes the test build the image's configuration; CI does this. On a Linux arm64 machine, add `build --config=linux-arm64-musl` to `.bazelrc.user` for the same effect.

- Toolchains: Rust musl toolchains and `toolchains_musl` (`musl-gcc`) for the static musl targets (tests and images), registered first in `MODULE.bazel`. The order matters: rules_rust's default `*-unknown-linux-gnu` toolchains and a C toolchain constrain only cpu and os, so they also match the musl platforms, and Bazel takes the first registered match. Registered first, they link glibc `libstd` with `musl-gcc` and fail with ``undefined reference to `gnu_get_libc_version'``. Exec tools (build scripts, proc-macros) are glibc binaries, because the proc-macros are loaded into the glibc `rustc`; on Linux hosts (amd64, arm64) they are compiled and linked with `zig cc` (`hermetic_cc_toolchain`, glibc 2.28, one static binary of ~50 MB per arch). No `gcc`, `clang`, binutils or system library of the host is used, so a Linux host needs none of them and no `nix-ld` libraries for the C toolchain. macOS hosts use Xcode's clang for local exec tools. Two small patches (`build/patches/`) drop two linker arguments of `rustc` that zig rejects and declare `@zig_sdk//toolchain/linux-amd64` on amd64 Linux hosts too. There is no per-user switch back to the host's compiler (`--extra_toolchains` would also win over `toolchains_musl` for the musl targets); removing the zig registration from `MODULE.bazel` restores the autodetected `gcc`/`clang`.
- Third-party crates whose generated `build.rs` cannot run under Bazel: the `arborium` grammar crates read their C sources through compile-time `env!("CARGO_MANIFEST_DIR")`, which rules_rust bakes as the compile action's sandbox path — gone when the build script runs. `MODULE.bazel` therefore turns their build scripts off (`gen_build_script = "off"` per crate) and links one shared `cc_library` (`build/arborium_grammar_cc.build`) that compiles `grammar/src/parser.c` and the optional `grammar/scanner.c` with the include paths and flags the `build.rs` sets. Plain `cargo` keeps the build scripts. The `cc_library` carries a trailing `-lc` (`linkopts`, Linux only): rustc places the libraries from `link_deps` after its own `-lc` on the static link line, so libc symbols that only a scanner references would otherwise stay unresolved.
- zig keeps its libc build products in `/var/tmp/zig-cache` (`HERMETIC_CC_TOOLCHAIN_CACHE_PREFIX` in `.bazelrc`) and the sandbox makes `/var/tmp` writable (`build:linux` in `.bazelrc`). Without a cache directory the sandbox gives every action an empty one and a full build takes twice as long (measured, ADR-0058). The path is part of the toolchain and must be the same on every machine for shared cache hits; delete the directory to start cold.
- Host tools that tests still call: `file` (`//deploy:images_structure_test`, and the harness `structure_test` targets) and `readelf` from binutils (`//deploy/images/claude-harness:structure_test`, `//deploy/images/opencode-harness:structure_test`). Without them those tests fail.
- Tests only run for the host's arch; the other arch is cross-compiled into the images but not executed.
- `--config=cache` (optional) enables the BuildBuddy remote cache and build event stream. It needs an API key: export `BUILDBUDDY_API_KEY=<key>` (read by the credential helper `build/buildbuddy_credentials.sh`) or put `build:cache --remote_header=x-buildbuddy-api-key=<key>` in `.bazelrc.user` (CI uses the `BUILDBUDDY_ORG_API_KEY` secret). The variable is read when the Bazel client starts; a cached key is kept for `--credential_helper_cache_duration` (default 30 min). `--config=cache-debug` additionally writes `bazel-remote-grpc.log` and `execution_log.binpb.zst` to the workspace root (git-ignored).
- Cache hits are shared between Linux machines of the same arch (the exec tools no longer depend on the host's compiler); under `--config=rbe` between every client, whatever its OS and arch.
- Remote execution on BuildBuddy (`--config=rbe`): see "Remote execution" below.
- The binaries and the plugins in the images are built with `--compilation_mode=opt` whatever the command line says (`optimized` in `build/optimized.bzl`): a `fastbuild` control plane is ~224 MB with debug info, an optimized one ~84 MB. Symbols stay in, so panic backtraces keep function names.
- `//deploy:images_structure_test` (multi-arch index, static ELF check, no debug info in the binaries) only runs on Linux hosts and is skipped on macOS (`//...`; when named explicitly, add `--skip_incompatible_explicit_targets`, as `just release-test` does).
- The Landlock tests of `factory-agent` (`crates/factory-agent/tests/sandbox.rs`, and the Landlock code behind `#[cfg(target_os = "linux")]`) are Linux-only and are not built or run on macOS; the pure ruleset and alias unit tests do run there. On Linux they need a kernel with Landlock ABI 6 (6.12 or newer) and fail with a message naming that requirement without it.
- On macOS with the default case-insensitive APFS volume, the fetch of `@musl_runtime_linux_arm64` (Bootlin tarball, needed by `//deploy/images/claude-harness:layer`) fails with `File "hp70092A" linked from "hp70092a" does not exist`: the archive holds files that differ only in case. `bazel build //...` then fails on that target only; build the other targets explicitly, or use a case-sensitive volume for the output base (`--output_base`), or Linux/CI for the image.
- Database tests start their PostgreSQL through testcontainers (see section 3) and need a local Docker socket. For Podman, point the tests at its socket, for example `build --test_env=DOCKER_HOST=unix:///run/user/501/podman/podman.sock` and `test --sandbox_writable_path=/run/user/501/podman` in `.bazelrc.user` (use your uid instead of `501`); without the writable path the sandbox cannot reach the socket. Anonymous Docker Hub pulls of `postgres:17-alpine` can hit rate limits, then switch the image in `crates/df-test-postgres/src/lib.rs` to a mirror such as `mirror.gcr.io/library/postgres`.
- Base images (`pull` in `MODULE.bazel`) are pinned by digest and fetched with Bazel's downloader, so their manifests and configs land in the repository cache and are not requested again; CI keeps that cache between runs (`repository-cache` of `setup-bazel`). `platforms` limits the fetch to `linux/amd64` and `linux/arm64`, because a registry counts every child manifest as a pull. The Bazel downloader cannot do the anonymous token handshake of `public.ecr.aws` (401); Docker Hub images therefore come from `mirror.gcr.io`, which serves them under the same digests.
- Images go to `ghcr.io/prskr/dark-factory/{control-plane,plugin-forgejo,plugin-github,runtime,test-project}`. The tag is `--//build:version` (default `dev`), which also becomes `df_telemetry::VERSION`; the `release` workflow sets it to the release version (see [`releasing.md`](releasing.md)). Locally: `docker login ghcr.io`, then `just release-push 2026.11.0`.
- The plugin images (`//deploy:plugin_forgejo_image`, `//deploy:plugin_github_image`: `scratch`, one file `/plugin.wasm`) are mounted by the chart as image volumes at `/plugins/<name>`; the control plane image contains no plugin. `bazel run //deploy:dev` pushes them as `plugin-forgejo:dev` and `plugin-github:dev` and passes `plugins.forgejo.image.digest` and `plugins.github.image.digest` to Helm, so a plugin change replaces the control plane pods.
- `.bazelrc.agents` (sandboxed agents) uses no remote cache: BuildBuddy is unreachable from the sandboxes. CI passes `--config=rbe` (which includes `cache`) in its Bazel arguments; the docs, e2e and harness-image workflows pass `--config=cache`.

### Remote execution

Without a flag no action is sent to a remote executor. Decision and measurements: [ADR-0058](adr/0058-hermetic-c-toolchain.md). The worker image is BuildBuddy's public `gcr.io/flame-public/rbe-ubuntu24-04`, pinned by the digest of its multi-arch index; the C toolchain comes from the repository (zig), so the image only supplies a shell, coreutils, `tar`, `file` and the glibc `rustc` needs. Container-backed tests don't run on workers (no container runtime there); running them remotely is [TD-27](tech-debt/TD-27.md).

| Item | Value |
|------|-------|
| `--config=rbe` | Includes `cache` (same API key). Runs actions on BuildBuddy workers (amd64 Linux, Ubuntu 24.04 image pinned by digest in `build/platforms/BUILD.bazel`), `--platforms=//build/platforms:linux_amd64_musl`, 50 jobs. Pins the cpu name and the `layering_check` features, which differ between clients, so that every client computes the same action keys. |
| `--config=rbe-cross` | `rbe` for clients that cannot run amd64 binaries (arm64 Linux, macOS): excludes the tag `no-remote-exec` from build and test. |
| Tag `no-remote-exec` | Tests that need a container runtime or the client's tools run on the client: every test that depends on `df-test-postgres`, the `:test` targets of the harness images, `//contract:buf_lint_test`. |
| `build/check_no_remote_exec.sh` | CI step: fails when a test depends on `df-test-postgres` without the tag. |
| CI | The Bazel jobs of `ci.yaml` and the image jobs of `release.yaml` use `--config=rbe`. Rollback: replace it with `--config=cache` in their `BAZEL_ARGS`. |

Run all tests with remote execution from an amd64 Linux client: `bazel test --config=rbe <socket flags of just bazel-test> //...`; the tagged tests run on the client in the same invocation.

From an arm64 Linux or macOS client: `just bazel-test-rbe [TARGETS]` runs `bazel test --config=rbe-cross` and then the tagged tests on this machine, built for this host.

On macOS use a case-sensitive APFS volume for the output base (`bazel --output_user_root=/Volumes/<volume>/bazel …`): on the default volume the extracted `toolchains_musl` tree loses headers whose names differ only in case and only about half of the actions are shared with Linux clients.

## Sandbox image

`.dark-factory/Containerfile` defines the image of Dark Factory's own sandboxes: Debian Trixie with git, curl, OpenSSH, `jq`, `no-shell-edits` (the Bash hook that blocks shell file edits, copied from its image), the OpenSpec CLI, `helm` and `helm-unittest` (versions as in `multitool.lock.json`, checksums verified) and the Rust toolchain. Bazel is not part of it.

## Pinned linters (`bazel_env` + `rules_multitool`)

`buf`, `buildifier`, `cargo`, `cargo-clippy`, `cargo-deny`, `cargo-machete`, `cargo-nextest`, `editorconfig-checker`, `git-cliff` (release notes), `helm`, `helm-unittest`, `hugo`, `kind`, `kingfisher`, `kube-linter`, `kubeconform`, `lefthook`, `rustc`, `shellcheck`, `jq`, `swc`, `tailwindcss`, `esbuild`, `wasm-tools` (the image test validates the shipped plugin components with it) and `yq` come from Bazel, so the
lefthook hooks use the same versions on every machine. The exceptions run through `npx` and need Node.js and, on first use, network access: the `openspec-validate` hook runs `npx @fission-ai/openspec@<version>` with the version pinned in `.github/workflows/openspec.yaml`, and the `web-typecheck` hook runs `tsc` from `typescript@<version>`, pinned in `lefthook.yml` and `.github/workflows/ci.yaml`. A Renovate regex manager updates both copies of each version in one PR.

| Task | Command |
|------|---------|
| Put the tools on `PATH` (once, needs [direnv](https://direnv.net/)) | `bazel run //:bazel_env && direnv allow` |
| Bump tools to the latest upstream releases | `cargo xtask update-tools` |
| Fail if `multitool.lock.json` is stale | `cargo xtask update-tools --check` |
| Add a tool | add an entry to `TOOLS` in `tools/xtask/src/main.rs` and to `//:bazel_env` |
| Set the OpenCode archive checksums in `MODULE.bazel` after changing `OPENCODE_VERSION` (Renovate runs it as a post-upgrade task) | `cargo xtask update-opencode-checksums` |
| Rewrite `deploy/images/mistral-vibe-harness/requirements.lock` after a Vibe bump (Renovate runs it as a post-upgrade task; needs `pypi.org` and `files.pythonhosted.org`) | `cargo xtask update-mistral-vibe-lock` |
| Check Rust formatting (pinned rustfmt, hermetic) | `bazel build --config=fmt //crates/... //plugins/...` |
| Format protos / lint protos | `bazel run //contract:format` / `bazel test //contract:buf_lint_test` |
| Install git hooks without direnv | `LEFTHOOK_BIN=$PWD/.bazel_env/bin/lefthook .bazel_env/bin/lefthook install` (git hooks use `LEFTHOOK_BIN`) |

`multitool.lock.json` is generated; do not edit it by hand. Set `GITHUB_TOKEN` to avoid API rate limits. Renovate does not manage it: the daily workflow `Update tools` (`.github/workflows/update-tools.yaml`) runs `cargo xtask update-tools` and opens or updates the pull request `chore/update-tools` when the file changed. The run fails when a new release no longer matches its entry in `TOOLS` (for example a dropped platform); then fix the entry and run `cargo xtask update-tools` locally.

## Web assets (TypeScript and Tailwind)

`crates/df-web` serves scripts compiled from `crates/df-web/scripts/*.ts` (one minified `<name>.js` each, by `swc` with `crates/df-web/.swcrc`), a stylesheet compiled from `crates/df-web/styles/input.css` (`tailwindcss`), the third-party scripts Mermaid, htmx (with its SSE extension) and Alpine from the npm packages pinned in `crates/df-web/package.json`, and the editor bundle `editor.js`: the entry `crates/df-web/editor/markdown-editor.ts` and the CodeMirror packages of `package.json`, bundled by `esbuild` into one minified classic script (the one bundled asset; it exposes `window.DfMarkdownEditor` and the Markdown field loads it on demand). None of them is checked in.

| Build | How the assets are built |
|-------|--------------------------|
| Bazel (CI, images, releases) | The genrules `:web_scripts`, `:app_css` and `:editor_bundle` of `//crates/df-web` use the pinned tools (`:editor_bundle` resolves the imports from the `node_modules` tree that `npm_link_all_packages` creates under `bazel-bin`, `NODE_PATH`); `:vendor_scripts` copies the files of the npm packages from `pnpm-lock.yaml`. The build script gets the outputs through `WEB_SCRIPTS`, `TAILWIND_APP_CSS`, `EDITOR_BUNDLE` and `VENDOR_SCRIPTS` and fails if one is missing (`DF_WEB_REQUIRE_ASSETS=1`). |
| Plain `cargo` | `build.rs` runs `swc`, `tailwindcss` and `esbuild` from `PATH` (`SWC_BIN` / `TAILWIND_BIN` / `ESBUILD_BIN` override). Put the pinned versions there with `bazel run //:bazel_env` (see above). A tool that is not found gives a `cargo:warning`; the build succeeds and embeds nothing of that kind. Installing or updating a tool in a `PATH` directory reruns the build script on the next build. The third-party scripts and the CodeMirror packages come from `crates/df-web/node_modules`: run `pnpm install --frozen-lockfile` there (`bazel run //:bazel_env` puts `pnpm` on `PATH`, from `aspect_rules_js`; it switches to the version in `packageManager` itself). Without the third-party scripts the build warns and embeds none of them; the UI does not work. Without `esbuild` or the CodeMirror packages the warning names the missing one and the editor bundle is not embedded: the page has no `data-editor-src`, and the Markdown field stays a text field with its preview. |

`build.rs` sets the cfgs `df_web_scripts`, `df_web_styles`, `df_web_editor` and `df_web_vendor` for the kinds it staged. Tests that read them are ignored without the matching cfg, so `cargo test -p df-web` without the tools or the npm packages passes and lists them as `ignored`. Bazel always provides all four, so `bazel test //crates/df-web/...` runs them. `just serve-local` stops early when `swc` or `tailwindcss` is missing. The tests of the bundle check that it defines `DfMarkdownEditor` and stays below 300 KiB gzip-compressed (level 9).

`esbuild` is pinned in `multitool.lock.json` like the other tools, but it is published only as npm tarballs (`@esbuild/<platform>`): `cargo xtask update-tools` reads the latest version and the `dist.tarball` of each platform package from the npm registry and computes the sha256 of the download (`tools/xtask/src/npm_tool.rs`). The CodeMirror packages (`@codemirror/*`, `@lezer/highlight`) must resolve to one copy of `@codemirror/state`, so Renovate bumps them in one group.

Type check (strict `tsc`, no emit; Node.js needed). Use the version pinned in the `web-typecheck` command of `lefthook.yml`:

```bash
npx --yes -p typescript@<version> tsc -p crates/df-web
```

The `web-typecheck` pre-commit hook and the CI step run the same command. The Alpine API the components use is declared in `crates/df-web/scripts/types/alpine.d.ts`.

The editor entry has its own project, `crates/df-web/editor/tsconfig.json`, which needs the types of the CodeMirror packages: install them first (`pnpm install --frozen-lockfile` in `crates/df-web`, no install script runs), then `npx --yes -p typescript@<version> tsc -p crates/df-web/editor`. CI does both in one step; the hook runs the check when `crates/df-web/node_modules` exists and otherwise prints a message that names the install command and skips it.

## Dependency freshness

New dependencies start on their latest release. `cargo xtask outdated` fails when a requirement in the
root `Cargo.toml` (`[workspace.dependencies]`) or in a member crate excludes the newest stable, non-yanked
crates.io release (for example `tonic = "0.12"` while 0.14 is out). Compatible updates within a requirement
are `cargo update`'s job and are not reported.

| Task | Command |
|------|---------|
| Check all dependencies | `cargo xtask outdated` |
| Check only what is new or changed since a revision (the pre-commit hook) | `cargo xtask outdated --since HEAD` |
| Hold a dependency back on purpose | add `crate-name = "reason"` under `[workspace.metadata.outdated.ignore]` in `Cargo.toml` |

The pre-commit hook `outdated-deps` runs when a `Cargo.toml` is staged. If crates.io cannot be reached it
prints a warning and passes. When you bump the Rust version, change `rust-toolchain.toml` and `versions` in
`MODULE.bazel` together.

### Renovate

Renovate (`renovate.json`) opens the update PRs. It runs self-hosted in `.github/workflows/renovate.yaml`
(daily at 03:17 UTC, or "Run workflow" for a manual run) through `npx` on the runner, not in the official
action's container: the post-upgrade task `bazel mod tidy` needs Bazel and keeps `MODULE.bazel.lock` in
step with Bazel module, Cargo and pnpm updates. The harness adapter is bumped in one PR together with
every copy of its image tag (`deploy/README.md`, "What the harness image is built from"). The run time
falls into the window of the weekly lock file maintenance (before 04:00 UTC on Monday); Rust toolchain
updates change `rust-toolchain.toml` and `RUST_VERSION` in `MODULE.bazel` in one PR. Renovate's npm manager finds `crates/df-web/package.json` and bumps it with `crates/df-web/pnpm-lock.yaml` (Mermaid, htmx, Alpine), next to `deploy/images/claude-harness`; `playwright-rs` leads the group "Playwright": `cargo xtask sync-playwright` sets `deploy/images/playwright-server/package.json` and the Playwright base image in `MODULE.bazel` to its driver version ([Bump Playwright](demo.md#bump-playwright)); the e2e suite covers the SSE behavior an htmx bump can change.

| Setting | Required | Default | Effect |
|---|---|---|---|
| secret `RENOVATE_TOKEN` | yes | none | Fine-grained PAT with read and write access to contents, pull requests, issues and workflows; renew it before it expires. A GitHub App installation token does not work (it expires after one hour), and neither does `GITHUB_TOKEN` (pull requests it opens trigger no CI runs). |
| `RENOVATE_VERSION`, `PNPM_VERSION` (workflow `env`) | yes | pinned | Renovate and pnpm versions on the runner; Renovate bumps them itself (`customManagers:githubActionsVersions`). |
| `RENOVATE_ALLOWED_COMMANDS` (workflow `env`) | yes | `["^bazel mod tidy$"]` | Commands `postUpgradeTasks` may run; extend it together with `renovate.json`. |
