# Mistral Vibe harness image

The agent harness of the `mistral-vibe` persona runs as `vibe-acp` from this image: one prefix
whose content sits at the **image root** — python-build-standalone (gnu), the hash-locked
`mistral-vibe` wheels (`requirements.lock`) and a glibc runtime in `lib/`, all brought by the
image itself (ADR-0083). df-k8s mounts the image root read-only at `/opt/harness/mistral-vibe`
(an image volume), so the prefix appears at that path in the sandbox and the absolute paths
inside the files (the `vibe-acp` shebang, the interpreter and DT_RPATH of `bin/python3.13`,
`pyvenv.cfg`) name it; the image holds no `opt/` directory. `bin/python3.13` has its interpreter
set to `<prefix>/lib/ld-linux-*.so` and a
**DT_RPATH** (not RUNPATH) of `<prefix>/lib`, as `deploy/images/musl.bzl` does for musl. No
launcher, no `LD_LIBRARY_PATH`, no `PYTHONHOME`. The user site is off through the prefix's
`pyvenv.cfg` (`include-system-site-packages = false`; `site` is a frozen module in
python-build-standalone, so editing `site.py` would be inert), and `sitecustomize.py` in
`site-packages` loads the instance CA from `DF_HARNESS_CA_FILE` into every SSL context
(design D9 of change `mistral-vibe-harness`).

All versions are pinned in `MODULE.bazel` (`VIBE_VERSION`, `PBS_RELEASE`, `PBS_PYTHON`, the
python-build-standalone and Debian package sha256) and `requirements.lock`; this README
deliberately names none — `deploy/images/check_versions.sh` tracks the copies.

## Targets

```bash
# the image index (amd64 + arm64), the OCI layout and the digest
bazel --bazelrc=.bazelrc.agents build //deploy/images/mistral-vibe-harness:image
bazel --bazelrc=.bazelrc.agents build //deploy/images/mistral-vibe-harness:oci_layout
bazel --bazelrc=.bazelrc.agents build //deploy/images/mistral-vibe-harness:digest

# push ghcr.io/prskr/dark-factory/mistral-vibe-harness:<tag> (default tag: dev)
bazel --bazelrc=.bazelrc.agents run //deploy/images/mistral-vibe-harness:push \
  --//deploy/images/mistral-vibe-harness:image_tag=<version>

# structure checks of both architectures from the OCI layout (no container runtime needed)
bazel --bazelrc=.bazelrc.agents test //deploy/images/mistral-vibe-harness:structure_test

# the container matrix (native imports, worker/PTY re-exec, ACP initialize + session/new, NSS
# lookups on Fedora, unreadable CA file) in debian:trixie-slim, debian:bookworm-slim,
# fedora:latest and alpine:3; needs a container socket. Runs the host architecture's prefix;
# HARNESS_ARCH=amd64|arm64 runs the other one under binfmt.
DOCKER_HOST=unix:///var/run/docker.sock \
  bazel --bazelrc=.bazelrc.agents test //deploy/images/mistral-vibe-harness:test \
  --test_env=DOCKER_HOST

# the live test (task 7.6): real prompt round trips against the Bazel-built fake model server
# (//deploy/images/fake-model-server) in debian:trixie-slim, alpine:3 and the Bazel-built
# project image //deploy/images/vibe-test-project, with the instance test CA only in
# DF_HARNESS_CA_FILE and the files and env df-agent-channel renders for mistral-vibe. Each
# named case is driven by acp_live.py (run with the prefix's own python) through live_test.sh;
# the factory MCP server of the "Tool list" case is mcp_stub.py. Needs a container socket;
# HARNESS_ARCH as above.
DOCKER_HOST=unix:///var/run/docker.sock \
  bazel --bazelrc=.bazelrc.agents test //deploy/images/mistral-vibe-harness:live_test \
  --test_env=DOCKER_HOST
```

## How the prefix is built

`:prefix_tar` (genrule, `assemble_prefix.sh`) copies the target architecture's
python-build-standalone tree, trims what `vibe-acp` does not need (Tk, IDLE, tests, pip, ...),
installs the wheels of the target architecture hash-locked (`pip install --require-hashes
--no-deps --only-binary=:all: --target`, platform flags per architecture), writes the
`vibe-acp` entry point, `sitecustomize.py` and `pyvenv.cfg`, checks that every installed
distribution's dependencies are present, precompiles the byte code (`compileall`, the mount is
read-only) and patches `bin/python3.13` (interpreter + `--force-rpath`). The tar holds the
prefix content at the image root (the root is mounted at the prefix, which is where the patched
absolute paths point). The glibc runtime is a separate layer (`:glibc_layer`) mapped from the
pinned Debian packages by `deploy/images/glibc.bzl` into `lib/` at the image root.

The genrule's exec python is the **host** architecture's python-build-standalone (both are in
`tools`); the content tree is the target architecture's, so cross builds work. Two consequences:

- the action's inputs are symlinks into the output base (the sandbox links every input file);
  `assemble_prefix.sh` materializes every symlink that resolves outside the prefix before
  `compileall`, which refuses to write next to a symlinked `__pycache__`;
- the dependency check runs pip's `check_package_set` directly, not `pip check`: the latter
  also tests the wheel platform tags against the **host** and would falsely flag every target
  wheel on a cross build.

## Lock

`requirements.lock` pins `name==version --hash=sha256:…` per wheel (pip-compatible) plus the
wheel URLs as a trailing `#` comment (PyPI file URLs are not derivable from the sha256). Both
architectures resolve to the same package set. Update it with:

```bash
cargo xtask update-mistral-vibe-lock
```

which runs `:update_lock` (pip download per platform with the exec python-build-standalone, no
host Python needed), checks that both platforms resolve the same packages, hashes the wheels,
resolves the URLs through the PyPI JSON API and rewrites only `requirements.lock`. Renovate
bumps `VIBE_VERSION` and reruns this command (`renovate.json`).
