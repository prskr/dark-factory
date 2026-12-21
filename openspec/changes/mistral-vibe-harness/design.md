# Design

## Context

See proposal.md (Why). Current state:

- **Harness profiles** in `df-core/src/harness.rs` (`PROFILES`: `claude-code`, `opencode`). A profile declares:
  - wire APIs;
  - env variables for base URL, model and key;
  - CA variables, fixed variables and mounted variables;
  - prompt path and an optional settings path;
  - skill directories and session state directories;
  - an optional `ConfigDocument`, which today always goes to an environment variable (`OPENCODE_CONFIG_CONTENT`).
- **Harness files:** the control plane passes them in `Assign.harness.acp.files`, and the runtime writes them below `HOME` (`acp-harness`, "Harness files"). Only the prompt and Claude Code's static `settings.json` use this today.
- **Harness images** ship patched binaries: the musl loader and libraries under `lib/`, interpreter and RUNPATH set by patchelf (`deploy/images/musl.bzl`), no launcher (archived change `2026-11-05-iter3-opencode-harness`, design D6).
- **Factory tool detection:** `factory-agent/src/transcript.rs` (`translate_tool_call`) marks a tool call `FACTORY` only by the Claude prefix `mcp__factory__`.
- **Rate limits:** `factory-agent/src/harness.rs` (`parse_rate_limit`) matches error texts.
- **Harness restriction:** `CredentialScheme::ClaudeSubscription` is the only scheme bound to a harness (`check_scheme` in `harness.rs`).

### Research and spike (2026-12-18, continued 2026-12-19 in the provided sandbox)

Sources:
- research of Vibe 3.2.4: artifacts `mistral-vibe-harness-findings.md` and `mistral-subscription.md` of the chat that started this change;
- the image spike: artifact `vibe-image-spike.md`, prototype `deploy/images/mistral-vibe-harness/` at commit `08062e13`, PR #605. The prototype (`build.sh`, `test.sh`, `requirements.lock`, `README.md`) is on `main` since commit `fb989b5d`. This change replaces `build.sh` and `test.sh` with Bazel targets, regenerates the lock, and rewrites the README (task 7.3).
- the continued spike (task group 1, 2026-12-19): results recorded per task in `tasks.md` section 1; scratch logs outside the repo. Environment: Docker socket on aarch64 with x86_64 binfmt, all approved hosts reachable, Vibe CLI key; fake model server, test CAs and project image built in scratch. This sandbox intercepts TLS egress with a "microsandbox CA" (host-trusted); real-backend runs needed it via `SSL_CERT_FILE` — a sandbox property, not a product fact.

