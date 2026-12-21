# build-pipeline Specification

## Purpose

Defines how Dark Factory's binaries, plugin components and images are built from one source of truth, and how a developer deploys a dev instance in one step.

## Requirements

### Requirement: Cargo workspace stays the source of truth
Crates and dependencies SHALL be declared only in Cargo manifests; Bazel SHALL derive third-party dependencies from `Cargo.lock`. Rust code, including generated Rust code, SHALL build with `cargo build` and be resolved by rust-analyzer without Bazel. `cargo build`, `cargo test --workspace` and `cargo clippy --all-targets` SHALL pass without Bazel. Apart from code generators for Rust code (`protoc`), they SHALL NOT need non-Rust tools. Compiled web assets are exempt (see `web-asset-build`).

#### Scenario: Dependency added in Cargo
- **WHEN** a developer adds a dependency to a crate's `Cargo.toml` and repins
- **THEN** the Bazel build uses it without hand-written Bazel dependency entries

#### Scenario: Plain cargo without asset tools
- **WHEN** `cargo test --workspace` runs on a machine with `protoc` but without Bazel and without the web asset tools on `PATH`
- **THEN** the build and every test that does not need compiled web assets pass

### Requirement: Static amd64 binaries from macOS
`dark-factory`, `factory-agent` and `fake-acp-agent` SHALL build as statically linked `x86_64-unknown-linux-musl` executables on arm64 macOS and on amd64 Linux.

#### Scenario: Runtime binary is static
- **WHEN** `factory-agent` is built for the image
- **THEN** `file` reports a statically linked x86-64 ELF executable

### Requirement: Plugin components
The Forgejo and GitHub plugins SHALL build as WebAssembly components for `wasm32-wasip2` that validate against world `darkfactory:integrations/forge@0.1.0`.

#### Scenario: Component targets the forge world
- **WHEN** a plugin target is built
- **THEN** the host reports the capabilities `pull-requests` and `issues` when loading it

### Requirement: Images
The build SHALL produce: the control plane image (only the `dark-factory` binary, no plugin components), one image per plugin (only `/plugin.wasm`, an optimized build of the component, usable as an image volume, with an image index for `linux/amd64` and `linux/arm64`), the runtime image (only `factory-agent`, `hooks-empty/` and the read-only `gitconfig`, usable as an image volume at `/opt/factory`) and a test project image (git, shell, glibc, `fake-acp-agent`).

#### Scenario: Runtime image content
- **WHEN** the runtime image is inspected
- **THEN** it contains `/factory-agent`, an empty `/hooks-empty/` directory and `/gitconfig`, and nothing else

#### Scenario: Plugin image content
- **WHEN** the Forgejo or the GitHub plugin image is inspected
- **THEN** it contains `/plugin.wasm` and nothing else, the file is smaller than 1 MiB and the host reports capabilities `pull-requests` and `issues` when loading it

#### Scenario: Control plane image without plugins
- **WHEN** the control plane image is inspected
- **THEN** it contains no `.wasm` file

### Requirement: One-step dev deploy
A single Bazel target SHALL build all images, including the plugin images, push them to the configured registry, and run `helm upgrade --install` of the chart into the dev namespace with the pushed image digests.

#### Scenario: Deploy after a code change
- **WHEN** a developer runs the deploy target after changing control plane code
- **THEN** the control plane Deployment rolls out with the new image digest and the `migrate` Job runs first

#### Scenario: Deploy after a plugin change
- **WHEN** a developer runs the deploy target after changing `plugins/forgejo`
- **THEN** the release references the new Forgejo plugin image digest and the control plane pods are replaced

### Requirement: Claude Code harness image
The repository SHALL provide a harness image for the `claude-code` harness with no base (`scratch`) that, used as an image volume, holds the ACP adapter `@agentclientprotocol/claude-agent-acp`, Node.js at `bin/node` and the Claude Code CLI at `bin/claude`, both with their ELF interpreter and library path set to the musl loader and libraries bundled under `lib/`, so that the adapter runs in a project image without Node.js. The image SHALL contain no launcher.

