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

### Research and spike (2026-12-18)

Sources:
- research of Vibe 3.2.4: artifacts `mistral-vibe-harness-findings.md` and `mistral-subscription.md` of the chat that started this change;
- the image spike: artifact `vibe-image-spike.md`, prototype `deploy/images/mistral-vibe-harness/` at commit `08062e13`, PR #605. The prototype (`build.sh`, `test.sh`, `requirements.lock`, `README.md`) is on `main` since commit `fb989b5d`. This change replaces `build.sh` and `test.sh` with Bazel targets, regenerates the lock, and rewrites the README (task 7.3).

| Question | Result |
|---|---|
| ACP | `vibe-acp` speaks ACP v1 over stdio. It has `loadSession`, resume, fork, list and close; stdio and HTTP MCP servers. Without client fs/terminal capabilities it runs its tools itself. It refuses a file or `/dev/null` as stdout (a pipe works). |
| Auth | The key comes from `MISTRAL_API_KEY` or a provider's `api_key_env_var`. `authenticate` is not needed. |
| Configuration | `$VIBE_HOME/config.toml` (default `~/.vibe`). Every field can also be set as a `VIBE_<FIELD>` variable. `$VIBE_HOME` must be writable. |
| Providers | `[[providers]]` with `api_base`, `api_key_env_var`, `api_style` (`openai`, `openai-responses`, `anthropic`) and `backend` (`mistral`, `generic`); `[[models]]`; `active_model`. An `api_base` outside `mistral.ai` counts as self-hosted and turns off GrowthBook and Sentry. |
| Outbound traffic | Telemetry, Sentry, GrowthBook, model catalogue, update checks, connectors, PR monitoring, OTel and title generation. `web_search` calls the Mistral API directly with its own key. |
| CA | `SSL_CERT_FILE`/`SSL_CERT_DIR` are added to the system store (truststore) and certifi; `REQUESTS_CA_BUNDLE` is not read. Confirmed only in a plain Python TLS test against a private CA (system store on and off; with the store off the CA needs SKID/AKID/KeyUsage), not in a live Vibe session. Background for D9: Vibe gets the CA through `DF_HARNESS_CA_FILE`, which task 1.4 verifies. With the system store off, Python 3.13's strict X.509 checks need a CA with SKID/AKID/KeyUsage. |
| Paths | User instructions: `$VIBE_HOME/AGENTS.md`, plus the project's `AGENTS.md` (found by walking up). Skills: `$VIBE_HOME/skills`, `~/.agents/skills`, `<project>/.vibe/skills`, `<project>/.agents/skills`. Sessions: `$VIBE_HOME/logs/session/`. Trust: `$VIBE_HOME/trusted_folders.toml`. |
| MCP tool names | `<server>.<tool>`, for example `factory.read_artifact`. The ACP `tool_call` `title` is a display summary; `_meta.tool_name` is the internal name. Found by reading the source, not in a live run. |
| Re-exec | The background worker starts as `sys.executable -P -c …`, the PTY helper as `sys.executable -P -m …_posix_helper`. Both commands work with the patched interpreter. Not seen in a live session. |
| Image (amd64, Debian 13 host) | Every native module imports. With RUNPATH, `pydantic_core` loaded the host's `libgcc_s` (RUNPATH does not apply to libraries that `dlopen`ed extension modules need); DT_RPATH fixes it. The ACP `initialize` and `session/new` smoke test passes. Size: 388 MB unpacked, ~126 MB `gzip -6`. 97 wheels, the same package set on x86_64 and aarch64. |
| Not tested | Alpine, arm64, a foreign glibc host, a live model run (worker, PTY, MCP naming, instance CA), rate-limit texts, `trusted_folders.toml` format. `session/new` takes ~20 s without network (model catalogue and connector timeouts). |
| Subscription | Vibe CLI keys (chat.mistral.ai, Code › Extensions) are rate-limited per user, are for Vibe, and work with any `api_base`. Studio keys are standard API keys. Board test: both key types work in a neutral client (Jan) and list the same models. Which allowance a Vibe key is charged to through the gateway is unverified. |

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

`deploy/images/mistral-vibe-harness` builds one prefix `/opt/harness/mistral-vibe`:

```text
bin/python3 -> python3.13   patched: interpreter lib/ld-linux-<arch>.so.<n>, DT_RPATH lib/
bin/vibe-acp                #!/opt/harness/mistral-vibe/bin/python3, imports vibe.acp.entrypoint
lib/                        loader, libc, libm, libpthread, libdl, libutil, librt, libmvec (amd64),
                            libresolv, libnss_files, libnss_dns, libgcc_s, libstdc++
lib/python3.13/             stdlib without tkinter, idlelib, test, ensurepip; .pyc precompiled
lib/python3.13/site-packages/  wheels of requirements.lock, without vibe/_bin (vibe-rs)
```

