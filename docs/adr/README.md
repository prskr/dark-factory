# Architecture Decision Records

One file per decision, numbered in order. ADR-0001 to ADR-0026 correspond to D1–D26 of the original decisions log. New decisions copy [`template.md`](template.md) and take the next number; a decision is never edited into its opposite — it's superseded by a new ADR. An ADR may have a companion `NNNN-<slug>-results.md` with measurements; it is not listed in the index.

| ADR | Title | Status |
|---|---|---|
| [ADR-0001](0001-rust-for-control-plane-and-runtime.md) | Rust for the control plane and the agent runtime | Accepted |
| [ADR-0002](0002-wasi-plugins-wasmtime-component-model.md) | WASI plugins with Wasmtime, the Component Model and wasi:http | Accepted |
| [ADR-0003](0003-control-plane-stack.md) | Control plane stack | Accepted |
| [ADR-0004](0004-server-rendered-ui-maud-htmx-alpine.md) | Server-rendered UI with maud, htmx 4 and Alpine | Accepted (amended by ADR-0047 and ADR-0088) |
| [ADR-0005](0005-agent-runtime-stack.md) | Agent runtime stack | Accepted |
| [ADR-0006](0006-agent-dial-back-grpc-mtls.md) | Agent runtime dials back over gRPC with mandatory mTLS | Accepted |
| [ADR-0007](0007-custom-protobuf-agent-protocol.md) | Custom protobuf protocol between runtime and control plane | Accepted (amended by ADR-0027 and ADR-0029) |
| [ADR-0008](0008-configuration-split-provisioning-protocol.md) | Configuration split between provisioning and protocol | Accepted |
| [ADR-0009](0009-agent-managed-workspaces-git-durable.md) | Agent-managed workspaces with Git as the only durable state | Accepted |
| [ADR-0010](0010-credentials-in-the-sandbox.md) | Credentials in the sandbox | Accepted (amended by ADR-0050) |
| [ADR-0011](0011-authentication-authorization-personas.md) | Authentication, authorization and agent personas | Accepted (amended on 2026-11-26: `project:context:write` dropped) |
| [ADR-0012](0012-postgresql-and-blob-store.md) | PostgreSQL plus a blob store abstraction | Accepted (amended by ADR-0079) |
| [ADR-0013](0013-single-tenant-instances.md) | Single-tenant instances | Accepted |
| [ADR-0014](0014-tasks-authoritative-issues-linked.md) | Tasks are authoritative; issues are linked | Accepted |
| [ADR-0015](0015-webhook-filtering-and-routing.md) | Inbound events: plugins normalize, the control plane filters and routes | Accepted (amended by ADR-0051) |
| [ADR-0016](0016-runs-and-triggers.md) | Runs and triggers | Accepted (amended by ADR-0034, ADR-0043 and ADR-0052) |
| [ADR-0017](0017-transcript-schema-and-versioning.md) | Own transcript schema and protocol versioning | Accepted |
| [ADR-0018](0018-plugin-packaging-versioning-config.md) | Plugin packaging, versioning and configuration | Accepted (amended by ADR-0028) |
| [ADR-0019](0019-identifiers.md) | Identifiers | Accepted |
| [ADR-0020](0020-configuration-in-database.md) | Configuration lives in the database | Accepted (amended by ADR-0039 and ADR-0065) |
| [ADR-0021](0021-usage-and-cost-data.md) | Usage and cost data | Accepted (amended by ADR-0050) |
| [ADR-0022](0022-project-images-runtime-volume-no-warm-pools.md) | Per-project sandbox images, runtime via image volume, no warm pools | Accepted |
| [ADR-0023](0023-kata-isolation-no-nested-containers.md) | Kata isolation, no nested containers | Accepted |
| [ADR-0024](0024-build-tooling-and-dev-loop.md) | Build tooling and development loop | Accepted |
| [ADR-0025](0025-pr-and-branch-handling.md) | Pull request and branch handling | Accepted (amended by ADR-0033 and on 2026-11-03: existing branches, attached PRs, stored branch) |
| [ADR-0026](0026-chats-dependencies-project-context.md) | Chats per persona and project, task dependencies, project context | Accepted (planned for iteration 3, amended by ADR-0041, ADR-0043, ADR-0052, ADR-0053 and on 2026-11-03: project context; project context rejected on 2026-11-26) |
| [ADR-0027](0027-agent-protocol-delivery-and-typed-tool-calls.md) | Agent protocol delivery semantics and typed tool calls | Accepted |
| [ADR-0028](0028-integrations-wit-capability-interfaces.md) | Integration plugins as capability interfaces | Accepted |
| [ADR-0029](0029-egress-gateway-and-generated-network-policies.md) | Egress gateway and generated network policies | Accepted |
| [ADR-0030](0030-kubernetes-only-with-sandbox-provider-seam.md) | Kubernetes only, with a sandbox provider seam and scoped RBAC | Accepted |
| [ADR-0031](0031-helm-chart-deployment-packaging.md) | Helm chart as deployment packaging | Accepted |
| [ADR-0032](0032-upstream-mcp-through-gateway-with-tool-catalog.md) | Third-party MCP servers through the gateway, with tool catalog filtering | Accepted |
| [ADR-0033](0033-branch-rewrites-fan-out-and-merge-triggers.md) | Branch rewrites, fan-out across branches and merge triggers | Accepted (amended by ADR-0052 and on 2026-11-03: two policy values, forge reads as plugin capabilities) |
| [ADR-0034](0034-task-hierarchy-subtask-branches-and-merging.md) | Task hierarchy, subtask branches and merging | Accepted (planned for iteration 3, amended by ADR-0041, ADR-0043 and changes `subtask-closing-and-deadlocks` and `cancel-subtask-tool`, revised 2026-11-02) |
| [ADR-0035](0035-ui-form-factors-phone-for-core-flows.md) | UI form factors: one responsive web UI, phone for core flows | Accepted |
| [ADR-0036](0036-code-review-stays-in-the-forge.md) | Code review stays in the forge | Accepted |
| [ADR-0037](0037-tailwind-css-standalone-binary.md) | Tailwind CSS via its standalone binary | Accepted |
| [ADR-0038](0038-agent-questions-and-approval-requests.md) | Agent questions and typed approval requests | Accepted (planned for iteration 2, amended by ADR-0039, ADR-0043 and change `question-kinds`) |
| [ADR-0039](0039-repository-configuration-activated-by-approval.md) | Repository configuration file, activated by approval | Accepted (not built yet, DF-32; amended by change `sidecar-services`) |
| [ADR-0040](0040-agent-memory-built-in-on-postgresql.md) | Agent memory built in, on PostgreSQL, explicit memories first | Accepted (planned for iteration 6; amended on 2026-11-26: project skills replace the project context) |
| [ADR-0041](0041-tasks-based-on-another-tasks-branch.md) | Tasks based on another task's branch | Accepted (planned for iteration 3, amended by ADR-0052 and change `subtask-closing-and-deadlocks`) |
| [ADR-0042](0042-live-views-resume-only-from-an-authoritative-sequence.md) | Live views resume only from an authoritative sequence | Accepted |
| [ADR-0043](0043-delegation-chain-chats-as-tasks.md) | Delegation chain, chats as tasks and waiting on subtasks | Accepted (planned for iteration 3, amended by ADR-0052, ADR-0053 and changes `question-kinds`, `project-links-delegation`, `wake-parent-on-stopped-subtask` and `cancel-subtask-tool`) |
| [ADR-0044](0044-task-artifacts-and-cross-task-reading.md) | Task artifacts and cross-task reading | Accepted (planned for iteration 3; amended by ADR-0048, on 2026-11-03 and by change `project-links-delegation`) |
| [ADR-0045](0045-full-harness-mode-as-separate-acp-binary.md) | Full-harness mode as a separate ACP binary | Proposed (spike `native-harness-spike`) |
| [ADR-0046](0046-forge-activity-in-the-transcript.md) | Forge activity in the transcript | Accepted |
| [ADR-0047](0047-markdown-rendering-syntect-classes-mermaid-sandbox.md) | Markdown rendering with class-based syntect themes and sandboxed Mermaid | Accepted (amended on 2026-11-05 and 2026-12-27, by ADR-0088) |
| [ADR-0048](0048-image-artifacts.md) | Image artifacts | Accepted (planned for iteration 3; amended on 2026-11-03) |
| [ADR-0049](0049-lifecycle-events-outbox-and-ed25519-signatures.md) | Lifecycle events via a PostgreSQL outbox, signed with Ed25519 | Accepted |
| [ADR-0050](0050-model-traffic-and-usage-only-through-the-gateway.md) | Model traffic and usage only through the gateway | Accepted (planned for iteration 3) |
| [ADR-0051](0051-webhook-wake-rules.md) | Webhook wake rules | Accepted (planned for iteration 3) |
| [ADR-0052](0052-dependencies-gate-the-first-start.md) | Dependencies gate the first start, later rounds go through the parent | Accepted (planned for iteration 3, amended by change `subtask-closing-and-deadlocks`) |
| [ADR-0053](0053-parallel-chats-topics-and-archiving.md) | Parallel chats, topics and archiving | Accepted (planned for iteration 3) |
| [ADR-0054](0054-filesystem-isolation-in-the-sandbox.md) | Filesystem isolation in the sandbox | Accepted (planned for iteration 3) |
| [ADR-0055](0055-task-transitions-through-one-transition-function.md) | Task transitions through one transition function | Accepted (planned for iteration 3, amended by change `subtask-closing-and-deadlocks`) |
| [ADR-0056](0056-control-plane-generates-missing-instance-secrets.md) | The control plane generates missing instance secrets | Accepted (amended by ADR-0065) |
| [ADR-0057](0057-factory-activity-in-the-transcript.md) | Factory activity in the transcript | Accepted |
| [ADR-0058](0058-hermetic-c-toolchain.md) | Hermetic C toolchain for Linux exec tools and remote execution | Accepted |
| [ADR-0059](0059-repository-file-reads-through-the-forge-plugin.md) | Repository file reads through the forge plugin | Accepted |
| [ADR-0060](0060-project-image-builds.md) | Project image builds | Accepted (amended by ADR-0076) |
| [ADR-0061](0061-run-transitions-through-one-transition-function.md) | Run transitions through one transition function | Accepted |
| [ADR-0062](0062-persona-identity.md) | Persona identity with a shared forge bot account | Accepted |
| [ADR-0063](0063-generated-per-persona-signing-keys.md) | Generated per-persona signing keys | Accepted |
| [ADR-0064](0064-model-calls-of-the-control-plane-go-through-the-gateway.md) | Model calls of the control plane go through the gateway | Accepted |
| [ADR-0065](0065-secret-references-are-opaque-strings.md) | Secret references are opaque strings | Accepted (amended by ADR-0067) |
| [ADR-0066](0066-oauth-grants-encrypted-in-the-database.md) | OAuth grants encrypted in the database | Accepted |
| [ADR-0067](0067-secret-store-plugins-routed-by-scheme.md) | Secret store plugins, routed by scheme | Accepted |
| [ADR-0068](0068-forge-credentials-can-mint-short-lived-tokens.md) | Forge credentials can mint short-lived tokens | Accepted |
| [ADR-0069](0069-one-oauth-callback-state-in-the-session.md) | One OAuth callback, state in the board member's session | Accepted (change `forgejo-oauth-app`; amended by ADR-0071) |
| [ADR-0070](0070-mcp-servers-authorize-the-factory-not-a-user.md) | MCP servers authorize the factory, not a user | Proposed (change `mcp-oauth-servers`) |
| [ADR-0071](0071-one-oauth-callback-per-credential-reference.md) | One OAuth callback per credential reference | Proposed (change `mcp-oauth-server-form`) |
| [ADR-0072](0072-health-probes-on-a-private-http-port.md) | Health probes on a private HTTP port | Accepted (change `private-health-port`) |
| [ADR-0073](0073-scope-prefixed-commits-with-type-and-breaking-trailers.md) | Scope-prefixed commits with type and breaking trailers | Accepted (change `scope-prefixed-commits`) |
| [ADR-0074](0074-edge-webhook-receiver.md) | Edge webhook receiver | Proposed (change `webhook-receiver`) |
| [ADR-0075](0075-project-links-give-runs-read-only-clones.md) | Project links give runs read-only clones, protected at the Git proxy | Proposed (change `project-links-read-only-repos`) |
| [ADR-0076](0076-control-plane-deletes-replaced-project-images.md) | The control plane deletes replaced project images with the push Secret | Accepted |
| [ADR-0078](0078-jobs-owned-by-the-runtime-end-in-a-message.md) | Jobs are owned by the runtime and end in a message | Accepted (change `run-job-tool`) |
| [ADR-0079](0079-the-transcript-stores-items-chunks-are-only-live.md) | The transcript stores items; chunks are only live | Accepted |
| [ADR-0082](0082-project-hooks-run-as-the-harness-and-are-board-settings.md) | Project hooks run as the harness and are board settings | Proposed (change `project-hooks`) |
| [ADR-0083](0083-harness-images-bring-their-own-c-runtime.md) | Harness images bring their own C runtime | Accepted (change `mistral-vibe-harness`) |
| [ADR-0084](0084-agpl-for-the-application-apache-for-contracts-and-plugin-sdk.md) | AGPL-3.0 for the application, Apache-2.0 for the contracts and the plugin SDK | Accepted |
| [ADR-0085](0085-context-usage-comes-from-the-harness-usage-stays-gateway-only.md) | Context usage comes from the harness, usage stays gateway-only | Proposed (change `acp-context-usage-bar`) |
| [ADR-0088](0088-highlighting-with-arborium.md) | Highlighting with arborium | Accepted (change `arborium-highlighting`) |
| [ADR-0089](0089-message-images-are-content-addressed.md) | Message images are content-addressed and sent to the model unmodified | Proposed (change `message-images`) |
