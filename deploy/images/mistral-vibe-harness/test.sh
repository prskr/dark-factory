#!/usr/bin/env bash
# Checks the Mistral Vibe harness image (openspec change mistral-vibe-harness, designs D1 and D9)
# from its OCI layout. Usage: test.sh <lib.sh> <jq> <oci layout> [--acp <config.toml>]
#
# Without --acp: structure checks of both architectures, no container runtime needed (the
# :structure_test target; Linux hosts with readelf). The checks read the extracted image root —
# the layout as the sandbox sees it, df-k8s mounting the root at the mount path: the prefix
# content sits at the root (bin/vibe-acp, bin/python3.13, lib/<loader>) and no opt/ directory
# remains — and the modes of every layer entry as the non-root sandbox user (uid 1000) sees
# them: read for others everywhere, execute for others on directories and executables, no
# group/other write. With --acp: additionally the container
# matrix of task 7.5 (the :test target, needs a container socket): in debian:trixie-slim,
# debian:bookworm-slim, fedora:latest and alpine:3 the native imports with LD_DEBUG=libs (run
# without -I, as vibe-acp starts, so site, sitecustomize and truststore load too), the worker
# and PTY helper re-exec commands, ACP initialize and session/new with the generated
# config.toml, on fedora:latest the host and user lookups loading only NSS modules from the
# prefix, and vibe-acp with an unreadable DF_HARNESS_CA_FILE failing before initialize. The
# prefix of the host architecture runs (HARNESS_ARCH=amd64|arm64 selects the other one through
# the container's platform option, e.g. under binfmt).
set -euo pipefail

LIB="$1"
# shellcheck disable=SC2034 # JQ_BIN is read by jq() in lib.sh
JQ_BIN="$(realpath "$2")"
# shellcheck disable=SC2034 # LAYOUT is read by extract() in lib.sh
LAYOUT="$3"
MODE="${4:-}"
CONFIG="${5:-}"
[[ -z "$CONFIG" ]] || CONFIG="$(realpath "$CONFIG")"
# shellcheck source=deploy/images/lib.sh
source "$LIB"
MOUNT=/opt/harness/mistral-vibe
WORK="$(mktemp -d)"
trap 'chmod -R u+w "$WORK" 2>/dev/null || true; rm -rf "$WORK" 2>/dev/null || true' EXIT

# vibe_arch_vars <arch>: sets LOADER (the glibc loader of the arch) and MACHINE (as readelf -h
# prints it). lib.sh's arch_vars names the musl loaders, which this image does not use.
vibe_arch_vars() {
  case "$1" in
    amd64) LOADER=ld-linux-x86-64.so.2 MACHINE="Advanced Micro Devices X86-64" ;;
    arm64) LOADER=ld-linux-aarch64.so.1 MACHINE="AArch64" ;;
    *) fail "unknown architecture $1" ;;
  esac
}

# check_layer_modes <arch>: the modes of every entry of the arch's image layers (prefix and
# glibc), read from the layer tars of the OCI layout — not from the extracted tree, where the
# extracting umask would hide them. The sandbox pod runs as uid 1000
# (crates/df-k8s/src/render.rs), so every entry needs read for others, directories and
# executables need execute for others, and no entry may be writable by group or others: the
# build umask must not leak into the image (fix round 7 — 52 directories were drwxrwx--- and
# the non-root sandbox user could not traverse bin/, EACCES at adapter start; the tests ran
# their containers as root and passed). Symlink mode bits are not meaningful and are skipped.
check_layer_modes() {
  local arch="$1" manifest layer line mode bad=0
  manifest="$(jq -r --arg arch "$arch" \
    '.manifests[] | select(.platform.architecture == $arch) | .digest | sub("^sha256:"; "")' \
    "$LAYOUT/index.json")"
  [[ -n "$manifest" ]] || fail "no $arch manifest in the index"
  while read -r layer; do
    while read -r line; do
      mode="${line%% *}"
      [[ "$mode" == l* ]] && continue
      [[ "${mode:7:1}" == r ]] || { echo "$arch: '$line' lacks read for others" >&2; bad=1; }
      if [[ "${mode:0:1}" == d || "$mode" == *x* ]]; then
        [[ "${mode:9:1}" == x ]] || { echo "$arch: '$line' lacks execute for others" >&2; bad=1; }
      fi
      if [[ "${mode:5:1}" == w || "${mode:8:1}" == w ]]; then
        echo "$arch: '$line' is writable by group or others" >&2; bad=1
      fi
    done < <(tar -tvf "$LAYOUT/blobs/sha256/$layer")
  done < <(jq -r '.layers[].digest | sub("^sha256:"; "")' "$LAYOUT/blobs/sha256/$manifest")
  [[ "$bad" == 0 ]] || fail "$arch: image layer modes lock out the non-root sandbox user"
}

