"""The glibc runtime of the harness images that ship one (Mistral Vibe, design D1 of change
mistral-vibe-harness): the generalized `patched_binary` and the runtime files extracted from the
pinned Debian `.deb` packages.

The `.deb` files are `http_file` repositories declared in `MODULE.bazel` (names below). `ar` and
`tar` of the host extract the data tarball of a package in a genrule; the extraction is
architecture independent, the genrule picks the package of the target cpu with a select.
"""

# The ELF interpreter of each runtime, per target cpu, as a shell assignment for the genrule cmd.
_LOADER = {
    "musl": select({
        "@platforms//cpu:aarch64": "LOADER=ld-musl-aarch64.so.1",
        "@platforms//cpu:x86_64": "LOADER=ld-musl-x86_64.so.1",
    }),
    "glibc": select({
        "@platforms//cpu:aarch64": "LOADER=ld-linux-aarch64.so.1",
        "@platforms//cpu:x86_64": "LOADER=ld-linux-x86-64.so.2",
    }),
}

# `--force-rpath` writes a DT_RPATH, which (unlike a DT_RUNPATH) also applies to the libraries
# that extension modules loaded with dlopen need: with a RUNPATH, pydantic_core loaded the host's
# libgcc_s (design D1). The musl images keep DT_RUNPATH; their tests pass with it.
_RPATH_FLAGS = {
    "musl": "--set-rpath",
    "glibc": "--force-rpath --set-rpath",
}

def patched_binary(name, srcs, prefix, out = None, member = None, runtime = "musl"):
    """Copies a binary and sets its interpreter and library path to the runtime under `prefix`/lib.

    Args:
      name: target name.
      srcs: the (select of) source labels.
      prefix: where the image is mounted, e.g. `/opt/harness/opencode`.
      out: output file name, default `name`.
      member: file name to take from `srcs` when they are directories or several files (error
        when none is named so); default: `srcs` is the single binary.
      runtime: `musl` (default) or `glibc`: the loader name per cpu and, for glibc, a DT_RPATH
        instead of a DT_RUNPATH.
    """
    pick = "SRC=$<" if member == None else (
        "SRC=; for d in $(SRCS); do if [ -f $$d/{m} ]; then SRC=$$d/{m}; fi; done; " +
        "if [ -z \"$$SRC\" ]; then echo 'no {m} in $(SRCS)' >&2; exit 1; fi"
    ).format(m = member)
    native.genrule(
        name = name,
        srcs = srcs,
        outs = [out or name],
        cmd = _LOADER[runtime] + "\n" + pick + """
cp $$SRC $@
chmod u+w $@
$(execpath @multitool//tools/patchelf) \\
    --set-interpreter {prefix}/lib/$$LOADER \\
    {rpath_flags} {prefix}/lib $@
""".format(prefix = prefix, rpath_flags = _RPATH_FLAGS[runtime]),
        tools = ["@multitool//tools/patchelf"],
    )

# Debian binary package -> (base name of its `http_file` repositories in MODULE.bazel, the
# libraries it provides in the prefix). The full repository name is `<base>_linux_<arch>` with
# arch `amd64` or `arm64`. All packages put their libraries below `usr/lib/<triplet>/` of the
# data tarball (usrmerge); the genrule finds them by name, so the triplet never appears here.
# The loader comes from libc6 as well, but its file name differs per cpu, so it has its own
# genrules below.
_DEBS = {
    "libc6": (
        "glibc_libc6",
        [
            "libc.so.6",
            "libm.so.6",
            "libpthread.so.0",
            "libdl.so.2",
            "libutil.so.1",
            "librt.so.1",
            "libmvec.so.1",
            "libresolv.so.2",
            "libnss_files.so.2",
            "libnss_dns.so.2",
        ],
    ),
    "libgcc-s1": ("glibc_libgcc_s1", ["libgcc_s.so.1"]),
    "libstdc++6": ("glibc_libstdcxx6", ["libstdc++.so.6"]),
    # The NSS modules a foreign `/etc/nsswitch.conf` (Fedora) names, so the prefix never loads
    # them from the project image (spike task 1.2, design D1), and the libcap they need.
    "libnss-myhostname": ("glibc_libnss_myhostname", ["libnss_myhostname.so.2"]),
    "libnss-resolve": ("glibc_libnss_resolve", ["libnss_resolve.so.2"]),
    "libnss-systemd": ("glibc_libnss_systemd", ["libnss_systemd.so.2"]),
    "libcap2": ("glibc_libcap2", ["libcap.so.2"]),
}