#### Scenario: Adapter from the volume
- **WHEN** the image is mounted at `/opt/harness/claude-code` in a project image that has no Node.js
- **THEN** `/opt/harness/claude-code/bin/node /opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js` completes an ACP `initialize` handshake

#### Scenario: Alpine and glibc project images
- **WHEN** the image is mounted in an Alpine and in a Debian project image
- **THEN** the handshake succeeds in both

#### Scenario: Interpreter in the volume
- **WHEN** the image is inspected
- **THEN** `bin/node` and `bin/claude` request the interpreter `/opt/harness/claude-code/lib/ld-musl-<arch>.so.1` and every library they need is in `lib/`

#### Scenario: Glibc fallback
- **WHEN** the static-musl approach was rejected in the spike (design D2)
- **THEN** the image is built against glibc, and the reference documentation names glibc as a requirement of project images

### Requirement: Reference Claude Code project image
The repository SHALL provide a reference project image with git, bash, curl, CA certificates and OpenSSH client that runs as UID 1000 with `/workspace` as working directory, and contains neither Node.js nor the ACP adapter.

#### Scenario: Non-root user
- **WHEN** the image is inspected
- **THEN** its configured user is UID 1000

#### Scenario: No harness inside
- **WHEN** the image is inspected
- **THEN** `node` and `claude-agent-acp` are absent

### Requirement: Reference images are checked and published
CI SHALL build the harness image and the reference project image and run their structure checks for every pull request that changes either; a release SHALL push both for `linux/amd64` and `linux/arm64` to `ghcr.io/prskr/dark-factory/claude-harness` (tagged with the adapter version) and `ghcr.io/prskr/dark-factory/claude-project` (tagged with the release version). A release SHALL NOT push a `latest` tag of either image.

#### Scenario: Broken harness image in a pull request
- **WHEN** a pull request changes the image build so that `bin/node` or `bin/claude` is missing, not executable or requests another interpreter
- **THEN** the CI job fails

#### Scenario: Release
- **WHEN** release `2026.11.0` has finished
- **THEN** `claude-harness:<adapter version>` and `claude-project:2026.11.0` exist for amd64 and arm64, and neither image has a tag `latest` written by the release