check_structure() { # <arch> <root>
  local arch="$1" root="$2" P="$2" f interp rpath machine bad=0
  vibe_arch_vars "$arch"

  # The layout as the sandbox sees it: df-k8s mounts the image ROOT at $MOUNT (an image
  # volume), so the prefix content sits at the image root and no opt/ directory may remain —
  # content below opt/ would land at $MOUNT/opt/... in the sandbox and the adapter would not
  # start (fix round 6: the image carried the prefix below opt/harness/mistral-vibe/ and every
  # test mounted that subdirectory, which hid the bug).
  [[ -f "$P/bin/vibe-acp" ]] || fail "$arch: bin/vibe-acp is not at the image root"
  [[ -f "$P/bin/python3.13" ]] || fail "$arch: bin/python3.13 is not at the image root"
  [[ -f "$P/lib/$LOADER" ]] || fail "$arch: lib/$LOADER is not at the image root"
  [[ ! -e "$P/opt" ]] || fail "$arch: opt/ exists in the image: the prefix content must sit at the image root"

  check_layer_modes "$arch"

  # The ELF files of the image: the executables in bin/ and every shared object. Magic-checked
  # before readelf: bin/vibe-acp is a text script and readelf exits 1 on it, which pipefail
  # would turn into a spurious failure (the spike's test.sh bug).
  local elfs=()
  while IFS= read -r f; do
    [[ "$(head -c4 "$f")" == $'\x7fELF' ]] && elfs+=("$f")
  done < <(find "$P" -type f \( -name '*.so' -o -name '*.so.*' -o -path '*/bin/*' \))
  [[ ${#elfs[@]} -gt 0 ]] || fail "$arch: no ELF files found"

  # Interpreter and DT_RPATH of every executable the image runs (bin/ and lib/python3.13/; the
  # runtime libraries in lib/ can carry an INTERP segment — libc.so.6 — but are never executed),
  # and no DT_RUNPATH in any ELF file: a RUNPATH does not apply to the libraries of the extension
  # modules python loads with dlopen (design D1).
  for f in "${elfs[@]}"; do
    interp="$(readelf -l "$f" | sed -n 's/.*Requesting program interpreter: \(.*\)\]/\1/p')"
    if [[ -n "$interp" && ( "$f" == "$P/bin/"* || "$f" == "$P/lib/python3.13/"* ) ]]; then
      [[ "$interp" == "$MOUNT/lib/$LOADER" ]] || { echo "$arch: interpreter of ${f#"$root"}: $interp" >&2; bad=1; }
      rpath="$(readelf -d "$f" | sed -n 's/.*(RPATH).*\[\(.*\)\]/\1/p')"
      [[ "$rpath" == "$MOUNT/lib" ]] || { echo "$arch: DT_RPATH of ${f#"$root"}: '$rpath'" >&2; bad=1; }
    fi
    if [[ "$(readelf -d "$f")" == *RUNPATH* ]]; then
      echo "$arch: DT_RUNPATH in ${f#"$root"}" >&2; bad=1
    fi
  done
  [[ "$bad" == 0 ]] || fail "$arch: executables not patched"

  # bin/python3.13 is of the architecture; bin/python3 and bin/python resolve to it.
  machine="$(readelf -h "$P/bin/python3.13" | sed -n 's/.*Machine: *\(.*\)/\1/p')"
  [[ "$machine" == "$MACHINE" ]] || fail "$arch: bin/python3.13 is '$machine'"
  for l in python3 python; do
    [[ "$(readlink -f "$P/bin/$l")" == "$P/bin/python3.13" ]] || fail "$arch: bin/$l does not resolve to bin/python3.13"
  done

  # Every NEEDED library of every ELF file is in the prefix's lib/ (the glibc runtime layer maps
  # it there; names with a path are used as-is and skipped here).
  local needed
  needed="$(readelf -d "${elfs[@]}" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p' | sort -u)"
  for f in $needed; do
    [[ "$f" == */* ]] && continue
    [[ -e "$P/lib/$f" ]] || fail "$arch: NEEDED $f is not in $MOUNT/lib"
  done
  [[ -f "$P/lib/libc.so.6" ]] || fail "$arch: libc.so.6 is missing"

  # Byte code: the mount is read-only, so every .py is precompiled.
  local py d b
  while IFS= read -r py; do
    d="${py%/*}"; b="${py##*/}"; b="${b%.py}"
    [[ -f "$d/__pycache__/$b.cpython-313.pyc" ]] || fail "$arch: no byte code for ${py#"$root"}"
  done < <(find "$P/lib/python3.13" -name '*.py')

  # What vibe-acp does not need is not in the image: the vibe-rs terminal UI, Tk, IDLE, the test
  # suite, pip, the REPO.bazel marker of the python-build-standalone repository.
  [[ ! -e "$P/lib/python3.13/site-packages/vibe/_bin" ]] || fail "$arch: vibe-rs is present"
  [[ ! -e "$P/REPO.bazel" ]] || fail "$arch: REPO.bazel is present at the image root"
  for d in tkinter idlelib test ensurepip turtledemo; do
    [[ ! -e "$P/lib/python3.13/$d" ]] || fail "$arch: lib/python3.13/$d is present"
  done
  for pat in "$P/lib/python3.13/lib-dynload/_tkinter*.so" "$P/lib/libtcl*" "$P/lib/libtk*" \
    "$P/bin/idle3*" "$P/bin/pydoc3*" "$P/bin/pip*" "$P/lib/python3.13/site-packages/pip" \
    "$P/lib/python3.13/site-packages/pip-*.dist-info"; do
    compgen -G "$pat" >/dev/null && fail "$arch: $pat matches: not needed by vibe-acp"
  done

  # The CA hook of design D9 and the user-site off switch. site is a frozen module in
  # python-build-standalone, so the switch is the prefix's pyvenv.cfg, not a site.py edit.
  local sc="$P/lib/python3.13/site-packages/sitecustomize.py"
  [[ -f "$sc" ]] || fail "$arch: sitecustomize.py is missing"
  for marker in DF_HARNESS_CA_FILE truststore inject_into_ssl create_default_context; do
    grep -q "$marker" "$sc" || fail "$arch: sitecustomize.py lacks $marker"
  done
  [[ -f "$P/pyvenv.cfg" ]] || fail "$arch: pyvenv.cfg is missing"
  grep -qx 'include-system-site-packages = false' "$P/pyvenv.cfg" \
    || fail "$arch: pyvenv.cfg does not turn the user site off"

  echo "structure ok: $arch"
}

for arch in amd64 arm64; do
  extract "$arch" "$WORK/$arch"
  check_structure "$arch" "$WORK/$arch"
done

if [[ "$MODE" == "--acp" ]]; then
  [[ -n "$CONFIG" ]] || fail "--acp needs the generated config.toml"
  # The prefix of the architecture the containers run as: the host's, or HARNESS_ARCH with the
  # platform option (binfmt) for the other one.
  case "${HARNESS_ARCH:-$(uname -m)}" in
    x86_64 | amd64) HOST_ARCH=amd64 ;;
    aarch64 | arm64) HOST_ARCH=arm64 ;;
    *) fail "unsupported architecture ${HARNESS_ARCH:-$(uname -m)}" ;;
  esac
  HOST_ROOT="$WORK/$HOST_ARCH"
  # The home the run writes to: a host directory mounted rw, writable by the sandbox user the
  # container runs as (below) — container-local root-owned directories would lock that uid out.
  # Files the run creates are owned by that uid on the host; the cleanup trap removes them
  # through the host-owned parent directories and is guarded with || true.
  HOST_HOME="$WORK/home"
  mkdir -p "$HOST_HOME/.vibe"
  chmod 0777 "$HOST_HOME" "$HOST_HOME/.vibe"
  PLATFORM_ARG=()
  case "$(uname -m):$HOST_ARCH" in
    x86_64:amd64 | aarch64:arm64 | arm64:arm64) ;;
    x86_64:arm64) PLATFORM_ARG=(--platform linux/arm64) ;;
    aarch64:amd64 | arm64:amd64) PLATFORM_ARG=(--platform linux/amd64) ;;
  esac
  BIN="$MOUNT"
  RUN_ENV=()

  # run_in <image> <command...>: in the project image, as the sandbox user (uid 1000, the
  # run_as_user of the sandbox pod in crates/df-k8s/src/render.rs — fix round 7: as root the
  # tests ignored the image's file modes and passed while the pod failed with EACCES), the
  # extracted image ROOT mounted read-only at the mount path — exactly as df-k8s mounts the
  # image volume in a sandbox — and the generated config.toml read-only at VIBE_HOME. RUN_ENV
  # holds extra -e arguments (the CA check sets DF_HARNESS_CA_FILE).
  run_in() {
    local image="$1"; shift
    # shellcheck disable=SC2086 # CLI may hold arguments (CONTAINER_CLI)
    $CLI run --rm -i --user 1000:1000 "${PLATFORM_ARG[@]}" \
      -v "$HOST_ROOT:$MOUNT:ro" -v "$HOST_HOME:/tmp/home" \
      -v "$CONFIG:/tmp/home/.vibe/config.toml:ro" -w /tmp \
      -e HOME=/tmp/home -e VIBE_HOME=/tmp/home/.vibe -e PYTHONDONTWRITEBYTECODE=1 \
      -e MISTRAL_API_KEY=df-placeholder "${RUN_ENV[@]}" \
      "$image" "$@"
  }

  wait_for() { # <pattern> <file> <seconds>
    local i
    for ((i = 0; i < $3 * 2; i++)); do
      grep -q "$1" "$2" 2>/dev/null && return 0
      sleep 0.5
    done
    return 1
  }

  # The native imports, without -I: as vibe-acp starts, so site, sitecustomize (the D9 CA hook)
  # and truststore load too. LD_DEBUG=libs must show every library from the prefix — a RUNPATH
  # instead of DT_RPATH would load libgcc_s from the project image (design D1).
  native_imports() { # <image>
    local image="$1" out="$WORK/imports.out" log="$WORK/imports.ld" outside
    run_in "$image" env LD_DEBUG=libs "$BIN/bin/python3" - >"$out" 2>"$log" <<'PY' \
      || fail "native imports failed in $image: $(head -c 2000 "$log")"
import importlib
for m in ["mistralai_vibe_local_harness._native", "pydantic_core._pydantic_core",
          "cryptography.hazmat.bindings._rust", "tree_sitter", "tree_sitter_bash", "rpds",
          "watchfiles._rust_notify", "brotli", "miniaudio", "yaml", "ssl", "sqlite3", "ctypes",
          "vibe.acp.entrypoint"]:
    importlib.import_module(m)
print("imports ok")
PY
    grep -q "imports ok" "$out" || fail "native imports did not complete in $image"
    outside="$(sed -n 's/.*calling init: \(\/.*\)/\1/p' "$log" | grep -v "^$MOUNT/" | sort -u || true)"
    [[ -z "$outside" ]] || fail "libraries from outside the prefix in $image: $outside"
    echo "native imports ok in $image"
  }

  # The two re-executions of sys.executable: the background worker and the PTY helper.
  reexec() { # <image>
    local image="$1"
    run_in "$image" "$BIN/bin/python3" -P -c \
      'import sys; from vibe.app_server._background_worker_process import main; print("worker", sys.executable)' \
      >/dev/null || fail "background worker command failed in $image"
    run_in "$image" "$BIN/bin/python3" -P -c \
      'import mistralai_vibe_local_harness.vibe._processes._posix_helper' \
      || fail "PTY helper module failed in $image"
    echo "re-exec commands ok in $image"
  }

  # ACP initialize and session/new through bin/vibe-acp with the generated config.toml. No
  # network is needed: every enable_* is off and the active model is pinned (design D2).
  acp() { # <image>
    local image="$1" out="$WORK/acp.out" err="$WORK/acp.err" fifo="$WORK/acp.in"
    mkfifo "$fifo"
    # vibe-acp refuses a file or /dev/null as stdout: it must be a pipe
    { run_in "$image" "$BIN/bin/vibe-acp" <"$fifo" 2>"$err" | cat >"$out"; } &
    exec 3>"$fifo"
    echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}' >&3
    wait_for '"agentInfo"' "$out" 60 \
      || fail "no initialize reply in $image: '$(head -c 2000 "$out")' $(head -c 2000 "$err")"
    echo "initialize ok in $image"
    echo '{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/tmp","mcpServers":[]}}' >&3
    wait_for '"id":2,"result":{"sessionId"' "$out" 120 \
      || fail "no session/new reply in $image: '$(head -c 2000 "$out")' $(head -c 2000 "$err")"
    echo "session/new ok in $image"
    exec 3>&-
    wait || true
    rm -f "$fifo"
  }

  # Fedora's /etc/nsswitch.conf names NSS modules the project image has its own copies of
  # (myhostname, resolve, systemd). The prefix ships Debian-built ones and the DT_RPATH of
  # bin/python3.13 makes dlopen pick them first: every library the lookups load must come from
  # the prefix (design D1, spike task 1.2).
  nss_lookups() { # <image>
    local image="$1" out="$WORK/nss.out" log="$WORK/nss.ld" outside mod
    run_in "$image" env LD_DEBUG=libs "$BIN/bin/python3" - >"$out" 2>"$log" <<'PY' \
      || fail "lookups failed in $image: $(head -c 2000 "$log")"
import socket, pwd
for host in ("localhost", "does-not-exist.invalid"):
    try:
        socket.getaddrinfo(host, 80)
    except socket.gaierror:
        pass
for user in ("root", "ghost-user-df"):
    try:
        pwd.getpwnam(user)
    except KeyError:
        pass
print("lookups done")
PY
    grep -q "lookups done" "$out" || fail "lookups did not complete in $image"
    outside="$(sed -n 's/.*calling init: \(\/.*\)/\1/p' "$log" | grep -v "^$MOUNT/" | sort -u || true)"
    [[ -z "$outside" ]] || fail "lookups loaded libraries from outside the prefix in $image: $outside"
    for mod in libnss_myhostname.so.2 libnss_resolve.so.2 libnss_systemd.so.2; do
      grep -q "calling init: $MOUNT/lib/$mod" "$log" \
        || fail "$image: $mod did not load from the prefix"
    done
    echo "lookups load only prefix NSS modules in $image"
  }

  # An unreadable DF_HARNESS_CA_FILE fails loudly at interpreter start (design D9): non-zero
  # exit, no initialize reply, and the message names the variable and the path. The control run
  # without the variable answers the same request.
  ca_file() { # <image>
    local image="$1" req="$WORK/initialize.json" out="$WORK/ca.out" err="$WORK/ca.err"
    echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}' >"$req"
    RUN_ENV=(-e DF_HARNESS_CA_FILE=/tmp/does-not-exist.pem)
    if run_in "$image" "$BIN/bin/vibe-acp" <"$req" >"$out" 2>"$err"; then
      fail "vibe-acp accepted an unreadable DF_HARNESS_CA_FILE in $image"
    fi
    RUN_ENV=()
    grep -q DF_HARNESS_CA_FILE "$err" && grep -q /tmp/does-not-exist.pem "$err" \
      || fail "the CA error names neither variable nor path in $image: $(head -c 500 "$err")"
    [[ ! -s "$out" ]] || fail "vibe-acp answered before the CA check in $image: $(head -c 500 "$out")"
    # Control: without the variable the same request is answered (the fifo of acp(), not a fixed
    # stdin window — an emulated run needs longer than any fixed sleep to answer).
    local fifo="$WORK/ca.in"
    mkfifo "$fifo"
    { run_in "$image" "$BIN/bin/vibe-acp" <"$fifo" 2>"$err" | cat >"$out"; } &
    exec 3>"$fifo"
    cat "$req" >&3
    wait_for '"agentInfo"' "$out" 60 \
      || fail "no initialize reply without the CA variable in $image: $(head -c 500 "$err")"
    exec 3>&-
    wait || true
    rm -f "$fifo"
    echo "unreadable CA file fails before initialize in $image"
  }

  IMAGES=(debian:trixie-slim debian:bookworm-slim fedora:latest alpine:3)
  for image in "${IMAGES[@]}"; do
    # shellcheck disable=SC2086 # CLI may hold arguments (CONTAINER_CLI)
    $CLI pull -q "$image" >/dev/null # keep the pull out of the waits
    native_imports "$image"
    reexec "$image"
    acp "$image"
    ca_file "$image"
    if [[ "$image" == fedora:latest ]]; then
      nss_lookups "$image"
    fi
  done
fi
echo "OK"
