# Architecture: crates and boundaries

The workspace: which crate owns what and which crate may depend on which. Reviewers check changes against it (Standards axis). The column "Status" is `current` for what is built, `spike` for a prototype kept as a starting point; a change that plans a crate marks it **target** with the change's name until it is built. A change that adds a workspace dependency edge or moves ownership updates this file in the same change.

## Dependency graph

Arrows point from a crate to its dependencies. Test-only crates (`df-test-postgres`, `df-e2e`, `fake-acp-agent`) and `tools/xtask` are left out.

```mermaid
flowchart TD
    bin[dark-factory<br/>binary, composition root]
    web[df-web]
    orch[df-orchestrator]
    chan[df-agent-channel<br/>agent port]
    gwc[df-gateway-control]
    minion[df-minion]
    gw[df-gateway<br/>data plane]
    k8s[df-k8s]
    plug[df-plugins]
    db[df-db]
    proto[df-proto]
    core[df-core]
    tls[df-tls]
    tel[df-telemetry]
    sbx[df-sandbox-contract]
    art[df-artifact-types]
    agent[factory-agent<br/>sandbox runtime]
    recv[df-webhook-receiver<br/>target: edge webhook receiver]

    bin --> web & orch & chan & gwc & gw & k8s & plug & tel & tls & db & core & proto & minion
    web --> db & core & proto & sbx & minion
    orch --> db & core & proto
    chan --> orch & db & core & proto & tls & sbx
    gwc --> gw & db & core & proto & minion
    minion --> db & core
    gw --> core & proto & tls & tel & sbx
    k8s --> core & tel & sbx
    plug --> core
    db --> core & proto & sbx
    core --> art & sbx
    agent --> proto & sbx & art & tel
    recv --> proto & tls & tel
    orch -.->|target: receiver client| tls
```

## Crates

