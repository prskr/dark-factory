# ADR-0083: Harness images bring their own C runtime

- **Status:** Proposed (change `mistral-vibe-harness`)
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

## Alternatives considered

- **musl only (build glibc-only native code from source for musl):** rejected. For Vibe it means building Rust extensions with maturin for arm64 at every weekly release.
- **A launcher that starts the loader with the program as its argument:** rejected. Programs that re-execute `sys.executable` or `process.execPath` then start the loader without a program.
- **`LD_LIBRARY_PATH`:** rejected. It leaks into every tool the agent runs and breaks them in glibc/musl mismatches.
- **PyInstaller-style bundles:** rejected. The bootloader sets `LD_LIBRARY_PATH` for itself.
- **Requiring glibc in project images:** rejected. Alpine project images would lose the harness.