- **Python:** python-build-standalone `cpython-3.13.18+20261215-<arch>-unknown-linux-gnu-install_only_stripped`, as `http_archive` with `sha256`.
- **glibc:** the Debian packages `libc6`, `libgcc-s1` and `libstdc++6` per architecture, as `http_file` with `sha256` from `snapshot.debian.org`. The spike picks the release (task 1.2); it must be at least glibc 2.28, because the wheels are manylinux_2_28 or older.
- **Wheels:** `requirements.lock`, with `name==version --hash=<amd64> --hash=<arm64>` per wheel. The wheels are `http_file` inputs. One genrule runs `pip install --no-index --no-deps --only-binary=:all: --require-hashes --target` with the exec platform's python-build-standalone. The same Python runs `compileall` (same minor version), so the build needs no host Python and reaches no index.
- **Lock update:** a Bazel target `//deploy/images/mistral-vibe-harness:update_lock` runs the exec platform's python-build-standalone. No host Python is needed, so it works in agent sandboxes and on the Renovate runner. Steps:
  1. Run `pip download --only-binary=:all: --python-version 3.13 --implementation cp` for `mistral-vibe==<VIBE_VERSION>`, once per platform (`manylinux_2_28`/`manylinux2014` for `x86_64` and `aarch64`, as in the prototype `README.md`).
  2. Check that both platforms resolve the same package set.
  3. Write `requirements.lock` (both hashes per wheel).

  `MODULE.bazel` has no `load()`, so a module extension (`deploy/images/mistral-vibe-harness/extensions.bzl`, used with `use_extension`) reads `requirements.lock` and declares one `http_file` per wheel and architecture. The lock is then the only source of truth, and nothing else is generated.

  `cargo xtask update-mistral-vibe-lock` wraps that target, so Renovate can call it as a post-upgrade task. It needs `pypi.org` and `files.pythonhosted.org`, and must be added to `RENOVATE_ALLOWED_COMMANDS` in `.github/workflows/renovate.yaml`.
- **Patching:** `--force-rpath` writes DT_RPATH. A new `deploy/images/glibc.bzl` holds `glibc_runtime_files` (it extracts the libraries from the `.deb` files) and a generalized `patched_binary` with a `runtime` argument (`musl`/`glibc`: loader name, `--force-rpath`). `musl.bzl` keeps its behavior.
- **Environment:** no launcher. No `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH`: they would leak into the agent's tools. python-build-standalone finds its prefix from the path of its executable. No `PYTHONDONTWRITEBYTECODE` either: the byte code is precompiled, CPython ignores a failed `__pycache__` write on the read-only mount, and the variable would reach every Python tool the agent runs.
- **User site off:** the build sets `ENABLE_USER_SITE = False` in the prefix's own `lib/python3.13/site.py`.
  - Why: the harness and every tool share `HOME=/data/home`, so they share `~/.local/lib/python3.13/site-packages`. CPython adds it before the prefix's `site-packages`. A `pip install --user` or a `sitecustomize.py` that a tool puts there would shadow Vibe's packages and the CA hook (D9), and its `.pth` files would run at every start. It would also carry over to later runs on the task volume.
  - Why in `site.py`: the `-s` flag in the shebang is not enough, because Vibe re-executes `sys.executable` without it.
- **Project image variables:** the harness inherits the pod environment. A project image that sets `PYTHONPATH`, `PYTHONHOME` or `PYTHONUSERBASE` reaches Vibe's interpreter too. The profile adds none of them.
  - The runtime does not remove them: the agent's tools need them, and the harness passes its environment on to them.
  - Task 1.3 measures the effect of a `PYTHONPATH` on Vibe. The guide names it as a known limitation: a project image should not set `PYTHONHOME`, and should keep `PYTHONPATH` free of packages that Vibe also uses.
- **Tests:**
  - a `structure_test` (`readelf`: interpreter, DT_RPATH, no DT_RUNPATH, NEEDED libraries all in `lib/`, no `vibe-rs`);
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
disabled_tools = ["web_search"]  # syntax from the Vibe docs, checked against 3.2.4 in task 1.7

[session_logging]
generate_titles = false

[[providers]]
name = "df"
api_base = "https://<gateway>/inference/v1"
api_key_env_var = "MISTRAL_API_KEY"
api_style = "openai"            # "openai-responses", "anthropic" by the model's wire API
backend = "generic"

