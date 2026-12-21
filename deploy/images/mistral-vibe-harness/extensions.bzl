"""Module extension for the Mistral Vibe harness image (design D1 of change mistral-vibe-harness).

Reads `requirements.lock` and declares one `http_file` repository per wheel file and
architecture (a pure-Python wheel gets one repository that both architectures use), plus the hub
repository `@vibe_wheels` whose BUILD groups the wheel files per architecture for the prefix
rule. The lock is the only source of truth: `cargo xtask update-mistral-vibe-lock` rewrites it,
and nothing here is generated into the source tree.

Lock line format (pip-compatible, the comment carries the wheel URLs in hash order):

    name==version --hash=sha256:<amd64> [--hash=sha256:<arm64>]  # <url-amd64> [<url-arm64>]

A pure-Python wheel (the same file on both platforms) has one hash and one URL. The
architecture of a file comes from its wheel platform tag (x86_64, aarch64, any).
"""

load("@bazel_tools//tools/build_defs/repo:http.bzl", "http_file")

_LOCK = Label("//deploy/images/mistral-vibe-harness:requirements.lock")

def _normalize(name):
    """PEP 503 normalization: lowercase, runs of -_. collapse to one -."""
    out = ""
    pending_sep = False
    for c in name.lower().elems():
        if c.isalnum():
            if pending_sep and out:
                out += "-"
            pending_sep = False
            out += c
        else:
            pending_sep = True
    return out

def _parse_lock(lock):
    """Parses the lock into a list of structs (name, version, arch, url, sha256, filename)."""
    files = []
    for line in lock.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        requirement, sep, comment = line.partition("  #")
        if not sep:
            fail("lock line without wheel URLs: " + line)
        tokens = [t for t in requirement.split(" ") if t]
        if len(tokens) < 2 or not tokens[0].count("==") == 1:
            fail("bad lock line: " + line)
        name, _, version = tokens[0].partition("==")
        hashes = []
        for token in tokens[1:]:
            if not token.startswith("--hash=sha256:"):
                fail("bad hash token in lock line: " + line)
            hashes.append(token[len("--hash=sha256:"):])
        urls = [u for u in comment.strip().split(" ") if u]
        if len(hashes) != len(urls) or len(hashes) > 2:
            fail("hashes and URLs disagree in lock line: " + line)
        for sha256, url in zip(hashes, urls):
            filename = url.rsplit("/", 1)[-1]
            files.append(struct(
                name = _normalize(name),
                version = version,
                arch = _arch_of(filename),
                url = url,
                sha256 = sha256,
                filename = filename,
            ))
    return files

def _arch_of(filename):
    """The target architecture of a wheel file, from its platform tag."""
    if not filename.endswith(".whl"):
        fail("not a wheel filename: " + filename)
    platform = filename[:-len(".whl")].split("-")[-1]
    if "x86_64" in platform:
        return "amd64"
    if "aarch64" in platform:
        return "arm64"
    if platform == "any":
        return "any"
    fail("cannot classify the platform tag of " + filename)

def _wheel_repo(f):
    return "vibe_wheel_" + f.name.replace("-", "_").replace(".", "_") + "_" + f.arch

def _hub_impl(repository_ctx):
    repository_ctx.file("WORKSPACE", "workspace(name = \"vibe_wheels\")")
    repository_ctx.file("BUILD", """\
package(default_visibility = ["//visibility:public"])

filegroup(
    name = "amd64",
    srcs = {amd64},
)

filegroup(
    name = "arm64",
    srcs = {arm64},
)
""".format(amd64 = repr(repository_ctx.attr.amd64), arm64 = repr(repository_ctx.attr.arm64)))

_hub = repository_rule(
    implementation = _hub_impl,
    attrs = {
        "amd64": attr.string_list(mandatory = True),
        "arm64": attr.string_list(mandatory = True),
    },
)

def _mistral_vibe_impl(module_ctx):
    files = _parse_lock(module_ctx.read(_LOCK))
    amd64 = []
    arm64 = []
    seen = {}
    for f in files:
        repo = _wheel_repo(f)
        if repo in seen:
            fail("two wheel files for the same package and architecture: " + repo)
        seen[repo] = True
        http_file(
            name = repo,
            url = f.url,
            sha256 = f.sha256,
            downloaded_file_path = f.filename,
        )
        label = "@{}//file:file".format(repo)
        if f.arch in ("amd64", "any"):
            amd64.append(label)
        if f.arch in ("arm64", "any"):
            arm64.append(label)
    _hub(name = "vibe_wheels", amd64 = amd64, arm64 = arm64)
    return module_ctx.extension_metadata(reproducible = True)

mistral_vibe = module_extension(implementation = _mistral_vibe_impl)