| Question | Result |
|---|---|
| ACP | `vibe-acp` speaks ACP v1 over stdio. It has `loadSession`, resume, fork, list and close; stdio and HTTP MCP servers. Without client fs/terminal capabilities it runs its tools itself. It refuses a file or `/dev/null` as stdout (a pipe works). `session/new` `mcpServers` stdio entries **require `env: []`** (`McpServerStdio.env` is required) — without it the server never starts (spike, 2026-12-19). |
| Auth | The key comes from `MISTRAL_API_KEY` or a provider's `api_key_env_var`. `authenticate` is not needed. |
| Configuration | `$VIBE_HOME/config.toml` (default `~/.vibe`). Every field can also be set as a `VIBE_<FIELD>` variable. `$VIBE_HOME` must be writable. Spike 2026-12-19 (task 1.7, source + live): `api_base` needs the `/v1` suffix (URL = `api_base` + `/chat/completions`); `backend = "generic"` works against an OpenAI-compatible server; `enable_builtin_models` exists (without it and without `[[models]]`, config load fails "No models are configured"); `disabled_tools = ["web_search"]` removes the tool from the request's tools list (live request log); a trusted project `.vibe/config.toml` overrides the user config key by key (live: repo `active_model` won, generated provider and `disabled_tools` still applied); `trusted_folders.toml` is `trusted = […]`, `untrusted = […]`. |
| Providers | `[[providers]]` with `api_base`, `api_key_env_var`, `api_style` (`openai`, `openai-responses`, `anthropic`) and `backend` (`mistral`, `generic`); `[[models]]`; `active_model`. An `api_base` outside `mistral.ai` counts as self-hosted and turns off GrowthBook and Sentry. |
| Outbound traffic | Telemetry, Sentry, GrowthBook, model catalogue, update checks, connectors, PR monitoring, OTel and title generation. `web_search` calls the Mistral API directly with its own key. Spike 2026-12-19: with the D2 document (all off, pinned model) a live run made **only** `POST /v1/chat/completions` requests (fake-server request log); the model-catalogue fetch is skipped without a Mistral platform credential / with a `generic` backend and its wait is capped at 5 s (`MODEL_CATALOG_WAIT_CAP_SECONDS`) and skipped when `active_model` is pinned. **Admin-managed config**: fetched from `{vibe_base_url}/api/v1/code/managed-config` at start when a Mistral-backend provider exists (2 s timeout, 3 tries, fail-open, cached in `managed_config_cache.json`); `vibe_base_url` derives from `api_base` only for the `https://api.<tenant>` shape (`api.mistral.ai` → `chat.mistral.ai`), else defaults to `https://chat.mistral.ai`. **Verified by the task 7.6 live test (2026-12-19), correcting the first spike reading:** Vibe merges its `DEFAULT_PROVIDERS` into the effective config by name, so the built-in `mistral` provider (backend `mistral`, `api_key_env_var MISTRAL_API_KEY`) is present next to `df` even with the D2 document's `backend = "generic"`, and the run's explicit `MISTRAL_API_KEY` satisfies its credential check — the fetch to `chat.mistral.ai` fired anyway, fail-open, leaving no cache file on failure (which is why the spike's cache-file check missed it). The generated document therefore replaces the built-in `mistral` provider by name with a `backend = "generic"` entry at the gateway endpoint (board decision, D2), so no Mistral-backend provider exists and no fetch is attempted (verified live in `:live_test`, scenario "Start without egress"). |
| CA | `SSL_CERT_FILE`/`SSL_CERT_DIR` are added to the system store (truststore) and certifi; `REQUESTS_CA_BUNDLE` is not read. Confirmed only in a plain Python TLS test against a private CA (system store on and off; with the store off the CA needs SKID/AKID/KeyUsage), not in a live Vibe session. Background for D9: Vibe gets the CA through `DF_HARNESS_CA_FILE`, which task 1.4 verifies. With the system store off, Python 3.13's strict X.509 checks need a CA with SKID/AKID/KeyUsage. **Spike 2026-12-19 (tasks 1.4/1.5): `DF_HARNESS_CA_FILE` + the image's `sitecustomize.py` verified live** (D9 has the final hook). Nuance found in 1.5: on Debian-style stores `SSL_CERT_FILE` alone does **not** replace a tool's CA store — the default capath (`/etc/ssl/certs`, hashed) still applies; the store is fully replaced only when `SSL_CERT_DIR` is also pointed away. See D9 and task 1.5. |
| Paths | User instructions: `$VIBE_HOME/AGENTS.md`, plus the project's `AGENTS.md` (found by walking up). Skills: `$VIBE_HOME/skills`, `~/.agents/skills`, `<project>/.vibe/skills`, `<project>/.agents/skills`. Sessions: `$VIBE_HOME/logs/session/`. Trust: `$VIBE_HOME/trusted_folders.toml`. |
| MCP tool names | **Spike 2026-12-19 (corrects the earlier source reading): Vibe 3.2.4 names ACP stdio MCP tools `mcp_<server>.<tool>`** — captured live: ACP `tool_call` `title` "mcp_factory.recall", `_meta.tool_name` "mcp_factory.recall" (bash tool: `title` "bash: <cmd>", `_meta.tool_name` "bash"). MCP tools are **not in the initial tools list**: they are discovered via `search_tool_functions` (best_match, then details with exact `functions` names) and called through `run_typescript` (`tools.mcp_factory.recall(...)`); the ACP projection surfaces the inner call as the `mcp_factory.recall` tool_call. Direct top-level calls to discovered tools are rejected until the details-mode load. D4 must strip an optional `mcp_` as well (see D4). |
| Re-exec | The background worker starts as `sys.executable -P -c …`, the PTY helper as `sys.executable -P -m …_posix_helper`. Both commands work with the patched interpreter (test.sh reexec check, all eight 1.1 runs; direct `-P` tests in 1.4). Spike 2026-12-19: **neither spawns in short observed sessions** — the worker starts on first background job (worktree sweep skipped without managed worktrees, 45 s delay, 60 s idle timeout; skill cleanup daily), the PTY helper only when a managed PTY terminal is created (the non-interactive bash tool runs `/usr/bin/bash -c` directly). `-P` keeps `site`/`sitecustomize` (verified live). |
| Image (amd64, Debian 13 host) | Every native module imports. With RUNPATH, `pydantic_core` loaded the host's `libgcc_s` (RUNPATH does not apply to libraries that `dlopen`ed extension modules need); DT_RPATH fixes it. The ACP `initialize` and `session/new` smoke test passes. Size: 388 MB unpacked, ~126 MB `gzip -6`. 97 wheels, the same package set on x86_64 and aarch64. |
| Image spike continued (2026-12-19, tasks 1.1/1.2) | **All eight `test.sh` runs pass** (`initialize` + `session/new`) in `debian:trixie-slim`, `debian:bookworm-slim`, `fedora:latest`, `alpine:3` × amd64 (binfmt) and arm64; `LD_DEBUG=libs` shows only prefix libraries in all eight (47 libs arm64, 49 amd64). 369/392 MB unpacked. glibc pins: Debian 13 trixie `libc6 2.41-12+deb13u5`, `libgcc-s1`/`libstdc++6 14.2.0-19` (D1). **NSS finding**: Fedora's `nsswitch.conf` makes the prefix load foreign `libnss_myhostname`/`libnss_resolve`/`libnss_systemd` from the project image (the latter with fatal undefined symbols newer than the prefix glibc); fixed by shipping Debian-built modules + `libcap` in the prefix (D1) — post-fix zero libraries from outside the prefix. Debian's `files`/`dns` are built into glibc 2.41 (no module loads); Alpine name resolution works. Prototype `test.sh` aborts on hosts where `find` propagates `readelf`'s exit 1 on the text script `bin/vibe-acp` under `pipefail` (scratch shim used; fix proposed for 7.5). |
| User site (2026-12-19, task 1.3) | **`site` is a frozen module in python-build-standalone 3.13.18+20261215** — editing `lib/python3.13/site.py` has no effect. The working "user site off" mechanism is a prefix `pyvenv.cfg` with `include-system-site-packages = false` (the frozen `venv()` honors it): user site off, prefix `sitecustomize` wins over a planted one, plant ignored in main and `-P` re-exec processes. Without it, a planted user-site `sitecustomize.py` shadows the prefix's (user site precedes prefix site-packages). See D1. |
| Not tested | Alpine, arm64, a foreign glibc host, a live model run (worker, PTY, MCP naming, instance CA), rate-limit texts, `trusted_folders.toml` format. `session/new` takes ~20 s without network (model catalogue and connector timeouts). **Most of this is now tested (2026-12-19, tasks 1.1–1.8 — see the rows above and `tasks.md` section 1). Still open:** which Mistral allowance a Vibe key is charged through the gateway (task 9.3, needs the Mistral console); the background worker/PTY helper observed live in a long session (they start on demand; their re-exec commands are verified). The Studio-key half of 1.8 was open here and is done now (fix round 3, run by the user). |
| Subscription | Vibe CLI keys (chat.mistral.ai, Code › Extensions) are rate-limited per user, are for Vibe, and work with any `api_base`. Studio keys are standard API keys. Board test: both key types work in a neutral client (Jan) and list the same models. Which allowance a Vibe key is charged to through the gateway is unverified. **Spike 2026-12-19 (task 1.8, Vibe key):** `/v1/models` lists 66 models; every D6 preset model except `zai-glm-5-4` is listed (`max_context_length` 1048576 each; no max-output field exists) and answers one chat request (HTTP 200). `zai-glm-5-4` is not listed and answers **403 `api_key_scope_not_allowed` (code 1912)** — not available for vibe-scope keys; D6 replaces it with `zai-glm-5` (listed, answers 200). Studio-key half open at the time (no Studio key); done in fix round 3, run by the user — every preset model answered with both key types. |

## Goals / Non-Goals

**Goals:**
- A persona with harness `mistral-vibe` runs the demo scenario with a Mistral Studio key, a Vibe CLI key, or any provider on one of Vibe's three wire APIs.
- Only the inference endpoint, the Git proxy and tool traffic through the egress proxy are needed.
- The harness image starts in any project image (glibc or musl, amd64 or arm64) and takes no libraries or language runtime from the project image.
- Factory tool detection no longer needs a prefix per harness.

**Non-Goals:**
- Vibe modes, config options, slash commands and images: backlog (proposed at archive). The in-flight session-options and slash-commands changes are the place for them.
- Vibe's ACP `usage_update` as usage source: rejected (ADR-0050).
- A smaller image (one `_native` library, removing unused wheels): backlog (proposed at archive).
- Harness registry and Generic ACP: DF-27.

## Decisions

### D1: Image as a glibc prefix (option A, board decision)

`deploy/images/mistral-vibe-harness` builds one prefix whose content sits at the **image root**; df-k8s mounts the image root at `/opt/harness/mistral-vibe` (an image volume), so the tree below is the layout both in the image (relative to its root) and at the mount path in the sandbox. The absolute paths inside the files — the `vibe-acp` shebang, the interpreter and DT_RPATH of `bin/python3.13` — name the mount path. (Fix round 6: the first build tarred the prefix below `opt/harness/mistral-vibe/` inside the image, so a sandbox mount landed the content at `/opt/harness/mistral-vibe/opt/harness/mistral-vibe/...` and the adapter could not start; the image tests mounted that subdirectory and hid it.)

```text
bin/python3 -> python3.13   patched: interpreter lib/ld-linux-<arch>.so.<n>, DT_RPATH lib/
bin/vibe-acp                #!/opt/harness/mistral-vibe/bin/python3, imports vibe.acp.entrypoint
pyvenv.cfg                  include-system-site-packages = false (user site off; site is frozen, see below)
lib/                        loader, libc, libm, libpthread, libdl, libutil, librt, libmvec (amd64),
                            libresolv, libnss_files, libnss_dns, libgcc_s, libstdc++,
                            libnss_myhostname, libnss_resolve, libnss_systemd, libcap (1.2 fix)
lib/python3.13/             stdlib without tkinter, idlelib, test, ensurepip; .pyc precompiled
lib/python3.13/site-packages/  wheels of requirements.lock, without vibe/_bin (vibe-rs),
                            plus sitecustomize.py (D9)
```

- **Python:** python-build-standalone `cpython-3.13.18+20261215-<arch>-unknown-linux-gnu-install_only_stripped`, as `http_archive` with `sha256`.
- **glibc:** the Debian packages `libc6`, `libgcc-s1` and `libstdc++6` per architecture, as `http_file` with `sha256` from `snapshot.debian.org`. **Pinned by the spike (task 1.2, 2026-12-19): Debian 13 (trixie)** — current stable, matches the `debian:trixie-slim` test image and the first spike's host; glibc 2.41 ≥ the 2.28 the manylinux_2_28 wheels need:
  - `libc6 2.41-12+deb13u5` — amd64 sha256 `b59b0625cd1a791375d40dab23a4d5d3d0641e3d0a773501becdc3725b7f99cf`, arm64 `0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5` (snapshot archive `20261114T144101Z`, pool `main/g/glibc`);
  - `libgcc-s1 14.2.0-19` — amd64 `3c71917b490d1a17aed43196a2787a256ecf060526cdb20216a74bedc061b150`, arm64 `1108bc87879833d6d9a145f22a4a15cddb34e065b4b5f4b97bee586adbac2851`;
  - `libstdc++6 14.2.0-19` — amd64 `ab1fa05837aa7a92aae748fd07a18a35f7d18bb4a71c4724fe2bbf0e32089de0`, arm64 `6669b0c52a2e7c6af9adfdabce3ff6e286065cdfbc7b85280862b5f799daebee` (both from gcc-14, archives `20250315T204837Z` amd64 / `20250317T031857Z` arm64, pool `main/g/gcc-14`).
- **NSS modules (spike 1.2 finding + fix):** Fedora's `nsswitch.conf` makes the prefix load foreign `libnss_myhostname.so.2`, `libnss_resolve.so.2` (host lookups) and `libnss_systemd.so.2` (non-local user lookup, with fatal undefined symbols newer than the prefix glibc) from the project image. The prefix therefore also ships Debian-built `libnss_myhostname.so.2`, `libnss_resolve.so.2`, `libnss_systemd.so.2` (systemd `257.13-1~deb13u1`, snapshot `20260503T204801Z`, pool `main/s/systemd`; sha256 amd64 `5b7ac96d…ebda5489` / `1fa3ee1c…d037b3` / `65ed2eef…d8d233b`, arm64 `62c8f821…beb95c` / `9c425b2e…641149` / `13e8ced6…e909d997b`) and `libcap.so.2` (libcap2 `2.75-10+deb13u1+b3`, snapshot `20260713T143636Z`; sha256 amd64 `89fc4d34…c8295bf67`, arm64 `863aa5b9…297c811581`; NEEDED by all three). Post-fix, zero libraries load from outside the prefix on Fedora, Debian and Alpine, both architectures. Debian's `files`/`dns` are built into glibc 2.41 (no module loads); Alpine name resolution works.
- **Wheels:** `requirements.lock`, with `name==version --hash=<amd64> --hash=<arm64>` per wheel. The wheels are `http_file` inputs. One genrule runs `pip install --no-index --no-deps --only-binary=:all: --require-hashes --target` with the exec platform's python-build-standalone. The same Python runs `compileall` (same minor version), so the build needs no host Python and reaches no index.
- **Lock update:** a Bazel target `//deploy/images/mistral-vibe-harness:update_lock` runs the exec platform's python-build-standalone. No host Python is needed, so it works in agent sandboxes and on the Renovate runner. Steps:
  1. Run `pip download --only-binary=:all: --python-version 3.13 --implementation cp` for `mistral-vibe==<VIBE_VERSION>`, once per platform (`manylinux_2_28`/`manylinux2014` for `x86_64` and `aarch64`, as in the prototype `README.md`).
  2. Check that both platforms resolve the same package set.
  3. Write `requirements.lock` (both hashes per wheel).

  `MODULE.bazel` has no `load()`, so a module extension (`deploy/images/mistral-vibe-harness/extensions.bzl`, used with `use_extension`) reads `requirements.lock` and declares one `http_file` per wheel and architecture. The lock is then the only source of truth, and nothing else is generated.

  `cargo xtask update-mistral-vibe-lock` wraps that target, so Renovate can call it as a post-upgrade task. It needs `pypi.org` and `files.pythonhosted.org`, and must be added to `RENOVATE_ALLOWED_COMMANDS` in `.github/workflows/renovate.yaml`.
- **Patching:** `--force-rpath` writes DT_RPATH. A new `deploy/images/glibc.bzl` holds `glibc_runtime_files` (it extracts the libraries from the `.deb` files) and a generalized `patched_binary` with a `runtime` argument (`musl`/`glibc`: loader name, `--force-rpath`). `musl.bzl` keeps its behavior.
- **Environment:** no launcher. No `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH`: they would leak into the agent's tools. python-build-standalone finds its prefix from the path of its executable. No `PYTHONDONTWRITEBYTECODE` either: the byte code is precompiled, CPython ignores a failed `__pycache__` write on the read-only mount, and the variable would reach every Python tool the agent runs.
- **User site off:** the prefix ships a **`pyvenv.cfg` with `include-system-site-packages = false`** (at the prefix root or `bin/`).
  - Why: the harness and every tool share `HOME=/data/home`, so they share `~/.local/lib/python3.13/site-packages`. CPython adds it before the prefix's `site-packages` (verified in 3.13 `site.py` `main()`: `addusersitepackages` runs before `addsitepackages`). A `pip install --user` or a `sitecustomize.py` that a tool puts there would shadow Vibe's packages and the CA hook (D9), and its `.pth` files would run at every start. It would also carry over to later runs on the task volume.
  - **Spike finding (task 1.3, 2026-12-19): editing `lib/python3.13/site.py` does not work** — `site` is a **frozen module** in python-build-standalone 3.13.18+20261215 (`_imp.is_frozen('site')` is True), so the frozen copy (with `ENABLE_USER_SITE = None`) always runs and the file edit is inert. The originally planned `ENABLE_USER_SITE = False` edit in `site.py` is therefore replaced by the `pyvenv.cfg` mechanism: the frozen `venv()` reads `pyvenv.cfg` next to the executable and sets `ENABLE_USER_SITE = False` when `include-system-site-packages = false` (it also adds the prefix's site-packages before the user site). Verified live: user site off, a planted user-site `sitecustomize.py`/package ignored in the main process and in `-P` re-execs, the prefix's `sitecustomize` wins; control run without `pyvenv.cfg` loads the plant. The `-s` shebang flag remains insufficient (Vibe re-executes `sys.executable` without it). Task 7.3 ships the `pyvenv.cfg`; task 7.4's structure test checks it (not the `site.py` edit).
- **Project image variables:** the harness inherits the pod environment. A project image that sets `PYTHONPATH`, `PYTHONHOME` or `PYTHONUSERBASE` reaches Vibe's interpreter too. The profile adds none of them.
  - The runtime does not remove them: the agent's tools need them, and the harness passes its environment on to them.
  - Task 1.3 measures the effect of a `PYTHONPATH` on Vibe. The guide names it as a known limitation: a project image should not set `PYTHONHOME`, and should keep `PYTHONPATH` free of packages that Vibe also uses.
- **Tests:**
  - a `structure_test` (`readelf`: interpreter, DT_RPATH, no DT_RUNPATH, NEEDED libraries all in `lib/`, no `vibe-rs`; since fix round 6 also the layout as the sandbox sees it: `bin/vibe-acp`, `bin/python3.13` and the loader in `lib/` at the image root, no `opt/` directory);
  - an ACP `sh_test` `:test` (tags `external`, `no-sandbox`) that mounts the image in `debian:trixie-slim`, `debian:bookworm-slim`, `alpine:3` and `fedora:latest`, and runs `initialize` and `session/new`. Fedora is the foreign glibc: not a Debian build, with its own NSS modules;
  - a `:live_test` against a fake model server image (`deploy/images/fake-model-server`, new, built by Bazel and pinned like the other test images). It uses a test project image `deploy/images/vibe-test-project` (new): `debian:trixie-slim` plus `python3`, `ca-certificates` and a second test CA added with `update-ca-certificates`. With it, a tool's HTTPS request can be checked against a CA in the project image's system store, without public internet.
  - The test CAs are issued like the chart's cert-manager CA issuer issues the instance CA (same extensions, including SKID/AKID/KeyUsage), so the strict X.509 checks of Python 3.13 see the same certificate shape as in production.

  The Harness images workflow runs all three on amd64 (`ubuntu-latest`) and arm64 (`ubuntu-24.04-arm`). Today that workflow runs only the structure test on arm64, so it needs a new arm64 job.

Alternatives:
- **B, musl prefix with musllinux wheels.** Rejected: there are no musllinux aarch64 wheels, so the Rust extensions would need to be built from source for arm64 at every upgrade.
- **C, the PyInstaller onedir release.** Upstream builds it from `vibe-acp.spec` (checked at commit `c4b1c91a`). It is not a single binary: it is a glibc-linked bootloader `vibe-acp` plus `_internal/`, which holds CPython, the extensions and the `vibe-rs` TUI (`collect_rust_tui`). Rejected:
  - On Linux the bootloader sets `LD_LIBRARY_PATH` to `_internal/`, which leaks into tools. PyInstaller documents this; it is not tested with Vibe.
  - Alpine would still need our glibc runtime, and patchelf on PyInstaller executables is fragile.
  - It is not smaller, because it ships `vibe-rs`.

  One detail carries over: the spec adds a runtime hook `pyinstaller/runtime_hook_truststore.py` that calls `truststore.inject_into_ssl()` before the app starts. Our prefix makes the same call in its own `sitecustomize.py`, which also adds the instance CA (D9). That affects only the image's interpreter, not the agent's tools.
- **D, amd64 only.** Rejected: arm64 users would get no Vibe.
- **RUNPATH as in `musl.bzl`.** Rejected: host `libgcc_s` wins for `dlopen`ed extension modules (spike).

Trade-off: about 126 MB gzipped per architecture, which is more than the other harness images. The image pull happens once per node and tag (image volume). ADR-0083 records the general rule.

### D2: Configuration document as a file, fixed files

`ConfigDocument` gets a delivery: `Env(&'static str)` (OpenCode, unchanged) or `File(&'static str)` (path below `HOME`). The control plane puts a `File` document into `Assign.harness.acp.files`. The profile also gets `fixed_files: &'static [(&'static str, &'static str)]` for files with constant content (Vibe's `trusted_folders.toml`). `check_skill_paths` treats the document file and the fixed files as harness files, so no skill directory may contain them. `df-proto` does not change.

Vibe's document, rendered by `df-core/src/harness/mistral_vibe.rs`:

```toml
active_model = "<model>"
default_approval_policy = "auto-approve"
enable_telemetry = false
enable_model_catalog = false
enable_builtin_models = false
enable_update_checks = false
enable_connectors = false
enable_pr_monitoring = false
enable_otel = false
vibe_base_url = "https://<gateway>/inference"  # first-party requests (managed config) stay at the gateway (D10)
# No disabled_tools: web search is a built-in connector in 3.2, off through enable_connectors (D10).

[session_logging]
generate_titles = false

[[providers]]
name = "df"
api_base = "https://<gateway>/inference/v1"
api_key_env_var = "MISTRAL_API_KEY"
api_style = "openai"            # "openai-responses", "anthropic" by the model's wire API
backend = "generic"             # "mistral" for a provider of kind mistral (D10)

[[providers]]
name = "mistral"               # replaces Vibe's built-in provider by name (see below)
api_base = "https://<gateway>/inference/v1"
api_key_env_var = "MISTRAL_API_KEY"
api_style = "openai"            # by the model's wire API, as `df`
backend = "generic"

[[models]]
name = "<model>"
provider = "df"
alias = "<model>"
```

- **Key names:** the `enable_*` keys, `default_approval_policy`, `session_logging.generate_titles`, the provider and model keys and `api_style` come from the Vibe source (research). The Vibe configuration docs also name `enable_model_catalog`, `enable_builtin_models` and `disabled_tools`.
- **Verified against 3.2.4 by task 1.7 (2026-12-19, source + live):** `api_base` takes the `/v1` suffix (the request URL is `api_base` + `/chat/completions`); `backend = "generic"` works against an OpenAI-compatible server (live tool-call conversation); `enable_builtin_models` exists (without it and without `[[models]]`, config load fails "No models are configured"); `disabled_tools = ["web_search"]` removes the tool from the request's tools list (live request log); a trusted project `.vibe/config.toml` overrides the user config key by key (live: repo `active_model` won, generated provider and `disabled_tools` still applied). **Admin-managed configuration:** Vibe fetches `{vibe_base_url}/api/v1/code/managed-config` at start when a Mistral-backend provider exists (2 s timeout, 3 tries, fail-open, cached in `managed_config_cache.json`); `vibe_base_url` derives from `api_base` only for the `https://api.<tenant>` shape, else defaults to `https://chat.mistral.ai`. **Corrected by the task 7.6 live test (2026-12-19):** the first note here — "with this document's `backend = "generic"` no fetch happens" — was wrong. Vibe merges its `DEFAULT_PROVIDERS` into the effective config by name, so the built-in `mistral` provider (backend `mistral`, `api_key_env_var MISTRAL_API_KEY`) is always present next to `df`, and the run's explicit `MISTRAL_API_KEY` satisfies its credential check: the fetch to `chat.mistral.ai` fired anyway, fail-open and leaving no cache file on failure, which is why the spike missed it. **Fix (board decision, option A):** the document defines a second provider named `mistral` with `backend = "generic"` at the gateway endpoint; Vibe's union merge replaces the built-in provider by name, `get_mistral_provider()` finds no Mistral-backend provider, and no first-party call is attempted. Verified live in `:live_test`: with the entry the DNS log shows only the model server and every case passes.
- **`trusted_folders.toml`:** a fixed file that trusts `/data/repo`. Format verified (task 1.7): `trusted = ["/data/repo"]`, `untrusted = []`.
- **Alternative:** `VIBE_*` variables for static settings and a file for providers. Rejected: one file is easier to test and read, and the variables would leak into tools.
- **Repository configuration (board decision):** Vibe merges a trusted project `.vibe/config.toml` over `~/.vibe/config.toml`, so a repository setting overrides the generated one (Vibe docs, "Configuration precedence"). This is accepted. A repository may pick another model or provider for its runs, as the planned per-run session options will let the user do. Why this is safe enough:
  - The sandbox has no credential: a redirected provider gets no real key, whichever variable it names, and every request still goes through the gateway or the egress proxy (ADR-0010, ADR-0050).
  - `VIBE_DISABLE_EXTERNAL_MONITORING=1` ranks above both files, and a project file can turn telemetry off but not on.
  - A redirect to a host the egress policy does not allow fails visibly in the run.
  - **Rejected:** pinning the settings in `VIBE_*` variables, which rank above the project file (per-run session options would still rank above them). Providers and models are lists of tables: a project file that replaces them would leave a pinned `VIBE_ACTIVE_MODEL` without its model, so a reliable pin needs list-valued variables, which are unverified. It adds variables and a spike check for little gain, because the gateway and the egress policy already bound what an override can do.
  - **Rejected:** not trusting the workspace. Vibe would then skip the repository's `AGENTS.md`. Also, the ACP adapter might ask for trust at run time, and the runtime approves every permission request, so the workspace would be trusted anyway.
- **Alternative:** a `VIBE_HOME` outside `HOME`. Rejected: the default `~/.vibe` is already on the task volume.

### D3: Harness profile `mistral-vibe`

| Field | Value |
|---|---|
| wire APIs | OpenAI Chat Completions, OpenAI Responses, Anthropic Messages |
| `base_url_var`, `model_var` | none (both in the document) |
| `key_var` | `MISTRAL_API_KEY` (placeholder) |
| `subscription_key_var` | none |
| `ca_vars` | `DF_HARNESS_CA_FILE` (D9) |
| `fixed_vars` | `VIBE_DISABLE_EXTERNAL_MONITORING=1` |
| `mounted_vars` | none |
| `system_prompt_path` | `.vibe/AGENTS.md` |
| `settings_path` | none |
| config | `File(".vibe/config.toml")`, D2 |
| `fixed_files` | `.vibe/trusted_folders.toml` |
| `skills_dir` | `.vibe/skills` |
| `other_home_skill_dirs` | `.agents/skills` |
| `repository_skill_dirs` | `.vibe/skills`, `.agents/skills` |
| `session_state` | `.vibe/logs/session` |

`PROFILES` grows from 2 to 3. `HarnessConfig` gets `mistral_vibe: MistralVibeConfig` (`harness.mistralVibe`: `image` default `ghcr.io/prskr/dark-factory/mistral-vibe-harness:3.2.4`, `adapterCommand` default `["/opt/harness/mistral-vibe/bin/vibe-acp"]`, `env`). A `df-db` migration extends `personas_harness_check` with `mistral-vibe`.

### D4: Factory tool detection by name

The runtime serves the factory MCP server itself (`factory-agent mcp`, server name `factory`), so it knows the factory tool names. `translate_tool_call` takes the tool name from ACP `_meta.tool_name` when present, otherwise from the ACP name, otherwise from the title. It strips an optional `mcp__` **or `mcp_`** prefix, then needs `factory`, one separator of `__`, `.`, `_` or `/`, and a name from the factory tool list.

- Claude Code (`mcp__factory__x`) and Vibe (`mcp_factory.x`) both match.
- **Spike finding (task 1.3, 2026-12-19) — reviewers please confirm this rule change:** Vibe 3.2.4 names ACP stdio MCP tools **`mcp_<server>.<tool>`**, not `<server>.<tool>` as this design first assumed from source reading. Captured live in every run: ACP `tool_call` `title` "mcp_factory.recall", `_meta.tool_name` "mcp_factory.recall". The original rule (strip only `mcp__`) would not match; stripping an optional `mcp_` as well does. Also captured: Vibe offers MCP tools through `search_tool_functions` discovery and the model calls them via `run_typescript` (`tools.mcp_factory.recall(...)`); the ACP projection surfaces the inner call as a `tool_call` with `_meta.tool_name` "mcp_factory.recall", so name-based detection still sees the factory tool name. Task 5.1's transcript test pins the captured call.
- OpenCode is not covered. By default it offers MCP tools only through its code mode: the model sends one code tool call with a JS body such as `tools.factory.recall({...})`, so the ACP name is not a factory tool name. Its factory calls stay unmarked, as today. Detecting them belongs with the factory's own code mode (#557).
- `ext` tools and harness tools such as `factory_reset` do not match.

Alternative: a tool prefix per profile, passed in `Assign`. Rejected: one more field per harness, and it fails for a harness that changes its naming. Alternative: match the ACP tool call to the MCP call it caused. Rejected: there is no shared id, and matching by time is fragile.

### D5: Rate-limit texts

`parse_rate_limit` stays one function for all harnesses. Task 1.6 captures Vibe's error texts for a 429 from the gateway (and for a Mistral 429 body), and adds them to the matched phrases as fixtures. If Vibe passes `rate_limited` in the ACP error data, the existing data check already matches.

### D6: Mistral keys are plain `bearer` providers (board decision)

- **No new credential scheme.** A Studio key and a Vibe CLI key are both a `bearer` provider at `https://api.mistral.ai`. Both work in any client and list the same models (board test), so a scheme is not needed technically.
- **Preset:** one "Mistral" preset: kind `mistral` (D10), OpenAI Chat Completions at `https://api.mistral.ai`, scheme `bearer`, models `mistral-5-flash`, `mistral-5-nano`, `mistral-large-4`, `zai-glm-5`, `zai-glm-5-3-flash`, `zai-glm-5-3` and `deepseek-v4-1-flash-1017`, each with context window 1048576 and max output tokens 262144 (`mistral-5-flash`, `mistral-5-nano`, `mistral-large-4`), 131072 (`zai-glm-5`, `zai-glm-5-3-flash`, `zai-glm-5-3`) or 1048576 (`deepseek-v4-1-flash-1017`) — the limits the operator set when running task 1.8 (`/v1/models` lists no max output tokens). Task 1.8 checks that each answers.
- **Spike result (task 1.8, 2026-12-19, Vibe CLI key):** `/v1/models` lists 66 models; every preset model except `zai-glm-5-4` is listed (`max_context_length` 1048576 each; `/v1/models` has no max-output-tokens field) and answers one chat request (HTTP 200). **`zai-glm-5-4` is not listed and answers 403 `api_key_scope_not_allowed` (code 1912)** — not available for vibe-scope keys — so the preset replaces it with **`zai-glm-5`** (listed, `max_context_length` 1048576, answers HTTP 200 with the Vibe key). **Update (fix round 3 — the user ran the Studio-key half by hand):** every preset model answered one request with both a Studio key and a Vibe CLI key, and `/v1/models` listed a context window of 1048576 for each. `zai-glm-5-4` is probably not released yet (the 403 with the Vibe key); the user decided to keep `zai-glm-5`. The output limits of the preset bullet above are the user's. Task 1.8 is done.
- **Terms:** Mistral may restrict Vibe keys to its own client. The guide says that a Vibe key belongs only to `mistral-vibe` personas. Nothing enforces it.
- **Gateway headers:** the gateway already forwards `User-Agent` and does not change bodies, so Vibe's `User-Agent` reaches Mistral, which may use it to tell Vibe from other clients. A gateway test pins this (`inference-endpoint`).
- **Rejected:** a scheme `mistral-vibe-key` bound to the `mistral-vibe` harness, like `claude-subscription`. It costs a proto value, a migration, a form option and a harness check, for a terms rule that is not confirmed. It can be added later without breaking anything, if Mistral enforces it.

### D7: Spike first (task group 1)

The spike continues in a sandbox environment that a board member provides first. The full list is the prerequisite of task group 1:
- a container socket with Debian and Alpine images;
- amd64 and arm64;
- the approved network hosts;
- `patchelf`;
- a fake model server with TLS from a private CA;
- for tasks 1.8 and 9.3: a Mistral Studio key, a Vibe CLI key with access to the Mistral console, and the host `api.mistral.ai`.

The first spike sandbox had no container socket, no arm64 and no model backend.

The spike's results go into this change's design ("Research and spike" table) and fix the open values. **Status after task group 1 (2026-12-19): option A did not fail on Alpine or arm64 — all eight ACP runs and all live runs pass — so implementation proceeds.** The open values, now resolved:
- the Debian pins — resolved (D1: trixie `libc6 2.41-12+deb13u5`, `libgcc-s1`/`libstdc++6 14.2.0-19`, plus the NSS modules and `libcap` the 1.2 finding added);
- the factory tool name format — resolved with a rule change for reviewers (D4: Vibe names tools `mcp_<server>.<tool>`);
- whether Vibe trusts the instance CA through `DF_HARNESS_CA_FILE` and the image's `sitecustomize.py` in a live session (D9) — resolved, final hook in D9;
- the rate-limit texts — resolved (task 1.6, fixtures in `spike/vibe-acp-429.json`);
- the `trusted_folders.toml` format and the deny syntax — resolved (D2; `disabled_tools` verified live);
- `api_base` — resolved (D2: the `/v1` suffix is required);
- the catalogue delay — resolved (D2/research table: capped at 5 s in 3.2.4, skipped when pinned; the D2 settings keep `session/new` under 5 s even emulated).

**Still open after group 1:** which allowance a Vibe key is charged through the gateway (task 9.3, needs the Mistral console). The Studio-key half of task 1.8 was open here and is done now (fix round 3, run by the user).

### D8: Documentation and terms

`docs/content/using/mistral-vibe.md` ("Run a persona with Mistral Vibe") covers:
- the two key types, both as a `bearer` provider from the Mistral preset, and that a Vibe key belongs only to `mistral-vibe` personas;
- what is turned off and why;
- the trusted workspace;
- session resume;
- the image size;
- the terms note: a personal Vibe key (consumer terms) is for one person's own use on their own instance. An instance shared by several people needs a Team or commercial plan. Dark Factory does not resell access; each operator is Mistral's customer.

The other published pages that name harnesses get a `mistral-vibe` entry:
- `using/setup.md`: the harness list;
- `using/skills.md`: the skill directory and precedence tables;
- `security/inference-endpoint.md`: base URL, key and CA per harness;
- `security/sandbox.md` and `architecture/agent-runs.md`: the session state directories;
- `using/model-providers.md`: harness compatibility;
- `using/artifacts.md`: the factory tool origin;
- `operations/upgrades.md`: the upgrade and rollback note.

### D9: Instance CA for Vibe (board decision 2026-12-18: option b)

The first plan was `SSL_CERT_FILE` set to the instance CA. Review DF-109 found that the variable is inherited by every tool the agent runs.

**Why that is a problem:** for OpenSSL, Python `ssl`, Go `crypto/x509` and `openssl-probe`, `SSL_CERT_FILE` *replaces* the CA file and, with `SSL_CERT_DIR`, the whole store; it does not add to it, so the effect depends on the store layout. The comment on the OpenCode profile in `df-core/src/harness.rs` already says so. The egress proxy is a CONNECT proxy without TLS interception, so public HTTPS from those tools would fail. Spike nuance (task 1.5, 2026-12-19, verified live as `bash` tool calls): on a Debian-style store (hashed `/etc/ssl/certs` from `update-ca-certificates`) `SSL_CERT_FILE` alone replaces only the CA *file* — the default CA *directory* still applies, so tools keep trusting the system CAs and additionally trust the instance CA; the store is fully replaced only when `SSL_CERT_DIR` is also pointed away, and then the tools' public HTTPS fails. On a single-file store (the Alpine project image: one bundle file, no hashed capath) `SSL_CERT_FILE` alone replaces the whole store and public HTTPS fails outright. Either way the variable is inherited by every tool the agent runs and re-points its trust in a way the harness does not control, which is reason enough not to use it.

**Decision: a DF-specific variable that only the image's interpreter reads.**
- The prefix ships a `sitecustomize.py` in its own `site-packages`.
  - It calls `truststore.inject_into_ssl()`, as the official PyInstaller build does (D1, option C).
  - It then adds the file named by `DF_HARNESS_CA_FILE` to the CAs that new SSL contexts trust.
  - Without the variable it changes nothing but the truststore call.
  - It fails loudly. `site` catches exceptions from `sitecustomize` and only prints "Error in sitecustomize", so the hook handles errors itself. When the variable is set but the file is missing or unreadable, or `truststore` cannot be imported, it writes a message that names the variable and the path to stderr and exits non-zero. Otherwise the error would only show later, as a generic certificate error on the first model request.
  - **The final hook (verified live, task 1.4, 2026-12-19; corrected in task 7.6, 2026-12-19):** patch `truststore.SSLContext` itself — a subclass that calls `load_verify_locations(DF_HARNESS_CA_FILE)` in `__init__` — then call `truststore.inject_into_ssl()`, and also wrap `ssl.create_default_context` to add the CA for the non-system-store path and stdlib consumers. Reason: with a config loaded, `enable_system_trust_store` **defaults to true** in Vibe's config schema, and Vibe builds the model-request context with `truststore.SSLContext(...)` directly — a `create_default_context` wrapper alone never runs for it (verified: the CA-only run failed with a certificate error until the truststore class was patched). On Linux truststore verifies with OpenSSL's built-in verification on the underlying context, which `load_verify_locations` feeds. **Correction (task 7.6):** the subclass must be installed in `truststore._api` as well as in the package attribute — `inject_into_ssl()` reads `SSLContext` from the `_api` module globals (`setattr(ssl, "SSLContext", SSLContext)` in truststore 0.10.4's `_api.py`), so patching only `truststore.SSLContext` leaves the injected `ssl.SSLContext` (and urllib3's reference) without the CA. Verified live in the task 7.6 `:live_test`: without the `_api` patch the model request fails with `[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: unable to get local issuer certificate` and no request reaches the server (Vibe retries until its budget ends); with it, every case passes. Verified: full prompt with tool calls succeeds on Debian (arm64 + emulated amd64) and Alpine with the CA only in `DF_HARNESS_CA_FILE`; fails with a certificate error without it; a missing file stops `vibe-acp` before `initialize` with exit 1 and a message naming the variable and path; the `-P` re-exec form (worker/PTY helper) loads the hook and trusts the CA.
- `ca_vars` is `DF_HARNESS_CA_FILE`. `SSL_CERT_FILE` is not set.
- Python loads `sitecustomize` at start unless `-S` or `-I` is given. Vibe re-executes its worker with `-P`, which keeps it — **verified live (task 1.4)**: the `-P` process loads `sitecustomize` and trusts the CA with the variable, fails without. The user site is off in the prefix (D1, "Environment" — via `pyvenv.cfg`, see the spike finding there), so a `sitecustomize.py` below `~/.local` cannot shadow this one (verified: control run loads the plant, test run ignores it).
- Tools the agent runs use their own interpreters and CA stores. A Python tool from the project image does not see the image's `site-packages`, so nothing leaks.

Rejected:
- **a) Keep `SSL_CERT_FILE`:** tools that read it break on public hosts.
- **c) A combined bundle** (the project image's system bundle plus the instance CA, with `SSL_CERT_FILE` pointing to it): runtime code that finds the system bundle on each distribution, for no gain for Vibe. Re-evaluated later in DF-228, for when tools need the instance CA themselves.

### D10: Provider kind (board decision 2026-12-20)

**Finding (dev end-to-end run, reproduced by the orchestrator against `api.mistral.ai` with a Vibe key and the local vibe CLI):** with provider `df` on `backend = "generic"`, the first request of a turn passes; after a tool call Vibe sends the model's earlier reasoning back as `reasoning_content` on the assistant message, and Mistral answers `422 extra_forbidden` (`loc: body.messages[2].assistant.reasoning_content`). The live test's fake model server accepts any field, so no test caught it. Vibe has no generic-provider setting that keeps reasoning out of the history (`reasoning_field_name` only renames the field).

Measured per client:

| Client against Mistral | Result |
|---|---|
| Vibe, `backend = "generic"` | 422 after the first tool call |
| Vibe, `backend = "mistral"` | multi-step turn completes; reasoning goes as Mistral `thinking` content chunks, plus `metadata`, `parallel_tool_calls`, `prefix`; one extra request to `chat.mistral.ai` (managed-config fetch, which Vibe ignores when it fails) |
| Vibe, `backend = "mistral"` + `vibe_base_url` | completes; only the configured host is contacted. At start Vibe 3.2.4 makes two GETs there, both answered 404: managed config (`<vibe_base_url>/api/v1/code/managed-config`) and model card (`<api_base>/models/<model>`); the generic backend makes neither (task 10.4, live) |
| Minion (`Complete` body: `max_completion_tokens`, `reasoning_effort`) | accepted; Mistral answers `content` as a list of chunks, the gateway keeps only `text` chunks, a `thinking`-only answer cut by the token limit is `truncated` |
| OpenCode, `@ai-sdk/openai-compatible` | fails against the fake server's Mistral mode ("Invalid df/chat-completions stream event"); `@ai-sdk/mistral`, bundled in OpenCode 2.5.1, completes the multi-step tool turn (task 10.5, live) |

The `mistral` backend's format is Mistral's own, so another OpenAI-compatible provider would likely reject it: the client dialect must follow who runs the provider.

**Decision:** a model provider has a **kind**: `generic` (default) or `mistral`, stored per provider (`model_providers.kind`, `NOT NULL DEFAULT 'generic'`, check constraint). A `mistral` provider offers only OpenAI Chat Completions; the form rejects another wire API. The Mistral preset sets kind `mistral`; the provider form has a "Kind" select (Generic, Mistral). The control plane renders the harness documents (D2), so the kind reaches them through the rendering input in `df-agent-channel`; `Assign` and the protos do not change.

| Client | `generic` | `mistral` |
|---|---|---|
| Vibe provider `df` | `backend = "generic"` | `backend = "mistral"` |
| Vibe `vibe_base_url` | inference endpoint | inference endpoint |
| OpenCode provider package (Chat Completions) | `@ai-sdk/openai-compatible` | `@ai-sdk/mistral` |
| Minion | unchanged | unchanged |

- **`vibe_base_url` for every kind:** the managed-config fetch and any other first-party Vibe URL then target the gateway, which answers 404; Vibe carries on without them. One setting for all kinds keeps the document simple.
- **Built-in `mistral` provider:** stays replaced by a `generic` one at the inference endpoint (D2), so Vibe's default provider never points at `api.mistral.ai`.
- **OpenCode:** `@ai-sdk/mistral` must be bundled in the pinned OpenCode binary: the sandbox cannot install npm packages. Task 10.5 verifies it first and checks a multi-step tool turn against the fake model server's Mistral mode; if the package is not bundled, the task stops and asks.
- **Regression test:** the fake model server gets a Mistral mode that answers with reasoning (`thinking` chunks) and rejects an assistant message with unknown fields (`reasoning_content`) with 422 `extra_forbidden`, like Mistral. The Vibe live test runs a tool-call turn in that mode.
- **Rejected:** a new wire API `MistralChat`. Routing, upstream selection and usage parsing in the gateway are keyed on `WireApi` and are already correct for Mistral, which is the Chat Completions wire format; every one of them would have to map the new value back. Also rejected: detecting Mistral from the upstream host, because a Mistral deployment behind another host (proxy, self-hosted) would get the wrong dialect and the rule would be invisible in the UI.
- **Later kinds:** a kind can also carry a different authentication (for example `bedrock` with SigV4), which a wire API cannot express. Out of scope here.

## Risks / Trade-offs

- **[glibc in a prefix fails on a foreign host: Alpine, an older or newer glibc, arm64]** → Spike task group 1 runs the ACP test on Debian, Fedora and Alpine, amd64 and arm64, before any other group. CI runs the ACP and live tests on both architectures on every Vibe bump.
- **[glibc loads an NSS module that the project image's `/etc/nsswitch.conf` names but the image does not ship (`systemd`, `myhostname`, `sss`, …) from the project image's library directories, built against another glibc]** → **Realized and fixed in the spike (task 1.2):** Fedora's `nsswitch.conf` loaded foreign `libnss_myhostname`/`libnss_resolve`/`libnss_systemd` (the last with fatal undefined symbols newer than the prefix glibc). Fixed by shipping Debian-built modules + `libcap` in the prefix (D1); post-fix zero foreign libraries on Fedora/Debian/Alpine, both architectures. Task 7.3 ships them; the 7.5 `:test` keeps the Fedora lookup check.
- **[The `sitecustomize.py` hook does not reach every SSL context Vibe creates (main process, worker, a library with its own context)]** → **Resolved in the spike (task 1.4), corrected in task 7.6:** the hook must patch `truststore.SSLContext` itself (Vibe's `enable_system_trust_store` defaults to true with a config loaded), in `truststore._api` as well as the package attribute (`inject_into_ssl()` reads the `_api` module global); the final hook is in D9 and verified live for the main process and `-P` re-execs on Debian and Alpine, both architectures.
- **[A Python tool in the project image runs the harness image's interpreter]** → It is not on `PATH`, and the agent has no reason to call it. Task 1.5 checks that tools keep their CA store.
- **[`session/new` waits ~20 s for the model catalogue and connectors]** → `enable_model_catalog = false` and `enable_connectors = false`. Resolved in the spike (task 1.3): 3.2.4 caps the catalogue wait at 5 s and skips it when `active_model` is pinned; with the D2 settings `session/new` answered in 2.1 s (arm64) / 4.6 s (emulated amd64) without network. The scenario "Session start without a model catalogue" checks that no catalogue or connector request is made. CI does not time it, because qemu or a slow runner would make a timing check flaky.
- **[Vibe re-executes `sys.executable` for the worker and the PTY helper; a wrong interpreter path breaks tool calls]** → Verified in the spike (tasks 1.1/1.3): the re-exec commands work with the patched interpreter in all eight ACP runs; in short live sessions neither process spawns (they start on demand — worker on first background job, PTY helper on a managed PTY terminal), and the bash tool runs the project image's `/usr/bin/bash -c` directly. The ACP test covers `session/new`; the manual run covers a `bash` tool call.
- **[A repository's `.vibe/config.toml` redirects the model, adds a provider or turns a network feature back on (`trusted_folders` makes Vibe read it)]** → Accepted (D2, "Repository configuration"). The gateway and the egress policy still apply, and the sandbox holds no credential. The guide states it.
- **[Vibe applies an admin-managed configuration from the Mistral organization of a Vibe key]** → It ranks above every local file. Task 1.7 checks whether Vibe fetches it, from where, and whether a gateway `api_base` turns it off.
- **[Vibe's MCP naming or `_meta` changes in a later release]** → D4 does not depend on one separator, and the spike captured the actual 3.2.4 shape (`mcp_factory.recall` in both `title` and `_meta.tool_name`, including calls made through `run_typescript`). A transcript test with the captured Vibe tool call pins it (task 5.1).
- **[Vibe releases often (weekly), and every bump changes 97 pinned wheels]** → Renovate's PyPI datasource plus the post-upgrade task `cargo xtask update-mistral-vibe-lock` (D1, "Lock update"). The ACP and live tests run on every bump.
- **[Image size ~126 MB gzipped per architecture]** → Accepted. Pulled once per node and tag. A smaller image is backlog.
- **[A Vibe key through the gateway may be charged to the API allowance instead of the Vibe allowance]** → Task 9.3 checks it in the Mistral console. The guide states the result.
- **[An operator uses a Vibe key with another harness, against Mistral's terms]** → Nothing prevents it (D6). The guide warns. A harness-bound scheme can be added later without a break.
- **[Mistral renames or retires preset models]** → Models can be edited by hand. The preset is updated with Vibe bumps.
- **[With `backend = "mistral"`, Vibe asks the gateway for first-party resources (managed config at `<vibe_base_url>/api/v1/code/managed-config`, model card at `<api_base>/models/<model>`)]** → The gateway answers both with 404 and, since the gateway logging change, logs a warning per request. Vibe ignores both failures (fail-open; it never stops the client). What the gateway should serve on `/v1/models` and `/v1/models/<model>` is a backlog follow-up, probably with ACP model switching. Task 10.4 records which requests a `mistral` run makes at start and checks that the run still uses the model's limits; the scenario "Start without egress" allows them.
- **[An operator picks kind `generic` for a Mistral provider (a provider created before the upgrade, or entered by hand)]** → Vibe runs then fail after the first tool call with 422, which the gateway now logs with Mistral's message. The guide tells operators to pick kind Mistral; existing providers keep `generic` until edited (pre-MVP: the dev instance's Mistral provider is set by hand).

## Migration Plan

- **Upgrade:** one `df-db` migration extends `personas_harness_check` with `mistral-vibe`. A second adds `model_providers.kind` (default `generic`); existing providers keep `generic`. Nothing is breaking: existing personas and providers stay valid.
- **Chart:** `image.harness.mistralVibe` gets a default, so existing values files render unchanged.
- **Rollback:** an older release fails only the runs of `mistral-vibe` personas (`UnknownHarness`). Before you roll back, move them to another harness or leave them unused. Personas cannot be deleted: production code has no persona delete, and `tasks.persona_id` blocks it. The wider check constraint does no harm to an older release. `docs/content/operations/upgrades.md` gets this note.

## Open Questions

- **Which Mistral allowance a Vibe key through the gateway uses** (task 9.3). The answer changes only the guide text.
