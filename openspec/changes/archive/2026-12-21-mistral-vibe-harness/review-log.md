# Review log: mistral-vibe-harness

- BASE: d8967cc46 (after the rebase onto `origin/main` on 2026-12-20, 11:28; was cb5a2a00. Commit SHAs in the rounds below refer to the history before that rebase.)
- Store: none
- Implementer: vibe
- Status: done (2026-12-21: 7.8 verified by the green PR #650 runs; see "Finish (section 10)")

## Setup (2026-12-19)

- DESIGN: none needed (`design-boards.md`)
- DOCKER_HOST: unix:///var/run/docker.sock (arm64 host, x86_64 binfmt emulation registered)
- User decisions: tasks 1.8 (Studio key half), 9.2 and 9.3 stay open for the user. The Vibe CLI key of the local `vibe` install may be used. Ask the user when the Mistral console is needed.

## Implementation

| Section | Commit | Tasks | Notes |
|---------|--------|-------|-------|
| 1 | `3cd1dec5`, `0371c637` | 8/41 | 1.5 reworded by user decision (D9). 1.8 open: Studio-key half. D6: `zai-glm-5-4` → `zai-glm-5`. |
| 2 | `f858e51f` | 13/41 | `toml` dev-dep held at 0.8; `config.rs` 1458/1500 lines |
| 3, 4 | `9d15f9fa`, `7361abb3` | 18/41 | 3.1 pins UA pass-through with a stand-in UA (real UA not captured) |
| 5 | `55b7667a`, `6e3b2e13` | 22/41 | 5.2 adds no phrase (existing ones match). Observed: runtime skill-path check ignores session state dirs (pre-existing) |
| 6 | `5c6e9ac6`..`09deacf0` | 25/41 | harness select labels every harness. Spec delta `model-providers` and proposal still name `zai-glm-5-4`: fix in section 8 |
| 7 | `e2be76cae`..`7f23d9888` | 33/41 | budget ran out: 7.6 open, 7.8 committed without live-test steps, unticked (needs a PR run after a human-approved push) |

| 7 (cont.) | `7397c39a0`..`8429022c4` | 34/41 | 7.6 done; user decision: generated config replaces Vibe's built-in `mistral` provider with `backend = "generic"` (no managed-config fetch) |
| 8, 9.1 | `f57918c4a`, `32009c670` | 37/41 | open for the user: 1.8, 7.8, 9.2, 9.3 |

## Round 1 (2026-12-20)

- Implementer: `32009c670`, tasks 37/41, checks: clippy, machete, deny, full Bazel suite 71/71 incl. `:live_test`, docs-build; container tests ran
- Reviewed range: cb5a2a00...32009c670
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `specs/acp-harness/spec.md:97-105`, `proposal.md:26` | Requirement omits the `mcp_` prefix the code strips; scenario uses `factory.read_artifact`, Vibe sends `mcp_factory.<tool>` | fix-now | fixed (d0eda78f6) |
| P2 | Spec | Blocking | `specs/mistral-vibe-harness/spec.md:9-21` | "Built-in provider replaced" inserted mid-requirement; two scenarios now under the wrong requirement | fix-now | fixed (d0eda78f6) |
| P3 | Spec | Blocking | `specs/mistral-vibe-harness/spec.md` "Tools keep their CA store" | Negative control states `SSL_CERT_FILE` alone fails; false on hashed stores (task 1.5 decision) | fix-now | fixed (d0eda78f6) |
| P4 | Spec | Blocking | `crates/df-agent-channel/src/assign/tests/mistral_vibe.rs:116` | "no `SSL_CERT_FILE`" in Assign env untested | fix-now | fixed (d0eda78f6) |
| P5 | Spec | Blocking | `.github/workflows/harness-images.yaml:6-27` | Renderer (`df-core/src/harness/mistral_vibe.rs`) and `testdata/mistral-vibe-config.toml` don't trigger the image workflow | fix-now | fixed (d0eda78f6) |
| P6 | Spec | Blocking | `docs/content/using/skills.md` | "Dark Factory skill wins" for Vibe stated as fact, unverified | fix-now | fixed (d0eda78f6) |
| S1 | Standards | Blocking | `Cargo.toml:182`, `docs/architecture.md` | New workspace dep `toml` (df-core dev) not in architecture.md (AGENTS.md MUST) | fix-now | fixed (d0eda78f6) |
| S2 | Standards | P1 | `deploy/images/mistral-vibe-harness/acp_live.py:396,694` | Fixed sleeps before asserts; poll with deadline | fix-now | fixed (d0eda78f6) |
| S9 | Standards | P1 | `deploy/images/mistral-vibe-harness/test.sh:29` | EXIT trap `chmod` unguarded under `set -e` (fixed in live_test.sh) | fix-now | fixed (d0eda78f6) |
| S8 | Standards | P1 | `crates/df-web/src/components/badges.rs:252` | Literal harness names instead of constants; `opencode` not "OpenCode" | fix-now | fixed (d0eda78f6) |
| P8 | Spec | P1 | `crates/df-web/src/config_pages/personas.rs:305` | Select labels every harness: unrecorded decision; setup.md values | fix-now | fixed (d0eda78f6) |
| S7 | Standards | P1 | `assign.rs:692,714`, `df-core/src/harness.rs:71` | `ConfigInput` + render duplicated; `file_path()` unused in prod | fix-now | fixed (d0eda78f6) |
| S3 | Standards | P1 | `docs/content/operations/upgrades.md:414-420` | Lines not wrapped at ~100 | fix-now | fixed (d0eda78f6) |
| S4 | Standards | P1 | `docs/content/security/sandbox.md:211`, `using/model-providers.md:164` | Orphan wrap lines | fix-now | fixed (d0eda78f6) |
| S10 | Standards | P1 | `docs/development.md:289` | xtask table lacks `update-mistral-vibe-lock` | fix-now | fixed (d0eda78f6) |
| P7 | Spec | P1 | `design.md:33` | Research row still says generic backend means no fetch | fix-now | fixed (d0eda78f6) |
| S5 | Standards | P2 | `crates/df-core/src/harness/mistral_vibe.rs:79` | Hand-written TOML escaper; matters when the document gains user-controlled fields | tech-debt | tech-debt (TD-153) |
| S6 | Standards | P3 | `tools/xtask/src/update_mistral_vibe_lock.rs:230` | Closure where a trait fits | cosmetic | cosmetic |
| P9 | Spec | P3 | `acp_live.py` "Packages installed by a tool" | Planted fake `httpx` may never be imported (Vibe uses `httpx2`); the marker carries the case | cosmetic | cosmetic |

User decision: Fix blocking + P1. S5 → tech debt at finish; S6, P9 cosmetic.

## Round 2 (2026-12-20)

- Implementer: `d0eda78f6`, tasks 37/41, checks: clippy, df-agent-channel + df-web 2221 pass, image tests 3/3 (live 14/14), validate, docs-build; container tests ran
- Reviewed range: 3769f3c9e...d0eda78f6. All round-1 fix-now rows confirmed fixed by Standards and Spec.
- Security: 0 findings
- Convergence rule: all new findings are in code the fix round changed, so they are blocking.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P10 | Spec | Blocking (regression) | `deploy/images/mistral-vibe-harness/acp_live.py:674-693` | Clash reuses `release-notes`; the run's copy is asserted absent, so no check left that Vibe offers the second delivered skill (scenario "Vibe lists the factory skills") | fix-now | fixed (a81fe10bb) |
| P11 | Spec | Blocking | `docs/content/using/skills.md:134` | Vibe row covers only repository `.vibe/skills`; order for repository `.agents/skills` neither stated nor tested | fix-now | fixed (a81fe10bb) |
| P12 | Spec | Blocking (nit) | `design.md:33` | Original "no fetch happens" claim still in the row next to the correction | fix-now | fixed (a81fe10bb) |
| S11 | Standards | Blocking (nit) | `acp_live.py:687` | Comment names "fix round 1" | fix-now | fixed (a81fe10bb) |
| S12 | Standards | Blocking (nit) | `acp_live.py:719-724` | `wait_update` result discarded, then the same check re-run | fix-now | fixed (a81fe10bb) |

User decision: Fix all 5.

## Round 3 (2026-12-20)

- Implementer: `a81fe10bb`, live test 14/14, docs-build, validate; container tests ran
- Reviewed range: 516bd7081...a81fe10bb. P10, P11, P12, S11, S12 confirmed fixed by Standards and Spec.
- Security: not run (test and docs only)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S13 | Standards | P3 | `acp_live.py:64-65,684-685` | `HOME_SKILL_MARKER` / `AGENTS_HOME_MARKER` mark delivered clash copies; `AGENTS_HOME` suggests `~/.agents/skills` | cosmetic | cosmetic |

No blocking review finding open.

## Finish (2026-12-20)

- Container tests: ran in every round (`/var/run/docker.sock`); none skipped. amd64 image tests ran only under binfmt emulation before the provider and trap fixes; CI runs them natively.
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` ok; `test //deploy/images/mistral-vibe-harness/...` 3/3 (uncached) at `a81fe10bb`.
- Docs: `just docs-build` ok. Pages added: `docs/content/using/mistral-vibe.md`. Changed: `using/{_index,setup,skills,model-providers,artifacts,agent-runs}.md`, `security/{inference-endpoint,sandbox}.md`, `operations/upgrades.md`, `docs/development.md`, `docs/architecture.md`, `crates/df-agent-channel/docs/configuration.md`, `crates/factory-agent/docs/configuration.md`.
- Tech debt: TD-153 (S5).
- Status `stopped`: tasks open for the user, all blocking until done:
  - 7.8 push (the user pushes after completion; the protected-path approval does not apply) and a green Harness images PR run on both architectures
  - 9.2 manual run: the user verifies end to end on the dev instance
  - 9.3 Vibe CLI key run and Mistral console allowance check, in the same dev-instance check
- 1.8 closed in fix round 3 (`4fbf7058e`): the user ran the Studio-key half by hand; preset limits set by the user.

## Round 4 (2026-12-20)

- Implementer: `4fbf7058e` (fix round 3: task 1.8 result, Mistral preset limits, `PresetModel` limits back to `i64`), tasks 38/41, df-web 1674 pass, docs-build, validate; container tests ran
- Reviewed range: 51406345a...4fbf7058e. Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R4-P3, R4-S2 | Spec, Standards | Blocking | `crates/df-web/src/config_pages/providers/tests/lifecycle.rs:203-207` | Limits asserted row-wide: swapped values or deepseek's equal values pass | fix-now | fixed (8ffcec841) |
| R4-S1 | Standards | Blocking (nit) | `crates/df-web/src/config_pages/providers.rs:189-190` | Comment narrates task history, wrong role | fix-now | fixed (8ffcec841) |
| R4-P1 | Spec | P1 | `tasks.md:19-20` | Preamble still says the 1.8 Studio-key half stays open | fix-now | fixed (8ffcec841) |
| R4-P2 | Spec | P1 | `review-log.md` Finish | Open list still names 1.8 | fix-now | fixed (orchestrator, this commit) |

User decision: Fix all.

- Fix round 4: `8ffcec841`, 18 changed lines (test, one comment, tasks.md); checked by the orchestrator (4fbf7058e...8ffcec841): each limit asserted on its named input, swap shown red by the implementer, df-web 1674 pass. Implementer used `sed -i` once for the temporary swap (reverted; not in the commit).

No blocking review finding open. Status stays `stopped` until the user closes 7.8, 9.2 and 9.3.

## Fix round 5 (2026-12-20, found by the user while deploying to the dev cluster)

- Gap: `//deploy:dev` (`deploy/BUILD.bazel` target `dev`, `deploy/dev.sh`) pushed only the Claude Code and OpenCode harness images and set no `image.harness.mistralVibe.*`, so the chart fell back to the unpublished `mistral-vibe-harness:3.2.4` tag. No spec scenario covers the dev deployment, so no review round caught it.
- Fix: `895710b3f`, wiring like OpenCode in the `dev` target, `dev.sh` (`MISTRAL_VIBE_REPO`, push, `--set image.harness.mistralVibe.{repository,digest}`) and `values-dev.yaml`. `deploy/README.md` section 3 also corrected. Other `opencode-harness` wiring checked: `push_images`, e2e cluster loading, `check_versions.sh`, chart values and tests need no Vibe entry.
- Checked by the orchestrator (diff of `deploy/BUILD.bazel`, `dev.sh`, `values-dev.yaml`): matches the OpenCode wiring. Implementer checks: `bazel build //deploy:dev`, shellcheck, buildifier, `helm template` with the `dev.sh` values renders `harness.mistralVibe.image` with the pushed repository and a digest. Not run: the actual push and dev deploy (user).

## Fix round 6 (2026-12-20, found by the user on the dev cluster)

- Bug: a `mistral-vibe` run failed with `cannot start /opt/harness/mistral-vibe/bin/vibe-acp: No such file or directory`. `df-k8s` mounts the harness image ROOT at `/opt/harness/<harness>`, but the Vibe image held its content below `opt/harness/mistral-vibe/` (`assemble_prefix.sh` tarred `opt`, the glibc layer used `PREFIX + "/lib"`), so the files landed at `/opt/harness/mistral-vibe/opt/harness/mistral-vibe/...`. The image tests mounted that subdirectory instead of the image root, which hid it; no review round caught it.
- Fix: `dafe4892c`. Prefix content and glibc `lib/` at the image root; patched interpreter, DT_RPATH, shebang and `pyvenv.cfg` keep naming the mount path. Regression test in `test.sh` structure check (entry point, python and loader at the root, no `opt/`), seen red on the old image. All image tests mount the extracted image root like the sandbox. A leaked `REPO.bazel` from the PBS repo removed and asserted absent. build-pipeline spec delta, D1, image README, `deploy/README.md`, tasks 7.3/7.5 corrected.
- Implementer checks: `:structure_test`, `:test` (4 images), `:live_test` 14/14, `build //deploy:dev`, shellcheck, buildifier, validate.
- Checked by the orchestrator on the rebuilt OCI layout: prefix layer root `bin lib pyvenv.cfg`, `./bin/vibe-acp` with shebang `#!/opt/harness/mistral-vibe/bin/python3`; glibc layer root `lib` with the loader and `libc.so.6`; no `opt/`. Not run: a sandbox on the dev cluster (user).

## Fix round 7 (2026-12-20, found by the user on the dev cluster)

- Bug: after fix round 6, `vibe-acp` failed with `Permission denied (os error 13)`. `assemble_prefix.sh` tarred the modes the build left (umask 007): the image root, `bin/`, `lib/` and 49 more directories were `drwxrwx---` (owner 0), 3 files `-rw-r-----`; the sandbox runs as uid 1000. The image tests ran containers as root, which ignores modes.
- Fix: `a2975849c`. Tar with `--mode='u=rwX,go=rX'`; layer-mode check in `test.sh` over both layers (read for others, execute on directories and executables, no group/other write), seen red first; `:test` and `:live_test` run `vibe-acp` as `--user 1000:1000` (the pod's `run_as_user`). Glibc layer already had constant modes.
- Reported, not changed: the OpenCode and Claude Code image tests also run as root without a mode check; their layers are clean today (constant modes from `image_layer`). Candidate follow-up.
- Checked by the orchestrator on the rebuilt OCI layout: prefix layer 1454 `drwxr-xr-x`, 12731 `-rw-r--r--`, 168 `-rwxr-xr-x`, 3 symlinks; glibc layer 17 `-rwxr-xr-x`; `./`, `./bin/` `drwxr-xr-x`. Not run: a sandbox on the dev cluster (user).

## Fix round 8 (2026-12-20, found by the user on the dev cluster)

- Bug: `vibe-acp` started, but the first model request failed with `[SSL: CERTIFICATE_VERIFY_FAILED] unable to get local issuer certificate`. The runtime starts the harness through the Landlock wrapper, which removes every `DF_*` variable except `KEPT_ENV` (`crates/factory-agent/src/sandbox.rs`), so `DF_HARNESS_CA_FILE` from `Assign` never reached Vibe and the `sitecustomize.py` hook added no CA. The image and live tests start `vibe-acp` without the wrapper; the other harnesses use `NODE_EXTRA_CA_CERTS` (no `DF_` prefix). No review round caught it.
- Ruled out by the orchestrator against the dev gateway (port-forward, public certificates only, current image as uid 1000 on Debian with the variable set): the chain verifies with `openssl verify -x509_strict -partial_chain`; every Vibe 3.2.4 TLS context (`vibe.utils.http`, `mistralai_vibe_local_harness.vibe._ssl`, strict and truststore) completes the handshake, also with the pod's proxy variables.
- Fix: `8b94ce628`. `DF_HARNESS_CA_FILE` added to `KEPT_ENV` (a harness variable set by the control plane, not a runtime variable). Tests: the real wrapper keeps it and still hides `DF_CONTROL_PLANE_ADDR`, `DF_TLS_DIR`, `DF_LANDLOCK`, `DF_DATA_DIR` (`crates/factory-agent/tests/sandbox.rs`), and the unit test of `hidden_runtime_vars`; both seen red first. No other profile variable has a `DF_` prefix. `crates/factory-agent/docs/configuration.md` and `docs/content/security/sandbox.md` updated.
- Checked by the orchestrator (diff of `sandbox.rs`). Implementer checks: clippy, factory-agent 461 pass, workspace build, docs-build. Not run: the dev cluster (user; needs the new runtime image).
- Follow-up candidate: no test runs a real harness image through the runtime's wrapper in a pod-like setup; the e2e suite uses the fake ACP agent.

## Fix round 9 (2026-12-20, requested by the user, outside the change's spec)

- `263742a87` `gateway: log model provider error responses`: one WARN per 4xx/5xx provider answer (run path: `run_id`, status, host, provider request id, 1 KiB body excerpt; minion path: same plus minion job and task id), the two inference 404 paths raised from debug to warn, `docs/content/observability/logging.md`. Tests seen red first; df-gateway 513 pass. Checked by the orchestrator (relay diff: 2xx not inspected, record emitted at body end and on drop). No reviewer (outside the change).

## Dev-cluster 422 (2026-12-20, found by the user)

- Symptom: after fix round 8, runs get tokens, then the turn ends with `422 Unprocessable Entity` on `/inference/v1/chat/completions`.
- Cause, reproduced by the orchestrator with the local vibe CLI against `api.mistral.ai` and a Vibe key: the rendered config gives the `df` provider `backend = "generic"`, which sends the model's earlier reasoning back as `reasoning_content` on the assistant message after a tool call. Mistral rejects it: `extra_forbidden`, `loc: body.messages[2].assistant.reasoning_content`. The first request of a turn passes; the live test's fake model server accepts any field, so no test caught it.
- Measured alternatives: `backend = "mistral"` completes the multi-step turn (reasoning sent as Mistral `thinking` content chunks, plus `metadata`, `parallel_tool_calls`, `prefix`), but contacts `chat.mistral.ai` once (managed-config fetch, fails open per Vibe's code). Adding `vibe_base_url` (top-level key, default `https://chat.mistral.ai`) pointed at the provider base removes that contact: only the configured host is reached. No generic-provider setting keeps reasoning out of the history (`reasoning_field_name` only renames the field).
- Side finding: Vibe 3.2.x warns that `web_search` in `disabled_tools` matches no tool (web search is a connector tool, already off through `enable_connectors = false`).
- User decision: model providers get a provider kind (`generic` default, `mistral`, later e.g. `bedrock`) next to the wire API, not a new wire API (Mistral chat is the OpenAI chat wire format; routing, upstream selection and usage parsing stay keyed on `WireApi`). One big change: this change gains the kind (DB, df-web form and Mistral preset, Assign/proto) and full Mistral support for Vibe (backend and `vibe_base_url` by kind), OpenCode and the minion. Next step: `/openspec-update-change mistral-vibe-harness`, then resume this skill.
- Backlog: the "backlog (proposed at archive)" items of proposal and design are proposed at archive, per the workflow follow-up in `tasks.md`.

## Section 10 (2026-12-20)

- Run A (vibe): 10.1 `611f35526`, 10.2 `bbc74dcce`, 10.3 `07a5b1fac`, 10.6 `88cdbd8f8`; 42/48. Container tests ran. Kind select not checked in a browser (no browser tool).
- Run B (vibe): BLOCKED on 10.4. Vibe 3.2.4 with `backend = "mistral"` makes two start GETs (managed config and model card `<api_base>/models/<model>`), the spec allowed one. User decision: the gateway answers both with 404 for now; artifacts updated in `74f972075`; run B resumed.
- Run B resumed: 10.4 `dc966a00f`, 10.5 `e50c971a3` (+ fixups `8623b0015`, `33dad82a2`), 10.7 `9098c38e9`; 45/48 (open: 7.8, 9.2, 9.3, the user's). Full clippy, Bazel 7/7 (both `:live_test`), docs-build green; container tests ran. OpenCode 2.5.1 bundles `@ai-sdk/mistral` (live test; `@ai-sdk/openai-compatible` control fails). Fake server: AAAA for known names now NODATA; script entries match tools/no-tools (OpenCode title request race). Flag for 7.8: `harness-images.yaml` paths filter misses the new files.
- HEAD_5: `33dad82a2`. Round 5 reviews `5daa514df...33dad82a2`.

## Round 5 (2026-12-20)

- Reviewed range: 5daa514df...33dad82a2 (section 10). Security: 0 findings. Coverage (Spec): 9/9 requirements.
- Claims partly verified: `@ai-sdk/mistral` bundled (the live test's DNS resolves only `model-server`, but the network is not `--internal`); the `@ai-sdk/openai-compatible` control is a manual run, not a checked-in test. Neither is required by the spec.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R5-P1 | Spec | Blocking | `crates/df-agent-channel/docs/configuration.md:116` | OpenCode key table misses `@ai-sdk/mistral` for kind `mistral` | fix-now | fixed (`bead03eac`) |
| R5-P3 | Spec | Blocking | `crates/df-gateway/src/inference/route.rs:81` | No gateway test pins the 404 for the managed-config and model-card GETs | fix-now | fixed (`259e79612`) |
| R5-P4 | Spec | P1 | `deploy/images/mistral-vibe-harness/acp_live.py:524` | "Web search not offered" checked only with the generic backend | fix-now | fixed (`7bdf7053a`) |
| R5-S1 | Standards | P1 | `crates/df-core/src/harness/opencode.rs:145` | Test name says generic, test checks kind Mistral | fix-now | fixed (`51a1a46c1`) |
| R5-S2 | Standards | P1 | `crates/df-core/src/harness/mistral_vibe.rs:39` | `match` duplicates `ProviderKind::as_str()` | fix-now | fixed (`467bc2c74`) |
| R5-S4 | Standards | P1 | `docs/content/using/model-providers.md:181`, `opencode.md:34` | Orphan wrap lines | fix-now | fixed (`9608df097`) |
| R5-S5 | Standards | P1 | `crates/df-e2e/src/data.rs:245` | Comment narrates task numbers | fix-now | fixed (`0d9b67733`) |
| R5-P2 | Spec | P1 | `design.md:295` | D10 results table says OpenCode "not verified" | fix-now (orchestrator) | fixed (this commit) |
| R5-S3 | Standards | P3 | `mistral_vibe.rs:113`, `opencode.rs:61` | Redundant `ProviderKind` imports in test modules | cosmetic | cosmetic |

User decision: Fix blocking + P1.

## Fix round 10 (2026-12-21)

- Implementer (vibe): seven `fixup!` commits `bead03eac`..`0d9b67733`, one per item; 45/48. fmt, full clippy, machete, nextest (df-core, df-gateway, df-e2e), Bazel `df_core_test`, `df_gateway_test`, `mistral-vibe-harness:live_test` (uncached), docs-build green. Container tests ran. R5-P3 seen red with a temporary match arm.
- Reviewed range: 7c58aa2e7...0d9b67733, 41 changed lines: checked by the orchestrator. Each hunk does exactly its fix-list item. The one production line (`mistral_vibe.rs`, `as_str()`) is pinned by both fixture-equality tests and adds no input path, so no reviewer sub-agents ran (outside the strict "test code only" rule; noted here).

## Round 6 (2026-12-21): task 10.8

- Background: the user found in 9.2 that Vibe's factory tool calls show the raw title `mcp_factory.ask_question` (Claude Code's adapter sends `factory: ask_question`). User decision: fix in this change; spec `task-ui` requirement "Factory tool call titles alike for every harness" and task 10.8 added in `2d387b89a`. 9.2 and 9.3 recorded and ticked there (Alpine image and `.vibe/skills` checks skipped, risk accepted by the user).
- Implementer (vibe): `5243e9d02`, 48/49 (open: 7.8). df-web clippy and tests, Bazel `df_web_test` green.
- Reviewed range: 2d387b89a...5243e9d02. Security: 0 findings. Coverage (Spec): 7/7.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R6-P1 | Spec | Blocking | `crates/df-web/src/chat_pages/tests/details.rs:110` | A `FACTORY`-origin `create_task` call keeping its delegation title is untested (the existing test stores a harness-origin event) | fix-now | fixed (`a110854ed`) |
| R6-S1 | Standards | P1 | `crates/factory-agent/src/transcript.rs:244` | Two copies of the factory tool name parse (no shared crate allowed); no pointer between them | fix-now | fixed (`a110854ed`) |

User decision: Fix blocking + P1.

- Fix round 11: `a110854ed` (fixup of `5243e9d02`). Test `a_factory_create_task_call_from_vibe_shows_the_delegation_title` (pure unit test, a coverage pin: passes with the 10.8 code, fails if the normalized title replaced the delegation title) and a two-line doc-comment pointer. df-web + factory-agent nextest, Bazel 3/3 green. Reviewed range 94f114adb...a110854ed (33 lines, test code and a doc comment): checked by the orchestrator, each hunk matches its item.

## Finish (section 10, 2026-12-21)

- Container tests: ran in every run and fix round; none skipped.
- Bazel build: not needed (no `Cargo.toml`/`Cargo.lock` change since `5daa514df`).
- Docs: `just docs-build` ok. Changed in section 10: `docs/content/using/{model-providers,opencode,mistral-vibe}.md`, `docs/content/operations/upgrades.md`, `docs/content/observability/logging.md` (fix round 9), `crates/df-agent-channel/docs/configuration.md`, `product/GLOSSARY.md` ("Provider kind").
- Tech debt: none new (TD-153 still applies).
- Update after round 6 (2026-12-21): 9.2, 9.3 and 10.8 done; 48/49. No blocking finding open.
- Status `done` (2026-12-21): 7.8 verified by PR #650 (Harness images run 50804550543 green on amd64 and arm64, `bazel` green on remote execution; fixes `063875c74` paths filter, `9d060fd1a` live-test home per image, `f00dfec50` python links under remote execution). Was `stopped`: only the user's task 7.8 was open (incl. the `harness-images.yaml` paths filter for the new test files). After deploy, set the dev Mistral provider's kind to `mistral` by hand. At archival: the Kaneo item (section "Section 10").
- **At archival (user's request):** remind the user to create the Kaneo backlog item (Kaneo was not connected on 2026-12-20). Title "Gateway routes `/v1/models` and `/v1/models/<model>` for harness model discovery", label `idea`, revisit with ACP model switching; reference design D10 Risks. Write its `DF-<n>` into the proposal's Out of Scope bullet and the D10 risk entry.

## Resume point (2026-12-19, machine restart; resolved: 7.6 finished in `7397c39a0`..`8429022c4`)

- A fresh `vibe` run for task 7.6 plus the live-test steps of 7.8 was stopped mid-work. Its uncommitted edits are in the working tree: `.github/workflows/harness-images.yaml`, `MODULE.bazel`, `deploy/images/mistral-vibe-harness/{BUILD.bazel,sitecustomize.py,acp_live.py,live_test.sh,mcp_stub.py}`, `deploy/images/fake-model-server/`, `deploy/images/trixie-python/`. Unverified; the `sitecustomize.py` change needs a look. `__pycache__/` is junk.
- Next: a fresh implementer continues 7.6 from the working tree, then section 8 (with the `zai-glm-5` spec/proposal fix) and 9.1, then review round 1.
- Open for the user: 1.8 (Studio key), 9.2, 9.3, the 7.8 push.
