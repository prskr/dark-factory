# Mistral Vibe harness image (spike prototype, DF-106)

Not wired into Bazel, CI, Helm or release. Report: artifact `vibe-image-spike.md` of task DF-106.

The image is one prefix, `/opt/harness/mistral-vibe`: python-build-standalone (gnu), the hash-locked
`mistral-vibe` wheels (`requirements.lock`) and a glibc runtime in `lib/`. `python3.13` has its
interpreter set to `<prefix>/lib/ld-linux-*.so` and a **DT_RPATH** (not RUNPATH) of `<prefix>/lib`,
as `deploy/images/musl.bzl` does for musl. No launcher, no `LD_LIBRARY_PATH`, no `PYTHONHOME`.

## Build and test

```bash
# amd64; DOWNLOADS holds the pinned tarball (SHA256 in build.sh) and wheels-amd64/
PREFIX=/opt/harness/mistral-vibe DOWNLOADS=... GLIBC_LIBDIR=... PATCHELF=... HOST_PYTHON=... \
  deploy/images/mistral-vibe-harness/build.sh amd64 <out>
deploy/images/mistral-vibe-harness/test.sh /opt/harness/mistral-vibe [<project image>]
```

`GLIBC_LIBDIR`: `dpkg-deb -x libc6_*.deb libgcc-s1_*.deb libstdc++6_*.deb <dir>` of the pinned Debian
packages of the architecture, then the `lib/<triplet>` directory (and `usr/lib/<triplet>` for
libstdc++).

## Lock

```bash
pip download --only-binary=:all: --python-version 3.13 --implementation cp --abi cp313 --abi abi3 \
  --abi none --platform manylinux_2_28_<arch> --platform manylinux_2_17_<arch> \
  --platform manylinux2014_<arch> -d wheels-<arch> mistral-vibe==<version>
```

Run it for `x86_64` and `aarch64`, then write `name==version --hash=sha256:<amd64> --hash=sha256:<arm64>`
per wheel (the hash of the pure-Python wheel is the same for both). Both architectures resolve to the
same 97 pins.

## Bazel sketch

- `MODULE.bazel`: `VIBE_VERSION = "3.2.4"`, `PBS_RELEASE`, `PBS_PYTHON`; `http_archive` of the two
  python-build-standalone tarballs and of the Debian `libc6`, `libgcc-s1`, `libstdc++6` packages
  per architecture, each with `sha256` (like `musl_runtime_linux_*`). `check_versions.sh` reads
  `VIBE_VERSION` like `OPENCODE_VERSION`, and compares it with `requirements.lock` and the harness
  image tag.
- `requirements.lock` with `--hash`: `rules_python` `pip.parse` with `experimental_index_url` off and
  `requirements_lock` per platform, or a genrule that runs `pip install --require-hashes --target`
  with the wheels as `http_file` inputs (hermetic, no index access).
- `patched_binary` in `musl.bzl` generalizes with a `runtime` argument (`musl`/`glibc`: loader name,
  `--force-rpath`). A `python_prefix` genrule runs `build.sh` steps and yields a tree artifact for
  `image_layer`.
- Renovate: a `customManagers` regex on `VIBE_VERSION` (datasource `pypi`, `mistral-vibe`) and one
  on `PBS_RELEASE` (github-releases); the lock needs a post-upgrade command that reruns the lock
  script, or Renovate's `pip_requirements` manager on `requirements.lock`.