_LOADERS = {
    "amd64": "ld-linux-x86-64.so.2",
    "arm64": "ld-linux-aarch64.so.1",
}

# Extracts the data tarball of the `.deb` in $(SRCS) and copies each of `libs` (found by name
# below usr/lib) to an output file of the same name. `-print -quit`, not `| head -1`: with
# `pipefail` a SIGPIPE from `head` would fail the genrule (the spike's test.sh bug). Modes are
# normalized: the `.deb` modes reach the output through `cp -L` and the tar extraction, and a
# library the sandbox user cannot read is useless (Debian ships libc.so.6 and the loader as
# 0755, the other libraries as 0644).
_EXTRACT_CMD = """\
set -e
D="$(@D)/.extract-{target}"
rm -rf "$$D"
mkdir -p "$$D"
member=$$(ar t $(SRCS) | grep -m1 '^data\\.tar')
ar p $(SRCS) "$$member" > "$$D/data.tar"
tar -xf "$$D/data.tar" -C "$$D"
for lib in {libs}; do
  src=$$(find "$$D/usr/lib" -name "$$lib" -print -quit)
  if [ -z "$$src" ]; then
    echo "{target}: $$lib not found in $(SRCS)" >&2
    exit 1
  fi
  cp -L "$$src" "$(@D)/$$lib"
  case "$$lib" in
    ld-linux-*|libc.so.6) chmod 0755 "$(@D)/$$lib" ;;
    *) chmod 0644 "$(@D)/$$lib" ;;
  esac
done
rm -rf "$$D"
"""

def glibc_runtime():
    """Genrules that extract the glibc runtime libraries from the pinned `.deb` repositories.

    Call once in the package that builds a glibc harness image; `glibc_runtime_files()` maps the
    outputs into the image layer. One genrule per Debian package picks the package of the target
    cpu with a select; the loader has one genrule per cpu because its file name differs.
    """
    for package, (repo, libs) in _DEBS.items():
        target = "glibc_" + repo.removeprefix("glibc_")
        native.genrule(
            name = target,
            srcs = select({
                "@platforms//cpu:aarch64": ["@{}_linux_arm64//file:file".format(repo)],
                "@platforms//cpu:x86_64": ["@{}_linux_amd64//file:file".format(repo)],
            }),
            outs = libs,
            cmd = _EXTRACT_CMD.format(target = target, libs = " ".join(libs)),
        )
    for arch, loader in _LOADERS.items():
        target = "glibc_loader_" + arch
        native.genrule(
            name = target,
            srcs = ["@glibc_libc6_linux_{}//file:file".format(arch)],
            outs = [loader],
            cmd = _EXTRACT_CMD.format(target = target, libs = loader),
        )

def glibc_runtime_files(dir = "/lib"):
    """The glibc runtime below `dir` of the image layer (a select).

    The files are the outputs of the genrules that `glibc_runtime()` creates in the same package.
    `dir` is the image path of the runtime directory, `lib/` at the image root for every harness
    image: the Mistral Vibe image mounts the image root at its prefix, so the files appear at
    `<prefix>/lib` in the sandbox, exactly where its executables' interpreter and DT_RPATH point.
    """
    files = {}
    for _package, (_repo, libs) in _DEBS.items():
        for lib in libs:
            files[dir + "/" + lib] = ":" + lib
    return select({
        "@platforms//cpu:aarch64": files | {dir + "/" + _LOADERS["arm64"]: ":" + _LOADERS["arm64"]},
        "@platforms//cpu:x86_64": files | {dir + "/" + _LOADERS["amd64"]: ":" + _LOADERS["amd64"]},
    })
