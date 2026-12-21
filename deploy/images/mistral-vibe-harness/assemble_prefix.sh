#!/usr/bin/env bash
# Assembles the Mistral Vibe harness prefix and tars it. Runs as the cmd of the :prefix_tar
# genrule in BUILD.bazel (design D1 of change mistral-vibe-harness); every path argument is
# make-expanded there. The result is a deterministic tar of the prefix content at the IMAGE
# ROOT (without the glibc runtime, which the BUILD file maps into the image root's lib/ as its
# own layer from the pinned .deb files): df-k8s mounts the image root at <mount path>, so the
# absolute paths this script writes into the files (the vibe-acp shebang, the interpreter and
# DT_RPATH of bin/python3.13, pyvenv.cfg) keep naming <mount path>.
#
# Steps mirror the spike prototype build.sh: copy the python-build-standalone tree, trim what
# vibe-acp does not need, hash-locked pip install of the wheels, the vibe-acp entry point, the
# sitecustomize.py CA hook (design D9), the pyvenv.cfg that turns the user site off (site is a
# frozen module, so editing site.py would do nothing — spike task 1.3), compileall, and the
# patchelf patching (interpreter and DT_RPATH of the prefix's lib).
set -euo pipefail

pbs_python=''
wheels_tar=''
lock=''
sitecustomize=''
pyvenv_cfg=''
patchelf=''
loader=''
mount_path=''
out=''
exec_python_amd64=''
exec_python_arm64=''
pip_platforms=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --pbs-python) pbs_python="$2"; shift 2 ;;
    --wheels-tar) wheels_tar="$2"; shift 2 ;;
    --lock) lock="$2"; shift 2 ;;
    --sitecustomize) sitecustomize="$2"; shift 2 ;;
    --pyvenv-cfg) pyvenv_cfg="$2"; shift 2 ;;
    --exec-python-amd64) exec_python_amd64="$2"; shift 2 ;;
    --exec-python-arm64) exec_python_arm64="$2"; shift 2 ;;
    --patchelf) patchelf="$2"; shift 2 ;;
    --loader) loader="$2"; shift 2 ;;
    --pip-platform) pip_platforms+=("--platform" "$2"); shift 2 ;;
    --mount-path) mount_path="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    *) echo "unknown argument $1" >&2; exit 1 ;;
  esac
done
for v in pbs_python wheels_tar lock sitecustomize pyvenv_cfg patchelf loader mount_path out; do
  [[ -n "${!v}" ]] || { echo "missing --$v" >&2; exit 1; }
done

# The exec python is the python-build-standalone of the host architecture (the genrule's tools
# carry both); the content tree is the target architecture's.
case "$(uname -m)" in
  x86_64) exec_python="$exec_python_amd64" ;;
  aarch64|arm64) exec_python="$exec_python_arm64" ;;
  *) echo "unsupported host architecture $(uname -m)" >&2; exit 1 ;;
esac
[[ -x "$exec_python" ]] || { echo "no exec python for $(uname -m)" >&2; exit 1; }

W="$(mktemp -d)"
trap 'rm -rf "$W"' EXIT
prefix="$W/root$mount_path"
mkdir -p "$prefix"

# The python-build-standalone tree of the target architecture. cp -a preserves the symlinks
# (bin/python3 -> python3.13) and the modes; the repository directory holds only the declared
# inputs (its BUILD and WORKSPACE files are excluded from the :all filegroup).
pbs_root="$(dirname "$(dirname "$pbs_python")")"
cp -a "$pbs_root/." "$prefix/"

