# Proposal

## Why

Dark Factory ships two official harnesses, Claude Code and OpenCode. Mistral Vibe (`vibe-acp`, PyPI `mistral-vibe`, Apache-2.0) speaks ACP, takes any OpenAI- or Anthropic-compatible base URL and is the client of Mistral's coding plans. As a third official harness it gives operators a Mistral route with a plain API key, including the Vibe allowance of a Mistral subscription. It is also the first harness that is a Python program with native extensions instead of a single binary, so it settles how such a harness image is built.

Mistral's chat API uses the OpenAI Chat Completions wire format but is a stricter dialect: it rejects fields other OpenAI-compatible clients add, such as `reasoning_content` on an assistant message after a tool call (`422 extra_forbidden`, found in the dev end-to-end run). Clients must speak Mistral's dialect to a Mistral provider, so model providers get a kind.

## What Changes

- **New harness `mistral-vibe`** (Vibe 3.2.4, `vibe-acp`):
  - `personas.harness` accepts `mistral-vibe`.
  - It uses OpenAI Chat Completions, OpenAI Responses and Anthropic Messages.
  - CA variable `DF_HARNESS_CA_FILE`, read only by a `sitecustomize.py` in the harness image's Python. It calls `truststore.inject_into_ssl()` and adds the instance CA. `SSL_CERT_FILE` is not set, because it would replace the CA store of the agent's tools (board decision; design D9).
  - Fixed variable `VIBE_DISABLE_EXTERNAL_MONITORING=1`.
- **Configuration document as a file.** Today a harness's configuration document always goes to an environment variable. It can now also go to a file below `HOME`, rendered per run. A harness profile can also declare fixed files.
  - Vibe gets `.vibe/config.toml`:
    - the provider `df` at the inference endpoint with the placeholder key in `MISTRAL_API_KEY`, and the persona's model as the active model; its Vibe backend follows the provider kind (`mistral` for kind `mistral`, otherwise `generic`);
    - `vibe_base_url` set to the inference endpoint, so Vibe's first-party requests (managed-config fetch) reach the gateway instead of `chat.mistral.ai`;
    - a provider named `mistral` with `backend = "generic"` at the same endpoint, replacing Vibe's built-in provider of that name so its default provider does not point at `api.mistral.ai`;
    - `default_approval_policy = "auto-approve"`;
    - telemetry, model catalogue, update checks, connectors, PR monitoring, OTel and title generation off;
    - web search off: in Vibe 3.2 it is a connector tool, so `enable_connectors = false` removes it (it would call the Mistral API outside the gateway). The config does not list it in `disabled_tools`, where Vibe warns that the name matches no tool.
  - Vibe also gets `.vibe/trusted_folders.toml`, which trusts `/data/repo`. A repository's `.vibe/config.toml` then overrides the generated settings, including the model (board decision; the gateway and egress policy still apply).
- **Paths:**
  - system prompt `.vibe/AGENTS.md`;
  - skills `.vibe/skills`, plus `.agents/skills` below `HOME`, plus `.vibe/skills` and `.agents/skills` in the repository;
  - session state `.vibe/logs/session`.
- **Factory tool detection by name, without a prefix per harness.** A tool call is a factory tool call when its name is the factory MCP server's name `factory` joined to one of that server's tools by `__`, `.`, `_` or `/` (optional `mcp__` or `mcp_` prefix). The name is ACP `_meta.tool_name` if present, otherwise the ACP name or title. This covers Claude Code's `mcp__factory__<tool>` and Vibe's `mcp_factory.<tool>`. OpenCode's code mode wraps factory calls in one code tool call, so they stay unmarked (Out of Scope).
- **Rate limits:** the runtime also recognizes Vibe's rate-limit errors (texts captured in the spike).
- **Mistral keys as plain `bearer` providers** (board decision, no new credential scheme):
  - A Mistral Studio key and a Vibe CLI key (chat.mistral.ai, Code › Extensions) are both a `bearer` provider at `https://api.mistral.ai`. Both list the same models.
  - New preset "Mistral" with `mistral-5-flash`, `mistral-5-nano`, `mistral-large-4`, `zai-glm-5`, `zai-glm-5-3-flash`, `zai-glm-5-3` and `deepseek-v4-1-flash-1017`.
  - The guide says that a Vibe key belongs only to `mistral-vibe` personas; nothing enforces it.
  - The gateway already passes Vibe's `User-Agent` and model IDs unchanged. A test pins this.