### Requirement: Lint rules have one source
Lint levels SHALL be declared only in the Cargo manifests (`[workspace.lints]` and the crates' `[lints]`) and in `clippy.toml`. The Bazel lint run SHALL apply the same lints as `cargo clippy --all-targets --all-features` to every Rust library, binary and test of the workspace, including integration tests under `tests/`. Code outside the Cargo workspace (`tools/xtask`) SHALL be linted by the pre-push hook.

#### Scenario: Lint added in the workspace manifest
- **WHEN** a lint is set to `deny` in `[workspace.lints.clippy]` and code violates it
- **THEN** both `cargo clippy --all-targets --all-features` and `bazel build --config=lint //crates/... //plugins/...` fail, without any change to `.bazelrc`

#### Scenario: Forbidden unsafe code under Bazel
- **WHEN** a crate contains an `unsafe` block
- **THEN** the Bazel build of that crate fails

#### Scenario: Integration test without Bazel target
- **WHEN** a file `tests/<name>.rs` is added to a crate without a Bazel test target
- **THEN** the repository check fails and names the file

#### Scenario: Crate without workspace lints
- **WHEN** the `Cargo.toml` of a member under `crates/` does not inherit the workspace lints, or a Rust target in a member's `BUILD.bazel` has no lint configuration
- **THEN** the repository check fails and names the crate or target

#### Scenario: Plugin lints differ from the workspace
- **WHEN** a plugin's `[lints.rust]` or `[lints.clippy]` lacks a workspace lint or sets it to a different level (`unsafe_code` only has to be present)
- **THEN** the repository check fails and names the plugin and the lint

### Requirement: File length check
A portable check (`cargo xtask`, run by the pre-commit hook and CI) SHALL fail for a source file longer than 1,500 lines unless the file is on an allowlist in the root `Cargo.toml` with a reason. An allowlist entry for a missing file or a file within the limit SHALL fail the check.

#### Scenario: Oversized file
- **WHEN** a tracked source file grows past 1,500 lines and is not on the allowlist
- **THEN** the check fails and prints the file and its line count

#### Scenario: Stale allowlist entry
- **WHEN** an allowlisted file shrinks to 1,500 lines or fewer
- **THEN** the check fails and asks to remove the entry

### Requirement: Test name check
A portable check (`cargo xtask`, run by the pre-commit hook and CI) SHALL fail for a test whose name contains a review finding, review round or tech-debt ID as a `_`-separated word: `finding`, `r<n>`, `round<n>` or `td<n>`. The check is a heuristic; whether a name describes behavior is left to review.

#### Scenario: Test named after a review finding
- **WHEN** a test function is named `test_review_r12_…`, `test_finding_3_…` or `test_td41_…`
- **THEN** the check fails and names the test

### Requirement: OpenCode harness image
The repository SHALL provide a harness image for the `opencode` harness with no base (`scratch`) for amd64 and arm64 that, used as an image volume, holds the pinned OpenCode release binary at `bin/opencode`, with its ELF interpreter and library path set to the musl loader and libraries bundled under `lib/`, so that it starts without a launcher and `opencode acp` runs in a project image without them. The release archive SHALL be checksum-verified at build time.

#### Scenario: Interpreter in the volume
- **WHEN** the image is inspected
- **THEN** `bin/opencode` requests the interpreter `/opt/harness/opencode/lib/ld-musl-<arch>.so.1` and every library it needs is in `lib/`

#### Scenario: ACP from the volume
- **WHEN** the image is mounted at `/opt/harness/opencode` in a project image without musl
- **THEN** `/opt/harness/opencode/bin/opencode acp` completes an ACP `initialize` handshake and a `session/new`

#### Scenario: Version copies agree
- **WHEN** the OpenCode version in the image build differs from the default image tag in the instance configuration, the chart values or the reference documentation
- **THEN** the version check fails

### Requirement: Hermetic C toolchain for Linux exec tools
On Linux amd64 and arm64 hosts, Bazel SHALL compile and link exec tools (build scripts, proc-macros) with a C toolchain that the module pins by version and checksum, that brings its own libc and that needs no shared library of the host (ADR-0058). The compiler, linker and libraries of the host SHALL NOT be used for them. macOS hosts MAY keep the host's toolchain. Tested and shipped Linux artifacts remain static musl.

#### Scenario: Linux host without a C compiler
- **WHEN** `bazel test //...` runs on a Linux host (amd64 or arm64) that has no `gcc`, `cc`, `clang` or binutils on `PATH`
- **THEN** the build passes and every test passes that needs neither a container runtime, nor Landlock, nor the host's `file` and `readelf` (`//deploy:images_structure_test` calls `file`; `//deploy/images/claude-harness:structure_test` and `//deploy/images/opencode-harness:structure_test` call `file` and `readelf`)

#### Scenario: Host with the gold linker
- **WHEN** `bazel build //...` runs on a Linux host whose default `ld` is gold
- **THEN** no action prints the gold linker deprecation warning

#### Scenario: Shared cache between different Linux hosts
- **WHEN** two Linux hosts of the same arch with different system compilers build the same commit with the same remote cache
- **THEN** the second build reuses the exec tool actions of the first from the cache

#### Scenario: Static targets unchanged
- **WHEN** `factory-agent` is built for the runtime image after the toolchain change
- **THEN** `file` still reports a statically linked ELF executable and `//deploy:images_structure_test` passes

### Requirement: Remote execution configuration
The repository SHALL provide a Bazel configuration `rbe` that runs build and test actions on BuildBuddy remote execution with a Linux execution platform, targeting the workers' arch. With it, no action SHALL depend on the client's C toolchain, and the client MAY be Linux or macOS. Tests that need a container runtime SHALL run on the client; clients that cannot run the target binaries exclude them. Without `--config=rbe`, builds SHALL keep running locally.

#### Scenario: Build from a macOS client
- **WHEN** `bazel build --config=rbe //...` runs on an arm64 macOS client with a valid BuildBuddy API key
- **THEN** the build succeeds and the exec tools are built and run on the remote Linux workers

#### Scenario: Same results from different clients
- **WHEN** the same commit is built with `--config=rbe` from a Linux client and then from a macOS client
- **THEN** the second build is fully served from the cache

#### Scenario: Default stays local
- **WHEN** `bazel build //...` runs without `--config=rbe`
- **THEN** no action is sent to a remote executor

#### Scenario: Container-backed tests on the client
- **WHEN** `bazel test --config=rbe //...` runs on an amd64 Linux client with a container runtime
- **THEN** the tests tagged `no-remote-exec` (every test that depends on `df-test-postgres`, the `:test` targets of the two harness images, which need a container runtime, and `//contract:buf_lint_test`) run on the client and pass, and every other test runs on the remote workers

#### Scenario: Tests from an arm64 or macOS client
- **WHEN** `bazel test --config=rbe-cross //...` (`rbe` plus the exclusion of the tag `no-remote-exec` from build and test) runs on an arm64 Linux or a macOS client
- **THEN** the test binaries are built for amd64 Linux and every selected test runs and passes on the remote workers

#### Scenario: One command for all tests on an arm64 Linux client
- **WHEN** a developer runs `just bazel-test-rbe` on an arm64 Linux machine with a container runtime, and the spike showed the recipe is faster than `just bazel-test` there (design D4)
- **THEN** every test, including the database tests, runs once and passes, without the developer passing any tag filter

### Requirement: CI and releases on remote execution
The Bazel jobs of the CI workflow and of the release workflow SHALL use the `rbe` configuration, provided the spike showed that both workflows pass with it and that the CI job is not slower than with the remote cache alone (design D6). Otherwise they SHALL keep the remote cache configuration.

#### Scenario: Pull request build
- **WHEN** the CI workflow runs for a pull request
- **THEN** its Bazel job builds and tests `//...` with `--config=rbe`, and the database tests run on the GitHub runner

#### Scenario: Release
- **WHEN** a release is started
- **THEN** its image jobs build, test and push the images with `--config=rbe`

#### Scenario: Remote execution rejected in the spike
- **WHEN** the spike showed a failing workflow or a slower CI job with `--config=rbe`
- **THEN** both workflows keep `--config=cache`, and the ADR records the measurements

### Requirement: Pinned linker for plain cargo
Plain `cargo` builds for the `aarch64-unknown-linux-gnu` host target SHALL link with lld: the `rust-lld` that ships with the pinned Rust toolchain, selected through the linker driver `.cargo/cc-lld.sh` (design D5, ADR-0058; `x86_64-unknown-linux-gnu` already links with it by default). The driver SHALL fall back to plain `cc` when the toolchain has no `rust-lld`, and when `cc` resolves into `/nix/store`. `cargo build --workspace` SHALL pass in all cases.

#### Scenario: Linking with lld
- **WHEN** `cargo test --workspace --no-run` runs on an aarch64 Linux host
- **THEN** the test binaries are linked by lld (`readelf -p .comment` names LLD)

#### Scenario: rust-lld missing
- **WHEN** the Rust toolchain has no `rust-lld` and `cargo build --workspace` runs on an aarch64 Linux host
- **THEN** the build passes with the default linker

#### Scenario: Nix C compiler
- **WHEN** `cc` resolves into `/nix/store` and `cargo test --workspace` runs on an aarch64 Linux host
- **THEN** the test binaries are linked through the Nix `ld` wrapper, which adds the RUNPATH of the store libraries that lld would bypass, and start (they find `libssl.so.3`)

### Requirement: Checked queries in the storage crate
Production code of `df-db` SHALL run SQL only through compile-time checked query macros. A runtime query (a function or `Executor` method in `disallowed-methods` of `clippy.toml`) SHALL fail `cargo clippy --all-targets --all-features -- -D warnings` and the Bazel lint run unless the function that holds it carries an `expect` of `clippy::disallowed_methods`. Test code SHALL stay exempt.

#### Scenario: Runtime query in a new function of an existing file
- **WHEN** a new production function in `df-db/src/requests.rs` calls `sqlx::query_scalar("...")` without an `expect` on that function
- **THEN** both `cargo clippy --all-targets --all-features -- -D warnings` and `bazel build --config=lint //crates/df-db/...` fail and name the call

#### Scenario: Checked macro
- **WHEN** a production function of `df-db` runs its SQL through `sqlx::query!`, `query_as!` or `query_scalar!`
- **THEN** the lint run passes without any attribute on that function

#### Scenario: Hidden query function
- **WHEN** production code of `df-db` calls `sqlx::__query_with_result` or `sqlx::__query_scalar_with_result` directly
- **THEN** the lint run fails as for any other runtime query

#### Scenario: Stale opt-out
- **WHEN** a function carries an `expect` of `clippy::disallowed_methods` but runs no runtime query
- **THEN** the lint run fails on the unfulfilled `expect` until it is deleted

#### Scenario: Dynamic SQL
- **WHEN** a `df-db` function runs SQL text built at runtime (DDL with validated identifiers) and carries an `expect` of `clippy::disallowed_methods`
- **THEN** the lint run passes

#### Scenario: Test fixtures
- **WHEN** test code of `df-db` (`#[cfg(test)]` modules) runs a runtime query
- **THEN** the lint run passes

### Requirement: Tech-debt register check
A portable check (`cargo xtask`, run by the pre-commit hook and CI) SHALL fail when an entry in `docs/tech-debt/` has invalid front matter, an unknown severity, a body without a fix, or a path that does not exist, when an entry's file name has a leading zero, and when `NEXT_ID` is not above every ID.

#### Scenario: Entry names a removed file
- **WHEN** a change deletes or renames a file that an entry lists in its paths
- **THEN** the check fails and names the entry and the path

#### Scenario: Leading zero in the file name
- **WHEN** the register holds `TD-05.md`
- **THEN** the check fails and names the file

#### Scenario: Counter not above every ID
- **WHEN** `NEXT_ID` holds 134 and the register holds `TD-134.md`
- **THEN** the check fails and names `NEXT_ID`

### Requirement: Tech-debt lookup
A lookup SHALL list the entries whose paths match given files, the files changed since a revision, or the paths an OpenSpec change names, from the repo root or with the crate name. For a change, it SHALL fail while a matching entry is not mentioned by the change.

#### Scenario: Lookup for a changed file
- **WHEN** an entry lists `crates/df-db/src/` and a branch changes `crates/df-db/src/runs/tests.rs`
- **THEN** the lookup with `--since main` prints that entry's ID, title and the matching path

#### Scenario: Change that does not address an entry
- **WHEN** an OpenSpec change names `factory-agent/src/tests/connection.rs` in an artifact, an entry lists `crates/factory-agent/src/tests/connection.rs`, and no artifact of the change mentions the entry's ID
- **THEN** the lookup with `--change` fails and lists the entry in the error

#### Scenario: Change that addresses an entry
- **WHEN** the same change names the entry's ID in its proposal, as fixed or as out of scope
- **THEN** the lookup with `--change` succeeds

#### Scenario: Lookup without a hit
- **WHEN** no entry lists a changed file or a directory above it
- **THEN** the lookup prints nothing and succeeds

### Requirement: Mistral Vibe harness image
The repository SHALL provide a `scratch` harness image for `mistral-vibe`, for amd64 and arm64, that holds at its root a CPython (python-build-standalone, gnu), the hash-locked wheels of the pinned `mistral-vibe` release, precompiled byte code, the glibc runtime it needs in `lib/` and the entry point `bin/vibe-acp`, and no `opt/` directory. It SHALL contain no launcher and no `vibe-rs` binary. Every download SHALL be checksum- or hash-verified at build time.

#### Scenario: ACP from the volume on glibc and musl images
- **WHEN** the image root is mounted at `/opt/harness/mistral-vibe` — as df-k8s mounts the image volume in a sandbox — in a Debian and in an Alpine project image, on amd64 and on arm64
- **THEN** `/opt/harness/mistral-vibe/bin/vibe-acp` completes an ACP `initialize` handshake and a `session/new`

#### Scenario: Wheel not in the lock
- **WHEN** a wheel's hash differs from `requirements.lock`, or a dependency is missing from it
- **THEN** the image build fails

#### Scenario: Image content
- **WHEN** the image is inspected
- **THEN** it holds `bin/vibe-acp`, `bin/python3.13` and the glibc loader in `lib/` at its root and no `opt/` directory, a `sitecustomize.py` in its own `site-packages` that adds the CA in `DF_HARNESS_CA_FILE`, byte code for every module, and no `vibe/_bin/vibe-rs`, Tk, IDLE, test suite or `pip`; and every entry's modes let the non-root sandbox user (the pod's `run_as_user`) use it: read for others on every entry, execute for others on directories and executables, no write for group or others

