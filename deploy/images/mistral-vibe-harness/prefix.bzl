"""Helpers for the Mistral Vibe harness image BUILD file (design D1 of change
mistral-vibe-harness): the mount path and the cmd of the :prefix_tar genrule, per target
architecture. A BUILD file may not define functions, so they live here.
"""

# Where the control plane mounts the image root (df-k8s mounts harness.mistralVibe.image here
# as an image volume); the interpreter and DT_RPATH of bin/python3.13 are patched to it, so it
# cannot change without a rebuild. The image holds the prefix content at its root, not below
# this path (fix round 6).
PREFIX = "/opt/harness/mistral-vibe"

# The manylinux platform tags pip may pick for the target architecture (CPython 3.13 wheels).
PIP_PLATFORMS = {
    "aarch64": "--pip-platform manylinux_2_28_aarch64 --pip-platform manylinux_2_17_aarch64 --pip-platform manylinux2014_aarch64",
    "x86_64": "--pip-platform manylinux_2_28_x86_64 --pip-platform manylinux_2_17_x86_64 --pip-platform manylinux2014_x86_64",
}

LOADERS = {
    "aarch64": "ld-linux-aarch64.so.1",
    "x86_64": "ld-linux-x86-64.so.2",
}

PBS_PYTHON = {
    "aarch64": "@pbs_linux_arm64//:bin/python3.13",
    "x86_64": "@pbs_linux_amd64//:bin/python3.13",
}

def prefix_cmd(arch):
    """The cmd of the :prefix_tar genrule for the target architecture `arch` ("aarch64"/"x86_64").

    The exec python is chosen by host architecture inside assemble_prefix.sh (the tools carry
    both python-build-standalone trees), so a cross build installs and compiles with the host's
    python; `arch` selects the content tree, the loader name and the pip platform tags.
    """
    return """
set -e
"$(location :assemble_prefix.sh)" \\
    --pbs-python "$(execpath {pbs_python})" \\
    --wheels-tar "$(location :wheels_tar)" \\
    --lock "$(location :requirements.lock)" \\
    --sitecustomize "$(location :sitecustomize.py)" \\
    --pyvenv-cfg "$(location :pyvenv.cfg)" \\
    --exec-python-amd64 "$(execpath @pbs_linux_amd64//:bin/python3.13)" \\
    --exec-python-arm64 "$(execpath @pbs_linux_arm64//:bin/python3.13)" \\
    --patchelf "$(execpath @multitool//tools/patchelf)" \\
    --loader {loader} \\
    {pip_platforms} \\
    --mount-path {prefix} \\
    --out "$@"
""".format(
        pbs_python = PBS_PYTHON[arch],
        loader = LOADERS[arch],
        pip_platforms = PIP_PLATFORMS[arch],
        prefix = PREFIX,
    )