# The action's inputs are symlinks into the Bazel output base (the sandbox links every input
# file into its execroot); cp -a preserves them. Materialize every symlink that resolves outside
# the prefix so the tree is self-contained — compileall refuses to write a .pyc next to a
# symlinked __pycache__. Internal relative symlinks (bin/python3 -> python3.13) stay.
# The action's inputs are symlinks into the Bazel output base (the sandbox links every input
# file into its execroot); cp -a preserves them. Make the tree self-contained: a symlink whose
# source entry is a plain file becomes a copy of that file; a symlink whose source entry is
# itself a symlink (python-build-standalone's bin/python3 -> python3.13) keeps that entry's
# target text, which is relative and resolves inside the prefix again — copying it instead
# would ship an unpatched duplicate of bin/python3.13. Symlinks that already resolve inside
# the prefix stay untouched.
while IFS= read -r -d '' l; do
  target="$(readlink -f "$l")" || { echo "dangling symlink in the prefix: $l" >&2; exit 1; }
  case "$target" in
    "$prefix"/*) continue ;;
  esac
  source_entry="$(readlink "$l")"
  rm -f "$l"
  if [[ "$source_entry" = /* && -L "$source_entry" ]]; then
    ln -s "$(readlink "$source_entry")" "$l"
  else
    cp -a "$target" "$l"
  fi
done < <(find "$prefix" -type l -print0)

# Remote execution stages the inputs without their symlinks: bin/python and bin/python3 arrive
# as files or hard links of python3.13. Recreate python-build-standalone's links, so the image
# has one python binary, the one patchelf patches below, whatever the executor.
for l in python python3; do
  ln -sfn python3.13 "$prefix/bin/$l"
done

# Invariant: every symlink of the prefix resolves to a file inside the prefix.
while IFS= read -r -d '' l; do
  [[ -e "$l" ]] || { echo "dangling symlink in the prefix: $l" >&2; exit 1; }
  target="$(readlink -f "$l")"
  case "$target" in
    "$prefix"/*) ;;
    *) echo "symlink points outside the prefix: $l -> $target" >&2; exit 1 ;;
  esac
done < <(find "$prefix" -type l -print0)

# Not needed by vibe-acp: Tk, IDLE, tests, pip, and the REPO.bazel marker of the
# python-build-standalone repository (it would sit at the image root, which is mounted into
# every sandbox). (libncursesw ships with python-build-standalone.)
rm -rf "$prefix"/lib/tcl9 "$prefix"/lib/tcl9.0 "$prefix"/lib/tk9.0 "$prefix"/lib/itcl4.3.9 \
  "$prefix"/lib/thread3.0.7 "$prefix"/lib/libtcl9*.so "$prefix"/include "$prefix"/share \
  "$prefix"/lib/pkgconfig \
  "$prefix"/lib/python3.13/tkinter "$prefix"/lib/python3.13/idlelib "$prefix"/lib/python3.13/test \
  "$prefix"/lib/python3.13/ensurepip "$prefix"/lib/python3.13/turtledemo \
  "$prefix"/lib/python3.13/lib-dynload/_tkinter*.so \
  "$prefix"/bin/idle3* "$prefix"/bin/pydoc3* "$prefix"/bin/pip* "$prefix"/bin/python3*-config
rm -f "$prefix/REPO.bazel"

# The wheels: hash-locked, binary only, no dependency resolution, no index.
mkdir -p "$W/wheels"
tar -xf "$wheels_tar" -C "$W/wheels"
site="$prefix/lib/python3.13/site-packages"
env PIP_DISABLE_PIP_VERSION_CHECK=1 PYTHONDONTWRITEBYTECODE=1 \
  "$exec_python" -m pip install --no-index --no-deps --only-binary=:all: --require-hashes \
  --no-cache-dir --find-links "$W/wheels" "${pip_platforms[@]}" \
  --python-version 3.13 --implementation cp --target "$site" -r "$lock"
rm -rf "${site:?}/bin" "$site"/pip*

# vibe-rs is the 217 MB terminal UI of `vibe`; vibe-acp does not run it.
rm -rf "$site/vibe/_bin"

# The entry point: what pip would write, with the interpreter of the image.
printf '#!%s/bin/python3\nimport sys\nfrom vibe.acp.entrypoint import main\nif __name__ == "__main__":\n    sys.argv[0] = sys.argv[0].removesuffix(".exe")\n    sys.exit(main())\n' \
  "$mount_path" >"$prefix/bin/vibe-acp"
chmod 0755 "$prefix/bin/vibe-acp"

# The CA hook and the user-site off switch (pyvenv.cfg at the prefix root; site is frozen, so
# the site.py edit of the first plan would be inert).
cp "$sitecustomize" "$site/sitecustomize.py"
cp "$pyvenv_cfg" "$prefix/pyvenv.cfg"

# Every installed distribution's dependencies are present (a wheel removed from the lock fails
# here: --no-deps installs without it). Only the dependency graph is checked, not the wheel
# platform tags: on a cross build `pip check` would test the tags against the host architecture
# and falsely flag every target wheel.
env PYTHONPATH="$site" "$exec_python" - <<'PY'
import sys

from pip._internal.operations.check import check_package_set, create_package_set_from_installed

package_set, problems = create_package_set_from_installed()
missing, conflicting = check_package_set(package_set)
failed = problems
for name, deps in missing.items():
    for dep in deps:
        print(f"{name} requires {dep[0]}, which is not installed", file=sys.stderr)
        failed = True
for name, deps in conflicting.items():
    for dep_name, dep_version, req in deps:
        print(f"{name} requires {req}, but {dep_name} {dep_version} is installed", file=sys.stderr)
        failed = True
sys.exit(1 if failed else 0)
PY

# Byte code: the mount is read-only. The exec interpreter writes the same .pyc files (same minor
# version); the patched interpreter can only run at its final path.
"$exec_python" -m compileall -q -j0 "$prefix/lib/python3.13"

# Interpreter and DT_RPATH of the python executable. DT_RPATH (--force-rpath), not DT_RUNPATH: a
# RUNPATH does not apply to the libraries of the extension modules that python loads with dlopen
# (libgcc_s of pydantic-core would come from the host).
"$patchelf" --set-interpreter "$mount_path/lib/$loader" --force-rpath \
  --set-rpath "$mount_path/lib" "$prefix/bin/python3.13"

# Deterministic tar of the prefix content at the image root (the root is mounted at
# <mount path>, which is where the absolute paths inside the files point). --mode normalizes
# the permissions independently of the build umask: directories and executables 0755, other
# files 0644. The sandbox pod runs as a non-root user (uid 1000), so every entry needs read
# for others, directories and executables need execute for others, and nothing may be
# writable by group or others (fix round 7: the build umask left 52 directories drwxrwx---
# and the pod failed with EACCES at adapter start). --mode rewrites the symlink modes too
# (to 0755 here); the kernel ignores symlink permission bits, so that is harmless.
tar --sort=name --mtime='@0' --owner=0 --group=0 --numeric-owner \
  --mode='u=rwX,go=rX' \
  -C "$prefix" -cf "$out" .
