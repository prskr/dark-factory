#!/usr/bin/env bash
# Spike prototype (DF-106): checks a built Mistral Vibe harness prefix.
#
#   test.sh <prefix>                 on this machine; <prefix> is the final mount path (the
#                                    interpreter is patched to it), so build with PREFIX=<prefix>
#   test.sh <prefix> <image>         additionally in a project image through the container CLI of
#                                    lib.sh (CONTAINER_CLI, docker or podman), mounted read-only at
#                                    /opt/harness/mistral-vibe: run it for debian:trixie-slim and
#                                    alpine:3
#
# Checks: interpreter and DT_RPATH of the executables, that every shared library the process
# loads comes from the prefix, the native imports, `vibe-acp` re-executing `sys.executable` for its
# background worker and PTY helper, and an ACP `initialize` and `session/new` over pipes.
set -euo pipefail

PREFIX="${1%/}" # not resolved: the interpreter is patched to this path
IMAGE="${2:-}"
HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=deploy/images/lib.sh
source "$HERE/../lib.sh"
WORK="$(mktemp -d)"
BIN="${IMAGE:+/opt/harness/mistral-vibe}" # the prefix as the command sees it
BIN="${BIN:-$PREFIX}"
trap 'chmod -R u+w "$WORK"; rm -rf "$WORK"' EXIT

# run [<mount path>] -- <command...>: on this machine, or in the project image with the prefix
# mounted read-only. HOME and VIBE_HOME are writable temp directories; PYTHONDONTWRITEBYTECODE as
# the harness environment will have it.
run() {
  if [[ -z "$IMAGE" ]]; then
    env -i PATH=/usr/bin:/bin HOME="$WORK/home" VIBE_HOME="$WORK/home/.vibe" PYTHONDONTWRITEBYTECODE=1 \
      MISTRAL_API_KEY=df-placeholder "$@"
  else
    # shellcheck disable=SC2086 # CLI may hold arguments
    $CLI run --rm -i -v "$PREFIX:/opt/harness/mistral-vibe:ro" -w /tmp \
      -e HOME=/tmp/home -e VIBE_HOME=/tmp/home/.vibe -e PYTHONDONTWRITEBYTECODE=1 -e MISTRAL_API_KEY=df-placeholder \
      "$IMAGE" "$@"
  fi
}

wait_for() { # <pattern> <file> <seconds>
  local i
  for ((i = 0; i < $3 * 2; i++)); do
    grep -q "$1" "$2" 2>/dev/null && return 0
    sleep 0.5
  done
  return 1
}

structure() {
  local f interp rpath bad=0
  while IFS= read -r f; do
    interp="$(readelf -l "$f" 2>/dev/null | sed -n 's/.*Requesting program interpreter: \(.*\)\]/\1/p')"
    [[ -z "$interp" ]] && continue # a shared object
    [[ "$interp" == /opt/harness/mistral-vibe/lib/* || "$interp" == "$PREFIX/lib/"* ]] || { echo "interpreter of $f: $interp" >&2; bad=1; }
    rpath="$(readelf -d "$f" | sed -n 's/.*(RPATH).*\[\(.*\)\]/\1/p')"
    [[ "$rpath" == "$PREFIX/lib" || "$rpath" == /opt/harness/mistral-vibe/lib ]] || { echo "DT_RPATH of $f: '$rpath'" >&2; bad=1; }
  done < <(find "$PREFIX/bin" "$PREFIX/lib/python3.13" -type f -perm -u+x ! -name '*.py' ! -name '*.so*' ! -name '*.pyc' | while read -r g; do head -c4 "$g" | grep -q ELF && echo "$g"; done)
  [[ "$bad" == 0 ]] || fail "executables not patched"
  # every NEEDED entry of every ELF object is provided by the prefix
  local needed
  needed="$(find "$PREFIX" -type f \( -name '*.so*' -o -path '*/bin/*' \) -exec readelf -d {} + 2>/dev/null |
    sed -n 's/.*Shared library: \[\(.*\)\]/\1/p' | sort -u)"
  for f in $needed; do
    [[ "$f" == */* ]] && continue
    [[ -e "$PREFIX/lib/$f" ]] || fail "NEEDED $f is not in the prefix"
  done
  echo "structure ok"
}

native_imports() {
  cat >"$WORK/imports.py" <<'PY'
import importlib
for m in ["mistralai_vibe_local_harness._native", "pydantic_core._pydantic_core",
          "cryptography.hazmat.bindings._rust", "tree_sitter", "tree_sitter_bash", "rpds",
          "watchfiles._rust_notify", "brotli", "miniaudio", "yaml", "ssl", "sqlite3", "ctypes",
          "vibe.acp.entrypoint"]:
    importlib.import_module(m)
print("imports ok")
PY
  mkdir -p "$WORK/home"
  run "$BIN/bin/python3" -I - <"$WORK/imports.py" | grep -q "imports ok" || fail "native imports failed"
  if [[ -z "$IMAGE" ]]; then
    # nothing may come from outside the prefix (a RUNPATH instead of DT_RPATH would load libgcc_s from the host)
    local outside
    outside="$(run env LD_DEBUG=libs "$PREFIX/bin/python3" -I "$WORK/imports.py" 2>&1 |
      sed -n 's/.*calling init: \(\/.*\)/\1/p' | grep -v -e "^$PREFIX/" -e "^$(realpath "$PREFIX")/" | sort -u || true)"
    [[ -z "$outside" ]] || fail "libraries from outside the prefix: $outside"
  fi
  echo "native imports ok"
}

# The two re-executions of sys.executable: the background worker and the PTY helper.
reexec() {
  run "$BIN/bin/python3" -P -c 'import sys; from vibe.app_server._background_worker_process import main; print("worker", sys.executable)' >/dev/null ||
    fail "background worker command failed"
  run "$BIN/bin/python3" -P -c 'import mistralai_vibe_local_harness.vibe._processes._posix_helper' ||
    fail "PTY helper module failed"
  echo "re-exec commands ok"
}

acp() {
  local out="$WORK/acp.out" err="$WORK/acp.err" fifo="$WORK/acp.in"
  mkfifo "$fifo"
  # vibe-acp refuses a file or /dev/null as stdout: it must be a pipe
  { run "$BIN/bin/vibe-acp" <"$fifo" 2>"$err" | cat >"$out"; } &
  exec 3>"$fifo"
  echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}' >&3
  wait_for '"agentInfo"' "$out" 60 || fail "no initialize reply: '$(head -c 2000 "$out")' $(head -c 2000 "$err")"
  echo "initialize ok"
  echo '{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/tmp","mcpServers":[]}}' >&3
  # Without network the model catalogue and connector requests time out first (about 20 s).
  wait_for '"id":2,"result":{"sessionId"' "$out" 120 || fail "no session/new reply: '$(head -c 2000 "$out")' $(head -c 2000 "$err")"
  echo "session/new ok"
  exec 3>&-
  wait || true
}

structure
native_imports
reexec
acp
echo "OK"
