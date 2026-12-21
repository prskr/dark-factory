#!/usr/bin/env bash
# Downloads the wheels of mistral-vibe==VIBE_VERSION for both target platforms into <out dir>
# (amd64/ and arm64/). Runs under `bazel run //deploy/images/mistral-vibe-harness:update_lock --
# <out dir>`; $1 is the exec platform's python-build-standalone, as a path below the runfiles
# directory ($0.runfiles), so no host Python is needed. `cargo xtask update-mistral-vibe-lock`
# wraps this target and writes requirements.lock from the downloads; run it, not this script
# directly.
set -euo pipefail

# $1 is $(rootpath) of the exec python: relative to the main repository's runfiles directory
# (_main), so the repo directories next to _main are reached through it.
python="$(realpath "$0.runfiles/_main/${1:?usage: update_lock <python below runfiles> <out dir>}")"
out="${2:?usage: update_lock <python below runfiles> <out dir>}"
cd "${BUILD_WORKSPACE_DIRECTORY:-$(pwd)}"
version="$(sed -n 's/^VIBE_VERSION = "\([^"]*\)".*/\1/p' MODULE.bazel)"
[[ -n "$version" ]] || { echo "no VIBE_VERSION in MODULE.bazel" >&2; exit 1; }

export PIP_DISABLE_PIP_VERSION_CHECK=1
# No bytecode and no pip cache: the runfiles are symlinks into the repository directories, and
# `bazel run` is not sandboxed, so writes there would dirty the fetched repositories.
export PYTHONDONTWRITEBYTECODE=1

# --only-binary=:all: never falls back to an sdist; the platform, python, implementation and abi
# flags pin the wheel tags pip may pick (CPython 3.13, manylinux_2_28 and older aliases).
"$python" -m pip download --only-binary=:all: --python-version 3.13 --implementation cp \
  --abi cp313 --abi abi3 --abi none \
  --platform manylinux_2_28_x86_64 --platform manylinux_2_17_x86_64 --platform manylinux2014_x86_64 \
  --no-cache-dir --dest "$out/amd64" "mistral-vibe==$version"
"$python" -m pip download --only-binary=:all: --python-version 3.13 --implementation cp \
  --abi cp313 --abi abi3 --abi none \
  --platform manylinux_2_28_aarch64 --platform manylinux_2_17_aarch64 --platform manylinux2014_aarch64 \
  --no-cache-dir --dest "$out/arm64" "mistral-vibe==$version"
