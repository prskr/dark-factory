# Tasks

Container-backed tests (`df_test_postgres`, the image ACP tests) need a container socket; see `AGENTS.md`. The prototype `deploy/images/mistral-vibe-harness/` (`build.sh`, `test.sh`, `requirements.lock`, `README.md`) is on `main` since commit `fb989b5d`. The spike uses it as it is. Task 7.3 replaces it with Bazel targets.

## 1. Image spike (continued)

**Prerequisite: a sandbox environment with all of the following.** The first spike sandbox had none of the first four, so Alpine, arm64, a foreign glibc and a live run were never tested.
- **Container socket:** Podman or Docker that can run `debian:trixie-slim`, `debian:bookworm-slim`, `fedora:latest` (a foreign glibc with its own NSS modules) and `alpine:3`, with read-only bind mounts.
- **amd64 and arm64:** a native arm64 runner or qemu-user binfmt next to amd64, and ~3 GB free disk (prefix 388 MB per architecture, wheels and tarballs ~400 MB).
- **Approved network hosts:** `github.com` (python-build-standalone and patchelf releases), `pypi.org`, `files.pythonhosted.org`, `deb.debian.org` and `snapshot.debian.org` (pinned `libc6`, `libgcc-s1` and `libstdc++6`).
- **Tools:** `patchelf` 0.19.3 (as in `multitool.lock.json`), `dpkg-deb`, `readelf`, `curl` and `jq`. Python 3.13 for `pip install --target`: the python-build-standalone one is enough.
- **Fake model server:** an OpenAI-compatible server in a container that can script tool calls and a 429 answer. It serves TLS with a private CA, issued like the chart's cert-manager CA issuer issues the instance CA (same extensions), and logs requests. A Mistral key through a local instance's gateway is an extra, not a replacement.
- **A project image with Python and a second CA:** `debian:trixie-slim` plus `python3`, `ca-certificates`, and a second test CA in its system store, for task 1.5. It is the prototype of `deploy/images/vibe-test-project` (task 7.6).
- **Mistral access for tasks 1.8 and 9.3:** a Mistral Studio key, a Vibe CLI key (chat.mistral.ai, Code › Extensions) with access to the Mistral console, and the approved host `api.mistral.ai`. Without them, 1.8 blocks the preset models of group 6.

A board member provides this environment before group 1 starts (design D7). Every result goes into the "Research and spike" table of `design.md`. If option A fails on Alpine or arm64, stop and ask the board (design D7); do not start group 2.

- [ ] 1.1 Build the prototype prefix for amd64 and arm64 and run `test.sh` in `debian:trixie-slim`, `debian:bookworm-slim`, `fedora:latest` and `alpine:3` on both architectures. Verify that all eight runs pass `initialize` and `session/new`, and that `LD_DEBUG=libs` shows only prefix libraries (record the output per run).
- [ ] 1.2 Choose and pin the Debian glibc packages: `libc6`, `libgcc-s1` and `libstdc++6` for amd64 and arm64, from one Debian release through `snapshot.debian.org`, with `sha256`. Record the versions and the reason in design D1. Verify:
  - the libraries from these packages pass 1.1;
  - `getaddrinfo` of a host name works on Alpine (scenario "Name resolution on Alpine");
  - with Fedora's and Debian's `/etc/nsswitch.conf`, host and user lookups load no NSS module from outside the prefix (`LD_DEBUG=libs`). If one is loaded, record which, and apply the fix of design Risks (ship the module, or pin the lookups to `files dns`).
