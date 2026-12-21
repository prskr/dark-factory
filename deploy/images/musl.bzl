"""Shared parts of the harness images: binaries patched to run from the bundled musl runtime
(design D6 of iter3-opencode-harness) and the runtime files of the image layer.

`patched_binary` is generalized over the C runtime in `glibc.bzl` (design D1 of change
mistral-vibe-harness); this module keeps the musl signature and behavior of the existing images.
"""

load(":glibc.bzl", _patched_binary = "patched_binary")

def patched_binary(name, srcs, prefix, out = None, member = None):
    """Copies a binary and sets its interpreter and RUNPATH to the musl runtime under `prefix`/lib.

    Args:
      name: target name.
      srcs: the (select of) source labels.
      prefix: where the image is mounted, e.g. `/opt/harness/opencode`.
      out: output file name, default `name`.
      member: file name to take from `srcs` when they are directories or several files (error
        when none is named so); default: `srcs` is the single binary.
    """
    _patched_binary(
        name = name,
        srcs = srcs,
        prefix = prefix,
        out = out,
        member = member,
        runtime = "musl",
    )

def musl_runtime_files():
    """The loader and libraries of the musl runtime at `/lib` of the image layer (a select)."""
    return select({
        "@platforms//cpu:aarch64": {
            "/lib/ld-musl-aarch64.so.1": "@musl_runtime_linux_arm64//:lib/libc.so",
            "/lib/libgcc_s.so.1": "@musl_runtime_linux_arm64//:lib/libgcc_s.so.1",
            "/lib/libstdc++.so.6": "@musl_runtime_linux_arm64//:usr/lib/libstdc++.so.6",
        },
        "@platforms//cpu:x86_64": {
            "/lib/ld-musl-x86_64.so.1": "@musl_runtime_linux_amd64//:lib/libc.so",
            "/lib/libgcc_s.so.1": "@musl_runtime_linux_amd64//:lib/libgcc_s.so.1",
            "/lib/libstdc++.so.6": "@musl_runtime_linux_amd64//:usr/lib/libstdc++.so.6",
        },
    })
