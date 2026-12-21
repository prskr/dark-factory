# ADR-0083: Harness images bring their own C runtime

- **Status:** Accepted (change `mistral-vibe-harness`)
- **Date:** 2026-12-18
- **Related:** [ADR-0022](0022-project-images-runtime-volume-no-warm-pools.md), [ADR-0058](0058-hermetic-c-toolchain.md)

## Context

A harness image is mounted read-only at `/opt/harness/<name>` in a project image that we do not control. The project image can be glibc or musl, old or new, amd64 or arm64.

Since change `iter3-opencode-harness`, the Claude Code and OpenCode images ship their binaries patched with patchelf: the ELF interpreter and RUNPATH point to a musl runtime under the image's `lib/`. There is no launcher. This rule was written only in that change's design (D6). Two forces are behind it:
- a launcher breaks programs that re-execute themselves;
- `LD_LIBRARY_PATH` leaks into the tools the agent runs.

Mistral Vibe is Python with Rust extensions. Its official wheels are manylinux (glibc) for amd64 and arm64. Its musllinux wheels exist only for amd64. The spike found that RUNPATH is not enough for Python: the libraries of `dlopen`ed extension modules (`libgcc_s` of `pydantic-core`) came from the host.

## Decision

Every harness image brings the complete C runtime of its programs under its own `lib/`: musl, or glibc when the upstream ships only glibc builds for some architecture.

- **Executables** get their interpreter and a library path pointing to that `lib/`.
  - New images use DT_RPATH (`patchelf --force-rpath`). DT_RPATH also applies to the libraries of `dlopen`ed modules; DT_RUNPATH does not.
  - The existing musl images (Claude Code, OpenCode) keep DT_RUNPATH. Their tests pass with it. They move to DT_RPATH when a library loaded with `dlopen` needs it.
- **A glibc runtime** comes from pinned Debian packages (checksummed).
  - It includes `libresolv`, `libnss_files` and `libnss_dns`. Since glibc 2.34 the latter two are stubs and libc and `libresolv` carry the DNS and files lookups.
  - A module that the project image's `/etc/nsswitch.conf` names but the image does not ship (`systemd`, `sss`, …) must not be loaded from the project image. The image's tests check this on a foreign glibc (Fedora). If one is loaded, the image ships it, or pins the lookups to `files dns`.
- **No launcher,** and no `LD_LIBRARY_PATH`, `PYTHONHOME`, `PYTHONPATH` or similar variables. A program must find its own files relative to its executable.
- **Tests:** every new harness image has an ACP test in a Debian, a foreign glibc and an Alpine project image, run in CI on amd64 and arm64. The existing images get the same matrix when they next change; today their ACP tests run on amd64 only.

## Consequences

- Upstream glibc builds (manylinux wheels, gnu Python) can be used as they are, on both architectures, without building native code from source.
- Images get bigger (Vibe: ~126 MB gzipped per architecture), and each glibc image carries its own copy of glibc. We must update the pinned glibc for security fixes, like the musl runtime.
- The C runtime is fixed at build time, so the project image cannot break the harness. A locale or `iconv` charset that the image does not ship does not work (only `C.UTF-8` is built in).
- The image path is compiled into the executables; the mount path cannot change without a rebuild.

## The pinned glibc runtime (Mistral Vibe image)

Debian 13 (trixie) packages from snapshot.debian.org, declared as `http_file` in `MODULE.bazel` and extracted by `deploy/images/glibc.bzl`; the sha256 of every file is verified at fetch. The NSS modules ship because Fedora's `nsswitch.conf` names them (spike task 1.2), libcap2 because all three need it.

| Package | Version | Snapshot archive | sha256 amd64 | sha256 arm64 |
|---|---|---|---|---|
| libc6 | 2.41-12+deb13u5 | 20261114T144101Z | `b59b0625cd1a791375d40dab23a4d5d3d0641e3d0a773501becdc3725b7f99cf` | `0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5` |
| libgcc-s1 | 14.2.0-19 | 20250315T204837Z / 20250317T031857Z | `3c71917b490d1a17aed43196a2787a256ecf060526cdb20216a74bedc061b150` | `1108bc87879833d6d9a145f22a4a15cddb34e065b4b5f4b97bee586adbac2851` |
| libstdc++6 | 14.2.0-19 | 20250315T204837Z / 20250317T031857Z | `ab1fa05837aa7a92aae748fd07a18a35f7d18bb4a71c4724fe2bbf0e32089de0` | `6669b0c52a2e7c6af9adfdabce3ff6e286065cdfbc7b85280862b5f799daebee` |
| libnss-myhostname | 257.13-1~deb13u1 | 20260503T204801Z | `5b7ac96d265e0645f2c550ee04567f3653aa4461af71fbe0fe661a96ebda5489` | `62c8f8210538c821ae96edd0b21325932441097575d1ffc408ddbe304ebeb95c` |
| libnss-resolve | 257.13-1~deb13u1 | 20260503T204801Z | `1fa3ee1c0a6951aa2a8dec9f3cc5d2021e6ead9df8fcd15508f63d33a6d037b3` | `9c425b2e52d2dbeeca0c9896e698a0772ce75eb1413a17718b3ed57a36641149` |
| libnss-systemd | 257.13-1~deb13u1 | 20260503T204801Z | `65ed2eef4be298827d7f0453b023241db0e0620f8b5581a46d97279d0d8d233b` | `13e8ced686b74b8b3017cdcc6c9f584c9e3b910f5399784b5de96e1e909d997b` |
| libcap2 | 2.75-10+deb13u1+b3 | 20260713T143636Z | `89fc4d34fc7a28ad6f0fcd0c561ab253b9dedf6f77f5a000b47c276c8295bf67` | `863aa5b9cdf6f80010b48982d4639126b09a89eeef2c0c5c7be226297c811581` |

## Alternatives considered

- **musl only (build glibc-only native code from source for musl):** rejected. For Vibe it means building Rust extensions with maturin for arm64 at every weekly release.
- **A launcher that starts the loader with the program as its argument:** rejected. Programs that re-execute `sys.executable` or `process.execPath` then start the loader without a program.
- **`LD_LIBRARY_PATH`:** rejected. It leaks into every tool the agent runs and breaks them in glibc/musl mismatches.
- **PyInstaller-style bundles:** rejected. The bootloader sets `LD_LIBRARY_PATH` for itself.
- **Requiring glibc in project images:** rejected. Alpine project images would lose the harness.