[[models]]
name = "<model>"
provider = "df"
alias = "<model>"
```

- **Key names:** the `enable_*` keys, `default_approval_policy`, `session_logging.generate_titles`, the provider and model keys and `api_style` come from the Vibe source (research). The Vibe configuration docs also name `enable_model_catalog`, `enable_builtin_models` and `disabled_tools`.
- **Unverified, checked by task 1.7:** whether `api_base` takes the `/v1` suffix; `backend = "generic"` against the gateway with a Mistral model; that `enable_builtin_models` and `disabled_tools` work as documented in 3.2.4.
- **`trusted_folders.toml`:** a fixed file that trusts `/data/repo`. Its format is (unverified), task 1.7.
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

The runtime serves the factory MCP server itself (`factory-agent mcp`, server name `factory`), so it knows the factory tool names. `translate_tool_call` takes the tool name from ACP `_meta.tool_name` when present, otherwise from the ACP name, otherwise from the title. It strips an optional `mcp__`, then needs `factory`, one separator of `__`, `.`, `_` or `/`, and a name from the factory tool list.

- Claude Code (`mcp__factory__x`) and Vibe (`factory.x`) both match.
- OpenCode is not covered. By default it offers MCP tools only through its code mode: the model sends one code tool call with a JS body such as `tools.factory.recall({...})`, so the ACP name is not a factory tool name. Its factory calls stay unmarked, as today. Detecting them belongs with the factory's own code mode (#557).
- `ext` tools and harness tools such as `factory_reset` do not match.

Alternative: a tool prefix per profile, passed in `Assign`. Rejected: one more field per harness, and it fails for a harness that changes its naming. Alternative: match the ACP tool call to the MCP call it caused. Rejected: there is no shared id, and matching by time is fragile.

### D5: Rate-limit texts

`parse_rate_limit` stays one function for all harnesses. Task 1.6 captures Vibe's error texts for a 429 from the gateway (and for a Mistral 429 body), and adds them to the matched phrases as fixtures. If Vibe passes `rate_limited` in the ACP error data, the existing data check already matches.

### D6: Mistral keys are plain `bearer` providers (board decision)

- **No new credential scheme.** A Studio key and a Vibe CLI key are both a `bearer` provider at `https://api.mistral.ai`. Both work in any client and list the same models (board test), so a scheme is not needed technically.
- **Preset:** one "Mistral" preset: OpenAI Chat Completions at `https://api.mistral.ai`, scheme `bearer`, models `mistral-5-flash`, `mistral-5-nano`, `mistral-large-4`, `zai-glm-5-4`, `zai-glm-5-3-flash`, `zai-glm-5-3` and `deepseek-v4-1-flash-1017`, without limits. Task 1.8 checks that each answers.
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

The spike's results go into this change's design ("Research and spike" table) and fix the open values:
- the Debian pins;
- the factory tool name format;
- whether Vibe trusts the instance CA through `DF_HARNESS_CA_FILE` and the image's `sitecustomize.py` in a live session (D9);
- the rate-limit texts;
- the `trusted_folders.toml` format and the deny syntax;
- `api_base`;
- the catalogue delay.

If option A fails on Alpine or arm64, implementation stops and the board decides again. The fallback options are in D1.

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

**Why that is a problem:** for OpenSSL, Python `ssl`, Go `crypto/x509` and `openssl-probe`, `SSL_CERT_FILE` *replaces* the CA store; it does not add to it. The comment on the OpenCode profile in `df-core/src/harness.rs` already says so. The egress proxy is a CONNECT proxy without TLS interception, so public HTTPS from those tools would fail.