### Requirement: Mistral Vibe interpreter bound to the image
The interpreter of the Mistral Vibe harness image SHALL request the glibc loader in its own `lib/` and carry a DT_RPATH (not DT_RUNPATH) of that `lib/`. `lib/` SHALL hold at least the loader, `libc`, `libm`, `libpthread`, `libdl`, `libutil`, `librt`, `libresolv`, `libnss_files`, `libnss_dns`, `libgcc_s` and `libstdc++` from pinned Debian packages, so no library and no NSS module comes from the project image.

#### Scenario: Interpreter and library path
- **WHEN** the image is inspected
- **THEN** `bin/python3` requests the interpreter `/opt/harness/mistral-vibe/lib/ld-linux-<arch>.so.<n>`, has a DT_RPATH `/opt/harness/mistral-vibe/lib` and no DT_RUNPATH, and every library it or an extension module needs is in `lib/`

#### Scenario: Native imports only from the image
- **WHEN** the interpreter imports every native extension module of the image in a Debian project image with `LD_DEBUG=libs`
- **THEN** every shared library it loads is below `/opt/harness/mistral-vibe`

#### Scenario: Name resolution on Alpine
- **WHEN** Vibe resolves the gateway host in an Alpine project image
- **THEN** the lookup succeeds through the image's `libnss_dns` and `libresolv`

#### Scenario: Lookups on a foreign glibc
- **WHEN** the interpreter resolves a host name and the current user's name in a `fedora:latest` project image with `LD_DEBUG=libs`
- **THEN** both lookups succeed, and every NSS module it loads is below `/opt/harness/mistral-vibe`

### Requirement: Mistral Vibe harness image built and published
CI SHALL build the Mistral Vibe harness image and run its structure and ACP tests for every pull request that changes it, and a release SHALL push it for `linux/amd64` and `linux/arm64` to `ghcr.io/prskr/dark-factory/mistral-vibe-harness`, tagged with the Vibe version and without a `latest` tag. A version check SHALL fail when the copies of the Vibe version disagree.

#### Scenario: Published with the Vibe version
- **WHEN** release `2027.1.0` runs with Vibe 3.2.4 pinned
- **THEN** `mistral-vibe-harness:3.2.4` exists for amd64 and arm64 and has no tag `latest` written by the release

#### Scenario: Version copies agree
- **WHEN** the Vibe version in `MODULE.bazel` differs from `requirements.lock`, the default image tag in the instance configuration, the chart values or the reference documentation
- **THEN** the version check fails