| Crate | Owns | May depend on (workspace) | Status |
|---|---|---|---|
| `dark-factory` | The binary and its subcommands; config loading; wiring of adapters (composition root), including the one set of `OutboundClients` (from `gateway.blockedCidrs`) used by the OAuth requests of MCP servers (the lifecycle event deliveries keep their own clients with the built-in ranges), and building the secret stores (`secret_store`: Kubernetes store plus plugins under their schemes) and the one `CredentialTokens` that combines the implementations by credential kind (`credential_tokens`), shared by the forge router and the policy service | any crate | current |
| `df-core` | Domain types and rules: IDs, task and run state machines (`task_transition`, `run_transition`), routing (`credential_fits`: where a credential kind may go), the start of a connect of an `oauth` credential (`oauth_connect`: the authorization URL, `state` and PKCE in `start`, `PendingConnect`, `ConnectError`), the discovery and registration types of MCP server OAuth (`oauth_connect`: `DiscoverRequest`, `Discovered`, `DiscoveryFailure`, `SecretAuth`, `FirstTokenRequest`), the public-address rule and the ranges every outbound request of the control plane and the gateway refuses (`public_address::BlockedRanges`, with the configured `gateway.blockedCidrs`; `mcp::canonical_url`, `canonical_of`), the Forgejo OAuth client values (`forge::forgejo_oauth_client`), webhook rules, the trait seams (`SandboxProvider`, `ForgeClient`, `SecretStore` with its four operations `get`, `create_if_absent`, `replace` and `delete` on a `SecretRef`, defined in `secret_ref`, and `CredentialTokens`: the token a credential of any `CredentialKind` acts with, with its `reject`; `renewal` holds the renewal margin and `stop` the stop-flag wait), the routing of references by scheme over several stores (`secret_router`), the read cache (`secret_cache`), `SecretStores` and the default secret store for generated secrets (`secret_stores`, including `DefaultSecretStore::data_key`: the data keys of OAuth grants), the sealed values of the database (`sealed`: XChaCha20-Poly1305 and AES-256-GCM with the place bound as associated data; `CredentialKind::OAuth` has no secret reference), configuration types (`config`, including `secretStore` and `dataKey`), the persona signing key and SSH signatures (`signing_key`, on the third-party crate `ssh-key`, shared by the signing service and the gateway's `df:signature` check), the secret rules and their masking (`secrets`: the vendored `rules/secrets.yml` with `NOTICE`, `SecretRules::scan` and `mask_text`, used by the gateway's push checks and by the memory and history tools) | `df-artifact-types`, `df-sandbox-contract` | current |
| `df-db` | The schema, migrations and every SQL query; sole user of `sqlx` queries. Also the lifecycle of a persona's signing key (`persona_keys`: Secret and columns change together under a row lock, through the `SecretStore` seam of `df-core`), OAuth clients and grants (`oauth_clients`, `oauth_grants`: encrypted columns, the upsert that keeps the grant ID, the sweep query) and their data keys (`data_keys`: read and created through `DefaultSecretStore`, the start-up check and discard), the "authorization needed" mark of `oauth` credential references (`catalog`), the storage of a finished connect (`catalog::store_connected`: grant, account, cleared mark and audit entry in one transaction under the client's row lock), the MCP server's own OAuth credential reference with its client and, for client credentials, the first grant, written in the transaction of the server save (`mcp_servers::save_oauth_mcp_server` with `catalog::mcp_oauth`; `mcp_servers.owns_credential`, `mcp_servers::owner_of`; deleting or switching the server deletes the reference), the delete of an unused credential reference (`catalog::delete_credential_ref`), the connection state of the servers (`mcp_servers::connection_states`), the project save with its fit check of the forge credential under the credential's share lock (`catalog::save_project_checked`) and `board_alerts` (the open alerts every page shows), the full-text index of tasks and transcript messages (`history_search`), and agent memory (`memories`: memories with their change records, the per-memory, per-scope and per-run locks, undo by change records, the memory block stored per run in `run_memory_context`) and the session state of tasks with a read-only workspace (`task_session_states`). The `test-util` feature makes `task_events::set_status_for_test` public for the tests of other crates | `df-core`, `df-proto`, `df-sandbox-contract` | current |
| `df-proto` | Generated protobuf/gRPC wire types | none | current |
| `df-web` | Web UI and its HTTP handlers; data access through `df-db`. `oauth_connect`: the routes and checks of connecting an `oauth` credential (state in the board member's session, one callback `/oauth/callback/{id}` per credential reference, ADR-0069 and ADR-0071) behind the `OAuthConnector` trait (exchange, account step, discovery, registration and the first client credentials token; its storage is `df-db`'s, called directly) that `dark-factory` implements over `df-orchestrator`, `df-db` and `df-plugins`; the OAuth fields of the MCP server form (`config_pages::mcp_servers::oauth`); the board alert comes from `df-db::board_alerts`; the 🪄 buttons call the minion through `df-minion` | `df-core`, `df-db`, `df-minion`, `df-proto`, `df-sandbox-contract` | current |
| `df-agent-channel` | The agent port: mTLS gRPC server, agent sessions (persistence, acks, prompts), the `Assign` message with the continuation summary and the stored session state of a read-only workspace, factory tools (including `search_history` and the memory tools `remember`, `recall`, `forget`, whose arguments are masked before the call is stored), the commit signing service (`signing`, behind the `Signer` trait), run metrics (`ChannelContext` wraps `OrchestratorContext`; `test-util` feature: test server and runtime client) | `df-orchestrator`, `df-db`, `df-core`, `df-proto`, `df-tls`, `df-sandbox-contract` | current |
| `df-orchestrator` | Control-plane orchestration: scheduler (including the creation of a base task's branch at every start of a task with a base task), run lifecycle (`finish_run`, teardown), run context loading, PR lifecycle, issue creation for approved `create-issue` requests (`issue.create` outbox job), webhook application, volume retention, OAuth grants in use (`oauth`: `oauth::connect`, the code exchange of a connect; `CredentialTokens` for `oauth` credentials, refresh under the row lock, the leader's `RefreshSweep`, the `reqwest` token endpoint; `oauth::discovery` and `oauth::registration`: the discovery of an MCP server's protected resource and authorization server and the client registration), the generic outbound HTTP clients for what users or remote metadata name (`outbound`: `OutboundClients` with a checked and an unchecked client, the resolver `PublicOnly` and the literal check, on `df_core::public_address::BlockedRanges`) (`OrchestratorContext`; `test-util` feature: `testing::Env`) | `df-db`, `df-core`, `df-proto` (transcript payloads, rule 3) | current |
| `df-gateway` | Egress data plane: proxy, git proxy (the push checks' blob matcher over the secret rules of `df-core`), inference proxy, `Inference.Complete` (the control plane's model calls, with the request builders and output readers of the three wire APIs), MCP endpoint and client, policy watch, log tail, the gateway link (`test-util` feature: `link::PlainConnector`); no database | `df-core`, `df-proto`, `df-tls`, `df-telemetry`, `df-sandbox-contract` | current |
| `df-gateway-control` | The control plane's side of the gateway links: policy service, git/usage/MCP-call/denial records, inference routes, the minion route, MCP servers in the snapshot, log relay, and the client of `Inference.Complete` (`GatewayModelCall`, the `ModelCall` of `df-minion`). The forge tokens of the snapshot come from the `CredentialTokens` seam of `df-core` | `df-gateway` (link and flow API, peer check, wire conversions), `df-minion` (the `ModelCall` trait), `df-db`, `df-core`, `df-proto`; `df-plugins` and `df-orchestrator` (`test-util`) in dev-dependencies (the snapshot test with the real token implementation; the two-replica rejection test) | current |
| `df-minion` | The factory minion (ADR-0064): the job kinds with their prompts, the framing of untrusted input, the input caps, the sanitizing of the output, the `Minion` service and the outbox handlers of `minion.task_title` and `minion.persona_description`. It knows no wire API, provider or header: it calls the gateway through the `ModelCall` trait, which `df-gateway-control` implements over `Inference.Complete`. The `test-util` feature has `FakeModelCall` | `df-core`, `df-db` | current |
| `df-k8s` | The Kubernetes adapter: sandbox provider, secret store (scheme `k8s`), leader-election lease, `NetworkPolicy` reconciliation, startup RBAC checks | `df-core`, `df-telemetry`, `df-sandbox-contract` | current |
| `df-plugins` | WASM plugin host for forge plugins (`ForgeRouter::whoami_with`: the account a not yet stored token acts as) and for secret store plugins (`PluginSecretStore`: one scheme, login settings read per call, policy without credential, retries on `unavailable`). The forge client gets its tokens from the `CredentialTokens` seam of `df-core`; `HostCredentialTokens` (`auth`) implements it for the kinds `token` and `github-app` (JWT, installation token mint over `reqwest`, in-memory cache). `test-util` feature: `Clock`, `Sleeper` and `HostCredentialTokens::with_clock`, for tests that move time | `df-core` | current |
| `df-tls` | TLS and mTLS: certificate reload, mTLS listener, peer identity from client certificates, test PKI (`test-util`) | none | current |
| `df-telemetry` | Logging setup (`LogFormat`, `RUST_LOG`) shared by the binaries; features `clap` (`ValueEnum`), `http` (request span middleware), `otel` (OpenTelemetry; control plane and gateway only), `test-util` (log capture, metric probe) | none | current |
| `df-sandbox-contract` | The filesystem contract between control plane and sandbox: sandbox paths, hidden-path globs, the path rules of skill delivery (`skill_paths`, checked by a `df-core` test for every harness profile and again by the runtime), the session state limit and the rule for its directories (`session_state`, checked the same way), `LandlockMode` | none | current |
| `df-artifact-types` | Artifact type definitions shared by control plane and runtime | none | current |
| `factory-agent` | The sandbox runtime: runs the harness over ACP, talks to the agent port; packs and restores the harness session files of a read-only workspace (`session_state`, on `tar`, `zstd` for compression and the pure Rust `ruzstd` for decoding the agent-controlled archive) | `df-proto`, `df-sandbox-contract`, `df-artifact-types`, `df-telemetry` | current |
| `df-harness` | Native ACP harness spike (`native-harness-spike`), the starting point of `df-native` (ADR-0045, change `full-harness-mode`) | none | spike |
| `plugins/forgejo`, `plugins/github` | Forge plugins (WASM components, crates `forgejo-plugin`, `github-plugin`) for Forgejo and GitHub: issues, pull requests, webhooks, CI reads; specs `forgejo-integration`, `github-integration`; setup in each plugin's `README.md` | `forge-common` only | current |
| `plugins/forge-common` | Code shared by the forge plugins and the secret store plugins (`openbao`, `test-secret-store`): title prefixes, timestamps, warning log, the blocking `wasi:http` transport; no WIT bindings | none | current |
| `plugins/test-probe` | Misbehaving test plugin for the plugin host tests (`crates/df-plugins/tests`) | none | current |
| `plugins/openbao` | Secret store plugin (WASM component, crate `openbao-plugin`, world `secret-store` of `contract/wit/secret-store`) for OpenBao KV version 2; setup in its `README.md` | `forge-common` only | current |
| `plugins/test-secret-store` | Test secret store plugin that behaves as the reference asks, for the host tests (`crates/df-plugins/tests`, `crates/dark-factory`) | `forge-common` only | current |
| `df-webhook-receiver` | Optional edge component: public `POST /webhooks/{plugin}`, edge signature check, spool directory, gRPC link the control plane leader dials (JWT ES384), metrics; binary and library, no database, no WASM; change `webhook-receiver`, ADR-0073 | `df-proto`, `df-tls`, `df-telemetry` | **target** (`webhook-receiver`) |
| `df-test-postgres` | PostgreSQL test containers for database tests (dev-dependency only) | none | current |
| `fake-acp-agent` | Scripted ACP agent for tests (dev-dependency only) | none | current |
| `df-e2e` | End-to-end suite (Playwright) and the demo seed for `just e2e-local`; cargo only, no Bazel targets; may run SQL (rule 2) | `df-core`, `df-db`, `df-proto` | current |

## Rules

1. **Dependency direction.** A crate depends only on the crates listed for it above. This covers normal dependencies; dev-dependencies may add the test crates (`df-test-postgres`, `fake-acp-agent`) and the `test-util` features of crates already listed, and `df-telemetry` with `test-util` (log capture, metric probe) and `df-tls` with `test-util` (test PKI) in any crate. `df-web` has the external dev-dependency `flate2`, for the test that gzip-compresses the editor bundle (level 9) to check its size. Domain (`df-core`) and wire types (`df-proto`) never depend on adapters, storage or binaries. Only `dark-factory` depends on `df-k8s`.
2. **Database access only via `df-db`.** Other crates call `df-db` functions and never run `sqlx` queries; they may pass `PgPool`/`Transaction` through. Exceptions: `df-test-postgres` at crate level, `df-e2e` per module (`db.rs`, `seed/memories.rs`, `seed/demo/write.rs`; `disallowed-macros` at crate level, which clippy does not apply per module), a runtime query in `df-db` with the per-function opt-out of `AGENTS.md`, "Database access"; module level `df-web/src/auth/store.rs` (`web_sessions`); test code, including `test-util` fixture modules. Enforced by clippy (`disallowed-methods`, `disallowed-macros`, `disallowed-types` in `clippy.toml`).
3. **Wire types at the edges.** `df-proto` types are used by the gRPC edges (`df-agent-channel`, `df-gateway`, `df-gateway-control`, `factory-agent`, `dark-factory`) and as the stored or rendered payload format (`df-db`, `df-web`, `df-orchestrator`) where a decision says so: transcript events as canonical protobuf JSON (ADR-0017, `transcript-storage`) and egress flow events. Domain rules take `df-core` types, not wire types.
4. **Infrastructure in infrastructure crates.** TLS, telemetry and the sandbox contract live in their own crates. A crate never depends on another domain or adapter crate only to reuse its infrastructure.
5. **The sandbox runtime stays small.** `factory-agent` depends on no control-plane crate (`df-core`, `df-db`, `df-agent-channel`, …); everything it shares with the control plane is in `df-proto`, `df-sandbox-contract` or `df-artifact-types`. It may also use the infrastructure crate `df-telemetry`.
6. **Traits where consumed.** A trait seam with several consuming crates lives in `df-core::seams`; otherwise it is declared in the crate that consumes it (CODING_STANDARDS.md, "Traits over closures").
7. **Configuration.** Config types live in `df-core::config`, the binary loads them. Not a separate crate: domain modules (`routing`, `artifacts`, `lifecycle`) and the config types depend on each other.

## When this changes

- A second sandbox backend (backlog: cloud VM sandboxes) splits `df-k8s` along the `SandboxProvider` seam: provisioning per backend, secrets and the lease stay with the platform the control plane runs on.
- A new crate gets a row in the table and its edges in the graph, in the change that adds it.