**Decision: a DF-specific variable that only the image's interpreter reads.**
- The prefix ships a `sitecustomize.py` in its own `site-packages`.
  - It calls `truststore.inject_into_ssl()`, as the official PyInstaller build does (D1, option C).
  - It then adds the file named by `DF_HARNESS_CA_FILE` to the CAs that new default SSL contexts trust.
  - Without the variable it changes nothing but the truststore call.
  - It fails loudly. `site` catches exceptions from `sitecustomize` and only prints "Error in sitecustomize", so the hook handles errors itself. When the variable is set but the file is missing or unreadable, or `truststore` cannot be imported, it writes a message that names the variable and the path to stderr and exits non-zero. Otherwise the error would only show later, as a generic certificate error on the first model request.
  - The exact hook (truststore's `load_verify_locations`, or a wrapper of `ssl.create_default_context`) is (unverified), task 1.4.
- `ca_vars` is `DF_HARNESS_CA_FILE`. `SSL_CERT_FILE` is not set.
- Python loads `sitecustomize` at start unless `-S` or `-I` is given. Vibe re-executes its worker with `-P`, which keeps it; this is (unverified), task 1.4. The user site is off in the prefix (D1, "Environment"), so a `sitecustomize.py` below `~/.local` cannot shadow this one.
- Tools the agent runs use their own interpreters and CA stores. A Python tool from the project image does not see the image's `site-packages`, so nothing leaks.

Rejected:
- **a) Keep `SSL_CERT_FILE`:** tools that read it break on public hosts.
- **c) A combined bundle** (the project image's system bundle plus the instance CA, with `SSL_CERT_FILE` pointing to it): runtime code that finds the system bundle on each distribution, for no gain for Vibe. Re-evaluated later in DF-228, for when tools need the instance CA themselves.

## Risks / Trade-offs

- **[glibc in a prefix fails on a foreign host: Alpine, an older or newer glibc, arm64]** → Spike task group 1 runs the ACP test on Debian, Fedora and Alpine, amd64 and arm64, before any other group. CI runs the ACP and live tests on both architectures on every Vibe bump.
- **[glibc loads an NSS module that the project image's `/etc/nsswitch.conf` names but the image does not ship (`systemd`, `myhostname`, `sss`, …) from the project image's library directories, built against another glibc]** → Task 1.2 checks lookups with Fedora's and Debian's `nsswitch.conf`. If a foreign module is loaded, the prefix ships those modules too, or the lookups are pinned to `files dns`.
- **[The `sitecustomize.py` hook does not reach every SSL context Vibe creates (main process, worker, a library with its own context)]** → Task 1.4 checks model requests from the main process and the worker in a live session. If a path misses the CA, the hook moves to the library's context factory. If that is not possible, stop and ask the board.
- **[A Python tool in the project image runs the harness image's interpreter]** → It is not on `PATH`, and the agent has no reason to call it. Task 1.5 checks that tools keep their CA store.
- **[`session/new` waits ~20 s for the model catalogue and connectors]** → `enable_model_catalog = false` and `enable_connectors = false`. The scenario "Session start without a model catalogue" checks that no catalogue or connector request is made. Task 1.3 measures the time; CI does not, because qemu or a slow runner would make a timing check flaky.
- **[Vibe re-executes `sys.executable` for the worker and the PTY helper; a wrong interpreter path breaks tool calls]** → Live run in task 1.3. The ACP test covers `session/new`; the manual run covers a `bash` tool call.
- **[A repository's `.vibe/config.toml` redirects the model, adds a provider or turns a network feature back on (`trusted_folders` makes Vibe read it)]** → Accepted (D2, "Repository configuration"). The gateway and the egress policy still apply, and the sandbox holds no credential. The guide states it.
- **[Vibe applies an admin-managed configuration from the Mistral organization of a Vibe key]** → It ranks above every local file. Task 1.7 checks whether Vibe fetches it, from where, and whether a gateway `api_base` turns it off.
- **[Vibe's MCP naming or `_meta` changes in a later release]** → D4 does not depend on one separator. A transcript test with the captured Vibe tool call pins it.
- **[Vibe releases often (weekly), and every bump changes 97 pinned wheels]** → Renovate's PyPI datasource plus the post-upgrade task `cargo xtask update-mistral-vibe-lock` (D1, "Lock update"). The ACP and live tests run on every bump.
- **[Image size ~126 MB gzipped per architecture]** → Accepted. Pulled once per node and tag. A smaller image is backlog.
- **[A Vibe key through the gateway may be charged to the API allowance instead of the Vibe allowance]** → Task 9.3 checks it in the Mistral console. The guide states the result.
- **[An operator uses a Vibe key with another harness, against Mistral's terms]** → Nothing prevents it (D6). The guide warns. A harness-bound scheme can be added later without a break.
- **[Mistral renames or retires preset models]** → Models can be edited by hand. The preset is updated with Vibe bumps.

## Migration Plan

- **Upgrade:** one `df-db` migration extends `personas_harness_check` with `mistral-vibe`. Nothing is breaking: existing personas and providers stay valid.
- **Chart:** `image.harness.mistralVibe` gets a default, so existing values files render unchanged.
- **Rollback:** an older release fails only the runs of `mistral-vibe` personas (`UnknownHarness`). Before you roll back, move them to another harness or leave them unused. Personas cannot be deleted: production code has no persona delete, and `tasks.persona_id` blocks it. The wider check constraint does no harm to an older release. `docs/content/operations/upgrades.md` gets this note.

## Open Questions

- **Which Mistral allowance a Vibe key through the gateway uses** (task 9.3). The answer changes only the guide text.
