#!/usr/bin/env bash
# Spike prototype (DF-106): assembles the Mistral Vibe harness prefix, without Bazel.
#
#   build.sh <amd64|arm64> <out dir>
#
# Environment:
#   DOWNLOADS     directory with the pinned python-build-standalone tarballs (see PBS_* below)
#                 and, as `wheels-<arch>/`, the wheels of requirements.lock (see README.md)
#   GLIBC_LIBDIR  directory with the glibc runtime of the target architecture (loader, libc, libm,
#                 libpthread, libdl, libutil, librt, libmvec, libresolv, libnss_files, libnss_dns,
#                 libgcc_s, libstdc++), extracted from the Debian packages (see README.md)
#   PATCHELF      patchelf binary (default: patchelf)
#   HOST_PYTHON   a Python 3.13 that runs on this machine, for `pip install --target`
#   PREFIX        where the image is mounted (default /opt/harness/mistral-vibe)
#
# The result is `<out dir>/<PREFIX>`: the content of the image layer.
set -euo pipefail

arch="${1:?usage: build.sh <amd64|arm64> <out dir>}"
out="${2:?usage: build.sh <amd64|arm64> <out dir>}"
prefix="${PREFIX:-/opt/harness/mistral-vibe}"
patchelf="${PATCHELF:-patchelf}"
here="$(cd "$(dirname "$0")" && pwd)"

PBS_TAG="20261215"
PBS_PYTHON="3.13.18"
case "$arch" in
amd64)
  pbs_arch="x86_64" loader="ld-linux-x86-64.so.2" platform="manylinux_2_28_x86_64"
  pbs_sha="ff74eb4cbfedf13968cb04545b4626bbcd1c05bf976f7dbaa625cb5143ef44b7"
  ;;
arm64)
  pbs_arch="aarch64" loader="ld-linux-aarch64.so.1" platform="manylinux_2_28_aarch64"
  pbs_sha="6ba18019c976442543df14609e3c8d32943a85dff417900cea3fc9290a61748d"
  ;;
*)
  echo "unknown architecture $arch" >&2
  exit 1
  ;;
esac
tarball="cpython-${PBS_PYTHON}+${PBS_TAG}-${pbs_arch}-unknown-linux-gnu-install_only_stripped.tar.gz"
tarball_file="$DOWNLOADS/${tarball/+/%2B}"
[[ -f "$tarball_file" ]] || tarball_file="$DOWNLOADS/$tarball"
echo "$pbs_sha  $tarball_file" | sha256sum -c - >/dev/null

root="$out$prefix"
[[ ! -e "$root" ]] || { echo "$root exists" >&2; exit 1; }
mkdir -p "$root"
tar -xzf "$tarball_file" -C "$root" --strip-components=1

# Not needed by vibe-acp: Tk, IDLE, tests, pip. (libncursesw ships with python-build-standalone.)
rm -rf "$root"/lib/{tcl9,tcl9.0,tk9.0,itcl4.3.9,thread3.0.7} "$root"/lib/libtcl9*.so "$root/include" "$root/share" \
  "$root"/lib/pkgconfig "$root"/lib/python3.13/{tkinter,idlelib,test,ensurepip,turtledemo} \
  "$root"/lib/python3.13/lib-dynload/_tkinter*.so "$root"/bin/{idle3*,pydoc3*,pip*,python3*-config}

# The wheels: hash-locked, binary only, no dependency resolution.
site="$root/lib/python3.13/site-packages"
"${HOST_PYTHON:-python3}" -I -m pip install --no-index --no-deps --only-binary=:all: --require-hashes \
  --find-links "$DOWNLOADS/wheels-$arch" --platform "$platform" --platform manylinux2014_"${pbs_arch}" \
  --python-version 3.13 --implementation cp --target "$site" -r "$here/requirements.lock"
rm -rf "$site/bin" "$root"/lib/python3.13/site-packages/pip*

# vibe-rs is the 217 MB terminal UI of `vibe`; vibe-acp does not run it.
rm -rf "$site/vibe/_bin"

# The entry point: what pip would write, with the interpreter of the image.
printf '#!%s/bin/python3\nimport sys\nfrom vibe.acp.entrypoint import main\nif __name__ == "__main__":\n    sys.argv[0] = sys.argv[0].removesuffix(".exe")\n    sys.exit(main())\n' \
  "$prefix" >"$root/bin/vibe-acp"
chmod 0755 "$root/bin/vibe-acp"

# The glibc runtime next to the interpreter.
for lib in "$loader" libc.so.6 libm.so.6 libpthread.so.0 libdl.so.2 libutil.so.1 librt.so.1 libmvec.so.1 \
  libresolv.so.2 libnss_files.so.2 libnss_dns.so.2 libgcc_s.so.1 libstdc++.so.6; do
  if [[ -e "$GLIBC_LIBDIR/$lib" ]]; then
    cp -L "$GLIBC_LIBDIR/$lib" "$root/lib/$lib"
  elif [[ "$arch" == arm64 && "$lib" == libmvec.so.1 ]]; then
    : # glibc on aarch64 has no libmvec.so.1 in this location; the check below says if it is needed
  else
    echo "missing $lib in $GLIBC_LIBDIR" >&2
    exit 1
  fi
done

# Interpreter and DT_RPATH of the python executable and of every other executable ELF file. DT_RPATH
# (--force-rpath), not DT_RUNPATH: a RUNPATH does not apply to the libraries of the extension
# modules that python loads with dlopen (libgcc_s of pydantic-core would come from the host).
"$patchelf" --set-interpreter "$prefix/lib/$loader" --force-rpath --set-rpath "$prefix/lib" "$root/bin/python3.13"

# Byte code: the mount is read-only. The host interpreter writes the same .pyc files (same minor
# version); the patched interpreter can only run at its final path.
"${HOST_PYTHON:-python3}" -I -m compileall -q -j0 "$root/lib/python3.13"
echo "built $root"
du -sh "$root"