- [ ] 1.3 Do a live run against the model backend, on Debian and Alpine, amd64 and arm64. Use a minimal `config.toml` from design D2, the factory-like stdio MCP server of `test.sh`, and one prompt that makes Vibe run a `bash` tool and call an MCP tool. Record:
  - the background worker and PTY helper processes and their interpreter;
  - the ACP `tool_call` of the MCP tool (`title`, `name`, `_meta.tool_name`);
  - the time of `session/new` with and without `enable_model_catalog = false` and `enable_connectors = false`, without network;
  - with `ENABLE_USER_SITE = False` set in the prefix's `site.py` (design D1): whether the main process, the worker and the PTY helper ignore a `sitecustomize.py` and a package planted in `/data/home/.local/lib/python3.13/site-packages`;
  - what a project image's `PYTHONPATH` (pointing to a directory with an older `httpx`) does to Vibe. This goes into the guide as a known limitation.

  Verify: the tool calls complete; with the two settings `session/new` answers in under 5 s (amd64, native arm64) and makes no catalogue or connector request; and the planted user-site files are ignored in all three processes.
- [ ] 1.4 Write the prototype `sitecustomize.py` of design D9 into the prefix's `site-packages`: `truststore.inject_into_ssl()`, then add the file in `DF_HARNESS_CA_FILE`. It exits non-zero with a message naming the variable and the path when the file is unusable. Check it in a live Vibe session:
  - The fake model server serves TLS with a certificate of a private CA, and the CA is given only through `DF_HARNESS_CA_FILE` (no system store entry, no `SSL_CERT_FILE`).
  - Run a full prompt with a tool call on Debian and Alpine.
  - Record whether model requests from the main process and from the background worker (started with `-P`) succeed, and which hook works (truststore's `load_verify_locations` or a wrapper of `ssl.create_default_context`).

  Verify: the requests succeed with the variable and fail with a certificate error without it, and a missing file stops `vibe-acp` with the message. Write the final hook into design D9 and remove its "(unverified)" marks. If no hook reaches every context, stop and ask the board before group 2 (scenario "Gateway certificate").
- [ ] 1.5 Repeat the live run of 1.4 in the project image with Python and a second CA (prerequisite). A second fake-server container serves TLS with that second CA. Run `curl` and `python3 -c 'import urllib.request; …'` against it as `bash` tool calls. Verify:
  - both succeed, and the tool environment has no `SSL_CERT_FILE` (scenario "Tools keep their CA store");
  - negative control: the same calls with `SSL_CERT_FILE` set to the instance CA fail.

  If the first check fails, record why, and ask the board before group 2.
- [ ] 1.6 Make the model backend answer 429 (with `Retry-After`, and with a Mistral-style error body). Record the ACP error that `vibe-acp` returns for `session/prompt` (code, message, data). Verify: the captured texts are saved as test fixtures for task 5.2.
- [ ] 1.7 Check the remaining configuration facts against Vibe 3.2.4 (source and the live run):
  - the `trusted_folders.toml` format;
  - that `disabled_tools = ["web_search"]` removes `web_search` from the tool list;
  - whether `api_base` needs the `/v1` suffix;
  - `backend = "generic"` against an OpenAI-compatible server;
  - that `enable_builtin_models` exists;
  - that a trusted project `.vibe/config.toml` overrides `~/.vibe/config.toml` key by key, as the Vibe docs say;
  - whether Vibe fetches an admin-managed configuration at start (and from which host) when `api_base` is the gateway.

  Update design D2 and remove its "(unverified)" marks. Verify: the live run with the final document has no `web_search` in the model request's tool list and makes only requests to the model backend.
- [ ] 1.8 With a Mistral Studio key and with a Vibe CLI key, call `https://api.mistral.ai/v1/chat/completions` with each model of the Mistral preset (design D6), and record context window and max output tokens where `/v1/models` lists them. Verify: every preset model answers one request with each key; replace a model that does not in design D6.

## 2. Domain (`df-core`)

- [ ] 2.1 Write failing tests, then give `ConfigDocument` a delivery (`Env`, `File`) and `HarnessProfile` a `fixed_files` list (design D2). `check_skill_paths` includes both. Verify with `cargo test -p df-core harness`: OpenCode's document stays `OPENCODE_CONFIG_CONTENT`; scenarios "Profiles are consistent" (with the document file and fixed files) and "Skill directory over the Vibe configuration file".
- [ ] 2.2 Write failing tests, then add the `MISTRAL_VIBE` profile of design D3 and `PROFILES` of length 3. Verify with `cargo test -p df-core harness`: wire APIs, `MISTRAL_API_KEY`, the CA variable of design D9, `VIBE_DISABLE_EXTERNAL_MONITORING=1` and no `PYTHON*` variable, `.vibe/AGENTS.md`, skill directories (scenario "Vibe lists the factory skills": paths) and `.vibe/logs/session`.
- [ ] 2.3 Write failing tests, then render Vibe's `config.toml` (design D2, values from task 1.7) in `df-core/src/harness/mistral_vibe.rs`. Verify with `cargo test -p df-core mistral_vibe`:
  - the output parses as TOML and equals the design example for `mistral-large-4`;
  - the API style follows the wire API (scenarios "Chat Completions model", "API style per wire API");
  - all network features are off;
  - `web_search` is denied.
- [ ] 2.4 Write failing tests for the harness compatibility of `mistral-vibe`. Verify with `cargo test -p df-core`: scenario "Mistral Vibe with a Mistral model", and the claude-subscription scenarios still pass.
- [ ] 2.5 Write failing tests, then add `harness.mistralVibe` (`image`, `adapterCommand`, `env`) to `HarnessConfig` and its image map (design D3). Verify with `cargo test -p df-core config`: defaults, `deny_unknown_fields`, an image map with three harnesses. Document the keys in `crates/df-agent-channel/docs/configuration.md` (key, required/optional, default, effect) and run `just docs-build`.

## 3. Storage and gateway (`df-db`, `df-gateway`)

- [ ] 3.1 Write a `df-gateway` test for scenario "Mistral Vibe identifies itself upstream": the `User-Agent` and the model in the body reach the fake upstream of a `bearer` provider unchanged. Verify with `cargo test -p df-gateway`.
- [ ] 3.2 Write the migration: `personas_harness_check` accepts `mistral-vibe`. Regenerate `.sqlx/`. Verify with a `df-db` test that stores a `mistral-vibe` persona on a `bearer` provider, and with `cargo test -p df-db` with `SQLX_OFFLINE=true`.

## 4. Control plane (`df-agent-channel`, `df-k8s`)

- [ ] 4.1 Write failing tests, then build `Assign` for `mistral-vibe`:
  - files: `.vibe/AGENTS.md`, the rendered `.vibe/config.toml`, the fixed `.vibe/trusted_folders.toml`;
  - env: `MISTRAL_API_KEY=df-placeholder`, the CA variable of design D9, the fixed variables, `harness.mistralVibe.env`;
  - the adapter command from `harness.mistralVibe`.

  Verify with `cargo test -p df-agent-channel assign`:
  - "Mistral Vibe files";
  - "Chat Completions model" (env part);
  - "Mistral Vibe with a read-only workspace";
  - "Mistral Vibe adapter from the harness image" (the `Assign` adapter command is `/opt/harness/mistral-vibe/bin/vibe-acp` for a project without its own);
  - the OpenCode and Claude Code tests still pass.
- [ ] 4.2 Write failing tests, then mount `harness.mistralVibe.image` at `/opt/harness/mistral-vibe` for `mistral-vibe` runs. Verify with `cargo test -p df-k8s`: "Mistral Vibe image" and "No image configured". Update `crates/df-k8s/README.md`.
- [ ] 4.3 Add the `mistral-vibe` column to the harness table of `crates/df-agent-channel/docs/configuration.md` (wire APIs, variables, document file, prompt file, fixed files, skills, session state). Verify with `just docs-build`.

## 5. Runtime (`factory-agent`)

- [ ] 5.1 Write failing tests, then detect factory tool calls by design D4 in `factory-agent/src/transcript.rs` (`translate_tool_call`), with the factory tool list from the factory MCP server. Verify with `cargo test -p factory-agent transcript`:
  - "Claude Code factory tool";
  - "Mistral Vibe factory tool" (the tool call captured in task 1.3);
  - "Tool of another MCP server";
  - "Unknown tool behind the factory name";
  - the existing "factory in title" test still passes;
  - "OpenCode code mode": a code tool call whose code calls `tools.factory.recall(...)` stays `HARNESS`;
  - `test_only_the_mcp_factory_prefix_marks_factory_origin` in `factory-agent/src/tests/transcript.rs` is renamed after the new rule, because its name becomes false.
- [ ] 5.2 Write failing tests, then add Vibe's rate-limit texts from task 1.6 to `parse_rate_limit` in `factory-agent/src/harness.rs`. Verify with `cargo test -p factory-agent harness`: scenario "Mistral Vibe rate limit" with the captured errors, and a non-rate-limit Vibe error stays a failure.
- [ ] 5.3 Write failing tests for the `mistral-vibe` skill and session paths in the runtime. Verify with `cargo test -p factory-agent`, in two tests:
  - "Repository skill with the same name": with the profile's directories from `Assign`, a repository `.vibe/skills/release-notes` gives a `skills.repository_skill_shadowed` notice naming it;
  - "Resume a read-only workspace in a new pod": `.vibe/logs/session` is packed at run end and restored before the harness starts.
- [ ] 5.4 Update `crates/factory-agent/docs/configuration.md` where it describes factory tool origin and rate-limit detection. Verify with `just docs-build`.

## 6. Web UI (`df-web`) and e2e

Task 6.1 starts only after 6.0: PenPot is the master of the UI design.

- [ ] 6.0 Update the "Config - Model providers" boards in PenPot (`docs/design-workflow.md`): the Mistral preset. Update the "Config - Personas" boards: harness `mistral-vibe`. Verify that the boards are reviewed and linked in the PR.
- [ ] 6.1 Write failing tests, then:
  - offer the Mistral preset (design D6, models checked in task 1.8) in the provider form;
  - show `mistral-vibe` as "Mistral Vibe" in `harness_label` (`df-web/src/components/badges.rs`) and in the persona harness select.

  Verify with `cargo test -p df-web providers personas`: "Mistral preset", "Create a Mistral Vibe persona".
- [ ] 6.2 Add a `mistral-vibe` persona on a Mistral `bearer` provider to the e2e seed (`crates/df-e2e/src/data.rs`, `seed.rs`), and a new Playwright test "Mistral Vibe persona shows its harness" (the persona list shows "Mistral Vibe"). Verify with `just e2e-local`.
- [ ] 6.3 Update `docs/content/using/model-providers.md` (the Mistral preset; Studio key and Vibe key are both `bearer`, and a Vibe key belongs only to `mistral-vibe` personas). Verify with `just docs-build`.

## 7. Harness image and chart

- [ ] 7.1 Add `deploy/images/glibc.bzl` (`glibc_runtime_files` from the pinned `.deb` files) and generalize `patched_binary` with a `runtime` argument (`musl` default, `glibc` with `--force-rpath`) (design D1). Verify that `bazel --bazelrc=.bazelrc.agents test //deploy/images/claude-harness:structure_test //deploy/images/opencode-harness:structure_test` still passes.
- [ ] 7.2 Add to `MODULE.bazel`:
  - `VIBE_VERSION`, `PBS_RELEASE` and `PBS_PYTHON`;
  - the python-build-standalone archives (both target architectures and the exec platform) and the Debian packages of task 1.2, each with `sha256`;
  - `use_extension` of the new module extension `deploy/images/mistral-vibe-harness/extensions.bzl`, which reads `requirements.lock` and declares one `http_file` per wheel and architecture (design D1, "Lock update"; `MODULE.bazel` has no `load()`).

  Add the Bazel target `//deploy/images/mistral-vibe-harness:update_lock` and the new `cargo xtask update-mistral-vibe-lock` that wraps it (exec python-build-standalone, `pip download` per platform, the same package set on both). It rewrites only `requirements.lock`. Verify:
  - running the xtask twice gives no diff;
  - it runs in an agent sandbox without a host Python;
  - it fails when the two platforms resolve different package sets (a test with a stub index);
  - `bazel --bazelrc=.bazelrc.agents fetch //deploy/images/mistral-vibe-harness/...` succeeds.
- [ ] 7.3 Add `deploy/images/mistral-vibe-harness/BUILD.bazel`: the prefix genrule (hash-locked `pip install --target` with the exec python-build-standalone, trimming, `vibe-acp` entry point, the `sitecustomize.py` of design D9 from task 1.4 (checked in as `deploy/images/mistral-vibe-harness/sitecustomize.py`), `ENABLE_USER_SITE = False` in the prefix's `site.py` (design D1), `compileall`, glibc runtime, patching), an image index for amd64 and arm64, and a push target. Delete the prototype's `build.sh`, and rewrite its `README.md` for the Bazel targets, keeping no version pins in it (`check_versions.sh` then has no copy there to track). `test.sh` becomes the `:test` of task 7.5. Verify with `bazel --bazelrc=.bazelrc.agents build //deploy/images/mistral-vibe-harness:image` for both platforms. Verify also that the build fails, for scenario "Wheel not in the lock", when:
  - a wheel hash in the lock is changed;
  - a dependency is removed from the lock (`--no-deps` installs without it, so the genrule runs `pip check` on the result).
- [ ] 7.4 Add `:structure_test`. Verify with `bazel --bazelrc=.bazelrc.agents test //deploy/images/mistral-vibe-harness:structure_test`, which checks with `readelf`:
  - the interpreter;
  - DT_RPATH present and no DT_RUNPATH;
  - every NEEDED library of `bin/python3` and of each extension module is in `lib/`;
  - byte code is present;
  - no `vibe-rs`, Tk, IDLE, test suite or `pip`;
  - `sitecustomize.py` of design D9 in `lib/python3.13/site-packages/`;
  - `ENABLE_USER_SITE = False` in `lib/python3.13/site.py`.

  Scenarios: "Interpreter and library path", "Image content".
- [ ] 7.5 Add `:test` as `sh_test` (tags `external`, `no-sandbox`), from the prototype `test.sh`. In `debian:trixie-slim`, `debian:bookworm-slim`, `fedora:latest` and `alpine:3`, it checks:
  - the native imports with `LD_DEBUG=libs`, run without `-I` (as `vibe-acp` starts, so `site`, `sitecustomize` and `truststore` load too);
  - the worker and PTY helper commands;
  - ACP `initialize` and `session/new` with the generated `config.toml`;
  - in `fedora:latest`: host and user lookups with `LD_DEBUG=libs` load only NSS modules from the prefix;
  - `vibe-acp` with `DF_HARNESS_CA_FILE` pointing to a missing file exits non-zero before `initialize`, naming the variable and the path.

  Verify with `bazel --bazelrc=.bazelrc.agents test //deploy/images/mistral-vibe-harness:test` on amd64 and arm64 (needs a container socket). Scenarios: "ACP from the volume on glibc and musl images", "Native imports only from the image", "Session start without a model catalogue", "Lookups on a foreign glibc", "Unreadable CA file".
- [ ] 7.6 Add two test images, built by Bazel for amd64 and arm64 and pinned like the other test images:
  - `deploy/images/fake-model-server`: an OpenAI-compatible server with scripted answers (tool calls, a 429), TLS from a test CA, and a request and DNS log.
  - `deploy/images/vibe-test-project`: `debian:trixie-slim` plus `python3`, `ca-certificates`, and a second test CA added with `update-ca-certificates`.

  Both test CAs are issued like the chart's cert-manager CA issuer issues the instance CA; record their extensions.

  Then add `:live_test` as `sh_test` (tags `external`, `no-sandbox`). It runs the harness image in `debian:trixie-slim`, `vibe-test-project` and `alpine:3` against the fake server, with the instance test CA given only through the CA variable of design D9. It runs the files and env that `df-agent-channel` renders for `mistral-vibe` (fixture from task 4.1). Each behavior is its own named test case:
  - "Tool calls without a permission round trip": a `bash` tool call completes without a `session/request_permission`;
  - "Shell tool in a run": the command's env has no `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH`;
  - "Tool list": no `web_search`; factory tools from a stub `factory` MCP server;
  - "Start without egress": only the model server is resolved and contacted, with no title request;
  - "Gateway certificate": main process and worker, CA only in `DF_HARNESS_CA_FILE`;
  - "Tools keep their CA store" (in `vibe-test-project`): a `bash` tool's Python `urllib` request to a second fake-server container, which uses the second CA, succeeds, and the tool env has no `SSL_CERT_FILE`. Negative control: the same call with `SSL_CERT_FILE` set to the instance test CA fails;
  - "Packages installed by a tool": a `sitecustomize.py` that writes a marker file and an `httpx` that raises on import, planted in `/data/home/.local/lib/python3.13/site-packages`, change nothing; the model requests complete and no marker file exists;
  - "Both instructions": `/data/home/.vibe/AGENTS.md` and a repository `AGENTS.md` are in the request;
  - "Repository configuration overrides the model": a repository `.vibe/config.toml` with a second model on provider `df` as `active_model`; the model request names it, and `web_search` is still not offered;
  - "Vibe lists the factory skills": a skill below `.vibe/skills` is offered to the model;
  - "Resume after a run": `session/load` in a new `vibe-acp` process replays the history;
  - "Name resolution on Alpine": the model server is addressed by host name.

  Verify with `bazel --bazelrc=.bazelrc.agents test //deploy/images/mistral-vibe-harness:live_test` (needs a container socket) and in the Harness images workflow.
- [ ] 7.7 Extend `deploy/images/check_versions.sh` with the Vibe version (`MODULE.bazel`, `requirements.lock`, the `df-core` default image, chart values and README, the reference docs). Extend `renovate.json`:
  - a PyPI datasource for `mistral-vibe` on `VIBE_VERSION` and the image tag copies, with the post-upgrade task `cargo xtask update-mistral-vibe-lock`;
  - a github-releases datasource for `PBS_RELEASE`.

  Verify by changing one copy locally and seeing `check_versions.sh` fail (scenario "Version copies agree"), and with `npx --yes renovate-config-validator` or the repo's Renovate check.
- [ ] 7.8 Change the workflows. They are a protected path: the push needs a human approval.
  - `.github/workflows/harness-images.yaml`: build, structure test, ACP test and live test for pull requests that change the image. amd64 runs on `ubuntu-latest`. A **new arm64 job** on `ubuntu-24.04-arm` runs the ACP and live tests; today only the structure test runs on arm64.
  - `.github/workflows/release.yaml`: structure test, and push `mistral-vibe-harness:<Vibe version>` for both architectures without `latest`. Its digest goes into the env block of the release-notes step.
  - `cliff.toml`: a `RELEASE_TAG_*`/`RELEASE_DIGEST_*` row for the image in the artifact table.
  - `.github/workflows/renovate.yaml`: add `update-mistral-vibe-lock` to `RENOVATE_ALLOWED_COMMANDS`, and allow the hosts it needs (`pypi.org`, `files.pythonhosted.org`).

  Verify with a pull request run of the Harness images workflow (both jobs green). Verify also with a `workflow_dispatch` dry run of the release workflow if it offers one, otherwise with the first release after merge (scenarios "Published with the Vibe version", "Mistral Vibe harness image"); record which.
- [ ] 7.9 Add `image.harness.mistralVibe.{repository,tag,digest}` to the chart's values and `values.schema.json`, the helper `dark-factory.harness.mistralVibe.image` and `harness.mistralVibe.image` in the configmap. Regenerate the chart README and the snapshot tests. Verify with Helm unit tests "Mistral Vibe image" and "Missing Mistral Vibe version".
- [ ] 7.10 Set ADR-0083 (`docs/adr/0083-harness-images-bring-their-own-c-runtime.md`, written with this proposal) to Accepted in the file and in `docs/adr/README.md`. Add the spike's final glibc pins to the ADR. Before merging, check all origin branches for another 0083 and renumber if needed. Update `deploy/README.md` (glibc runtime rule, image size). Verify with `just docs-build`.

## 8. Guide

- [ ] 8.1 Write `docs/content/using/mistral-vibe.md` ("Run a persona with Mistral Vibe", design D8):
  - the provider with a Studio key or a Vibe CLI key;
  - the persona;
  - what is turned off and why (`web_search`, catalogue, telemetry);
  - the trusted workspace, and that the repository's `.vibe/config.toml` overrides the generated settings (model, provider, tools), while the gateway and the egress policy still apply;
  - session resume;
  - the image size;
  - the terms note (a personal key is for one person's own use; shared instances need a Team or commercial plan);
  - known limitation (design D1, from task 1.3): the harness inherits the project image's `PYTHONPATH` and `PYTHONHOME`. A project image should not set `PYTHONHOME`, and should keep `PYTHONPATH` free of packages that Vibe also uses.

  Link it from `docs/content/using/_index.md`. Verify with `just docs-build`.
- [ ] 8.2 Add `mistral-vibe` to every other published page that names harnesses (design D8):
  - `docs/content/using/setup.md`: the harness list;
  - `docs/content/using/skills.md`: the skill directory table and the precedence table;
  - `docs/content/security/inference-endpoint.md`: base URL, key, configuration file and CA variable per harness (design D9);
  - `docs/content/security/sandbox.md` and `docs/content/architecture/agent-runs.md`: session state directories and resume;
  - `docs/content/using/model-providers.md`: the harness compatibility section;
  - `docs/content/using/artifacts.md`: the wording on factory tool origin (design D4);
  - `docs/content/operations/upgrades.md`: the upgrade note, and the rollback steps of the design's Migration Plan.

  Verify with `just docs-build`, and check with `grep -rn "opencode" docs/content` that no harness list still names only two harnesses.

## 9. Integration checks

- [ ] 9.1 Run `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo deny check`, `cargo xtask check-file-length`, `cargo xtask check-test-names` and `just bazel-test`. Verify that all pass.
- [ ] 9.2 Do a manual run with a `mistral-vibe` persona on a local instance (fake upstream or real Mistral key), on a Debian and an Alpine project image. Check:
  - the factory MCP server offers its tools, `ask_question` works, and the transcript marks them `FACTORY`;
  - model requests go only to the gateway, with no title request;
  - the DNS log shows no other host at start (scenario "Start without egress");
  - `web_fetch` shows in the egress log;
  - the tool list has no `web_search`;
  - the repository `AGENTS.md` and the system prompt are both in the model's context;
  - a repository `.vibe/config.toml` with another model on provider `df` changes the model of the run;
  - run 2 resumes the session (task volume and read-only chat);
  - skills are listed, and a shadowed `.vibe/skills` entry gives the notice.

  Record the results in this task.
- [ ] 9.3 With a Vibe CLI key (from chat.mistral.ai, Code › Extensions) on a `bearer` provider at `https://api.mistral.ai`, run a `mistral-vibe` persona with `mistral-large-4` through the gateway. Then check in the Mistral console which allowance was charged (Vibe or API). Record the result here and in `docs/content/using/mistral-vibe.md`. Verify with `just docs-build`.

## Workflow follow-up

- Archive the change after review. Before archiving, propose backlog tasks for the "backlog (proposed at archive)" items of the proposal and design.
- Open an `[OpenSpec]` tracking issue after the change merges.
