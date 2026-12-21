#!/usr/bin/env bash
# The live test of the Mistral Vibe harness image (task 7.6 of change mistral-vibe-harness,
# the :live_test target). Runs the harness image in debian:trixie-slim, alpine:3 and the
# Bazel-built vibe-test-project image against the Bazel-built fake-model-server image, with
# the instance test CA given only through DF_HARNESS_CA_FILE, and checks the named cases of
# the task (tool calls without a permission round trip, the shell tool env, the tool list,
# start without egress for both provider kinds, the tool call follow-up to a Mistral provider,
# the gateway certificate, tools keeping their CA store, the user-site plant, both
# instructions, the repository configuration override, the factory skills, session resume,
# name resolution on Alpine, and the fake server's 429 and Mistral modes).
#
# Usage: live_test.sh <lib.sh> <jq> <harness oci layout> <config fixture> <kind-mistral config
#                      fixture> <instance ca> <mcp stub> <driver> <fake-server load> <project load>
#
# Needs a container socket (DOCKER_HOST=unix://<socket>, like the :test target). The prefix of
# the host architecture runs; HARNESS_ARCH=amd64|arm64 runs the other one through the
# container's platform option (binfmt), --test_env=HARNESS_ARCH=amd64. The two Bazel-built
# test images are loaded into the daemon with their :load targets (executed from the runfiles)
# and then addressed by image ID, because a daemon with the containerd image store does not
# always resolve freshly loaded tags.
set -euo pipefail

LIB="$1"
# shellcheck disable=SC2034 # JQ_BIN is read by jq() in lib.sh
JQ_BIN="$(realpath "$2")"
# shellcheck disable=SC2034 # LAYOUT is read by extract() in lib.sh
LAYOUT="$3"
CONFIG="$(realpath "$4")"
CONFIG_MISTRAL="$(realpath "$5")"
CA="$(realpath "$6")"
MCP_STUB="$(realpath "$7")"
DRIVER="$(realpath "$8")"
FAKE_LOAD="$(realpath "$9")"
PROJECT_LOAD="$(realpath "${10}")"
# shellcheck source=deploy/images/lib.sh
source "$LIB"
WORK="$(mktemp -d)"
# Every command is guarded: the harness containers run as root and write root-owned files into
# the host-mounted home directories, so the chmod can fail — unguarded, set -e would abort the
# trap with its status and turn a green run into exit 1 (the cleanup must never mask the result).
trap 'chmod -R u+w "$WORK" 2>/dev/null || true; $CLI rm -f df-fake-model-server df-fake-model-server-2 >/dev/null 2>&1 || true; $CLI network rm df-live-test >/dev/null 2>&1 || true; rm -rf "$WORK" 2>/dev/null || true' EXIT

# The prefix of the architecture the harness containers run as: the host's, or HARNESS_ARCH
# with the platform option (binfmt) for the other one (as in the :test target).
case "$(uname -m)" in
  x86_64) HOST_ARCH=amd64 ;;
  aarch64 | arm64) HOST_ARCH=arm64 ;;
  *) fail "unsupported host architecture $(uname -m)" ;;
esac
case "${HARNESS_ARCH:-$HOST_ARCH}" in
  x86_64 | amd64) ARCH=amd64 ;;
  aarch64 | arm64) ARCH=arm64 ;;
  *) fail "unsupported architecture ${HARNESS_ARCH:-$HOST_ARCH}" ;;
esac
PLATFORM_ARGS=()
[[ "$ARCH" == "$HOST_ARCH" ]] || PLATFORM_ARGS=(--platform "linux/$ARCH")

extract "$ARCH" "$WORK/prefix"
# The extracted image ROOT is the prefix content: the driver mounts it at
# /opt/harness/mistral-vibe in the harness containers, exactly as df-k8s mounts the image
# volume in a sandbox (fix round 6: mounting the opt/harness/mistral-vibe subdirectory hid
# that the image carried the prefix below opt/).
PREFIX="$WORK/prefix"
[[ -x "$PREFIX/bin/python3.13" ]] || fail "the $ARCH prefix is missing"

# The driver runs with the HOST architecture's prefix python. Invoking the loader directly
# works natively but segfaults under qemu-user (binfmt), so a cross run (HARNESS_ARCH other
# than the host) must not execute the target architecture's python on the host. The driver
# only orchestrates the container CLI; the harness itself always runs inside containers with
# the target architecture's prefix mounted at /opt/harness/mistral-vibe.
DRIVER_PREFIX="$PREFIX"
if [[ "$ARCH" != "$HOST_ARCH" ]]; then
  extract "$HOST_ARCH" "$WORK/prefix-host"
  DRIVER_PREFIX="$WORK/prefix-host"
  [[ -x "$DRIVER_PREFIX/bin/python3.13" ]] || fail "the $HOST_ARCH prefix is missing"
fi

# Load the two Bazel-built test images into the daemon. The loaders are built for the host
# platform and take the socket from DOCKER_HOST.
"$FAKE_LOAD" >/dev/null
"$PROJECT_LOAD" >/dev/null
# Address the loaded images by ID: a daemon with the containerd image store does not always
# resolve freshly loaded tags. sed -n 1p, not | head -1 (SIGPIPE would fail the pipefail script).
FAKE_IMAGE="$($CLI images -q df-fake-model-server:test | sed -n 1p)"
PROJECT_IMAGE="$($CLI images -q df-vibe-test-project:test | sed -n 1p)"
[[ -n "$FAKE_IMAGE" ]] || fail "df-fake-model-server:test did not load"
[[ -n "$PROJECT_IMAGE" ]] || fail "df-vibe-test-project:test did not load"

# The project images of the matrix, pulled by tag like the :test target pulls them.
$CLI pull -q debian:trixie-slim >/dev/null
$CLI pull -q alpine:3 >/dev/null

# The instance test CA, mounted at the production path /run/factory/ca/ca.crt. The modes are
# set explicitly: the harness containers run as the non-root sandbox user (uid 1000, fix
# round 7), which on a CI runner is not the owner of these host files.
mkdir -p "$WORK/ca"
cp "$CA" "$WORK/ca/ca.crt"
chmod 0755 "$WORK/ca"
chmod 0644 "$WORK/ca/ca.crt"

# The driver runs with the prefix's own python (through the prefix's loader, so no host python
# is needed); it drives everything through the container CLI, passed through as lib.sh picked
# it (CONTAINER_CLI, else docker, else podman against DOCKER_HOST). Arguments beyond the ten
# above (bazel test --test_arg=...) are forwarded to the driver, e.g. --case to run selected
# cases only.
shift 10
export DF_CONTAINER_CLI="$CLI"
LOADER="$(find "$DRIVER_PREFIX/lib" -maxdepth 1 -name 'ld-linux-*.so*' | sed -n 1p)"
[[ -n "$LOADER" ]] || fail "no loader in $DRIVER_PREFIX/lib"
"$LOADER" --library-path "$DRIVER_PREFIX/lib" "$DRIVER_PREFIX/bin/python3.13" "$DRIVER" \
  --work "$WORK" --prefix "$PREFIX" --config "$CONFIG" --config-mistral "$CONFIG_MISTRAL" \
  --ca-dir "$WORK/ca" \
  --mcp-stub "$MCP_STUB" --fake-image "$FAKE_IMAGE" --project-image "$PROJECT_IMAGE" \
  "$@" \
  "${PLATFORM_ARGS[@]}"
echo "OK"
