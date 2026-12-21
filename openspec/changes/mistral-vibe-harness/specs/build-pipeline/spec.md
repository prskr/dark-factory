## ADDED Requirements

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