- **Provider kind** (design D10): a model provider has a kind, `generic` (default) or `mistral`, next to its wire APIs. A `mistral` provider offers only OpenAI Chat Completions. The Mistral preset sets kind `mistral`; the provider form has a "Kind" select. The control plane renders the harness documents from the kind, so no protocol change is needed:
  - Vibe: kind `mistral` gives provider `df` `backend = "mistral"`, which sends reasoning as Mistral `thinking` chunks instead of `reasoning_content`;
  - OpenCode: kind `mistral` uses the provider package `@ai-sdk/mistral` (bundled in the pinned OpenCode binary, verified by task 10.5);
  - minion: no change; the gateway already sends a body Mistral accepts and reads only `text` chunks of a Mistral answer. A test pins it.
- **Harness image `deploy/images/mistral-vibe-harness`** (option A of the spike), mounted at `/opt/harness/mistral-vibe`:
  - python-build-standalone (gnu), the hash-locked manylinux wheels of `mistral-vibe`, and a glibc runtime from pinned Debian packages, all under one prefix;
  - the interpreter patched with patchelf: ELF interpreter and **DT_RPATH** (`--force-rpath`), not RUNPATH;
  - `libresolv`, `libnss_files` and `libnss_dns` shipped;
  - `.pyc` files precompiled;
  - no launcher, no `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH`;
  - the `vibe-rs` TUI binary removed;
  - built for amd64 and arm64.

  The default adapter command is `/opt/harness/mistral-vibe/bin/vibe-acp`. A new Bazel rule for the glibc runtime sits next to `deploy/images/musl.bzl`. The image comes with a structure test and an ACP test, `MODULE.bazel` pins, Renovate (PyPI and python-build-standalone) and `check_versions.sh`. Known cost: about 126 MB gzipped per architecture.
- **Spike first.** Task group 1 finishes the image spike. Its prerequisite is a sandbox environment with a container socket with Debian and Alpine images, amd64 and arm64, the approved network hosts, `patchelf` and a fake model server. It covers:
  - Debian and Alpine project images on amd64 and arm64;
  - the Debian glibc pins;
  - a live worker/PTY run against a model backend;
  - the instance CA through `DF_HARNESS_CA_FILE` and the image's `sitecustomize.py` in a live Vibe session;
  - Vibe's factory tool names and rate-limit texts;
  - the `trusted_folders.toml` format;
  - the ~20 s `session/new` delay without a model catalogue.
- **Configuration and chart:** `harness.mistralVibe` (`image`, `adapterCommand`, `env`); `image.harness.mistralVibe.*` values, schema, helper, configmap and snapshot tests; `harness-images.yaml` and `release.yaml` build and push the image; release notes list every harness image.
- **UI and docs:**
  - `df-web` shows harness `mistral-vibe` as "Mistral Vibe";
  - the e2e seed adds a Vibe persona;
  - guide `docs/content/using/mistral-vibe.md`, with the terms note: a personal Vibe key is for one person's own use, and shared instances need a Team/commercial plan;
  - the agent-channel configuration table gets a `mistral-vibe` column.
- **ADR-0083:** harness images bring their own C runtime (musl or glibc), patched interpreter with DT_RPATH, no launcher.

## Out of Scope

- **Harness registry, ACP registry presets and Generic ACP:** DF-27. Vibe is an official harness built here.
- **Vibe modes, config options (`agent`, `thinking`, `max_turns`), slash commands and images:** backlog (proposed at archive). See the in-flight session-options and slash-commands changes.
- **A credential scheme that binds Vibe keys to the `mistral-vibe` harness:** rejected for now (design D6); can be added later without a break.
- **Factory calls inside OpenCode's code mode** (`tools.factory.<tool>(...)` in one code tool call): not recognized; belongs with the factory's own code mode (#557).
- **Usage from Vibe's ACP `usage_update`:** rejected. Usage comes from the gateway (ADR-0050).
- **Mistral's `web_search` through the gateway:** rejected. `web_fetch` through the egress proxy stays.
- **musl image built from source (option B), PyInstaller repack (option C), amd64 only (option D):** rejected (design D1, ADR-0083).
- **A smaller image** (one `_native` library, stripped wheels): backlog (proposed at archive), if pull time is a problem.
- **A combined CA bundle in `SSL_CERT_FILE` for the agent's tools** (design D9, option c): DF-228, to be re-evaluated later.
- **Browser sign-in to Mistral (OIDC tokens in the sandbox):** rejected (ADR-0010, ADR-0050: credentials only in the gateway).
- **Provider kinds other than `generic` and `mistral`** (for example `bedrock` with SigV4 signing): backlog (proposed at archive).
- **A new wire API for Mistral, or detecting Mistral from the upstream host:** rejected (design D10).
- **What the gateway answers on `/v1/models` and `/v1/models/<model>`** (model list and model card; Vibe's `mistral` backend asks for the card at start and gets a 404): backlog, to be revisited with ACP model switching.

## Capabilities

### New Capabilities
- `mistral-vibe-harness`: starting Vibe as an ACP harness with a configuration file rendered per run, network features and `web_search` off, trusted workspace, paths for prompt, skills and session state.

### Modified Capabilities
- `model-providers`: provider kind, Mistral preset, harness compatibility of `mistral-vibe`.
- `opencode-harness`: provider package follows the provider kind.
- `factory-minion`: Mistral answers with `thinking` chunks.
- `configuration-management`: personas accept harness `mistral-vibe`.
- `acp-harness`: Vibe adapter start, Vibe system prompt path, factory tool detection by name, Vibe rate-limit errors.
- `sandbox-provisioning`: the harness image of `mistral-vibe` comes from `harness.mistralVibe.image`.
- `build-pipeline`: Mistral Vibe harness image (glibc prefix).
- `helm-deployment`: `image.harness.mistralVibe` values.
- `release-process`: release notes list every harness image.
- `inference-endpoint`: Vibe's `User-Agent` and model reach the upstream unchanged.

## Impact

- **Code:**
  - `df-core`: harness profile `MISTRAL_VIBE`, `ConfigDocument` delivered as a file, fixed files, Vibe config rendering, `harness.mistralVibe` config and its entry in the image map (`HarnessConfig::images`); `ProviderKind`, the Vibe backend and the OpenCode package by kind;
  - `df-db`: migration of the `personas_harness_check` constraint, migration adding `model_providers.kind`, `.sqlx`;
  - `df-gateway`: a test that Vibe's `User-Agent` and model pass unchanged; a `Complete` test for a Mistral answer with `thinking` chunks;
  - `df-agent-channel`: `Assign` files for config and fixed files; the provider kind passed to the document rendering;
  - `factory-agent`: `transcript.rs` factory detection, `harness.rs` rate-limit texts;
  - `df-k8s`: tests and README only (it mounts `/opt/harness/<harness>` for any harness);
  - `df-web`: `harness_label`, the Mistral preset (`config_pages/providers.rs`) and the "Kind" select in the provider form;
  - `df-e2e`: seed (the Mistral provider gets kind `mistral`).
  - fake model server test image: a Mistral mode that rejects unknown message fields like Mistral.
- **Images and CI:** new `deploy/images/mistral-vibe-harness` (Bazel, `glibc.bzl`, structure and ACP tests, `requirements.lock`); `MODULE.bazel`, `deploy/images/check_versions.sh`, `renovate.json`, `cliff.toml`, `.github/workflows/harness-images.yaml`, `release.yaml` and `renovate.yaml` (post-upgrade command allowlist); a fake model server test image; Helm chart and README. CI workflow changes are a protected path: the push needs a human approval.
- **Docs:** `docs/content/using/mistral-vibe.md` (new), `docs/content/using/model-providers.md`, `setup.md`, `skills.md`, `artifacts.md`, `docs/content/security/inference-endpoint.md`, `sandbox.md`, `docs/content/architecture/agent-runs.md`, `docs/content/operations/upgrades.md`, `crates/df-agent-channel/docs/configuration.md`, `crates/factory-agent/docs/configuration.md`, `deploy/README.md`.
- **Domain model:** new glossary terms **Harness image** and **Provider kind**. New ADR-0083 (harness images bring their own C runtime).
- **Tech debt:** TD-27 (container-backed tests cannot run on remote workers or in agent sandboxes, `MODULE.bazel`) stays: the new image tests are container-backed and add to it. This is why the spike needs a dedicated sandbox environment. TD-7 (behaviors without a test in `factory-agent/src/tests/`) stays: this change adds tests for its own behaviors there, but not for the old gaps. TD-68 (keep-alive tests wait on real deadlines) stays: this change does not touch keep-alive.
