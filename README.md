# Dark Factory

An agent sandbox orchestrator: coding agents work unsupervised in sandboxes whose every way out (Git, HTTP, MCP, model inference) runs through proxies that hold the credentials and enforce the rules. You define the boundary once instead of hovering over the agent. Kubernetes-native, small, compiled, single-tenant ([vision](product/vision.md)).

Status: **pre-MVP**. Core crates exist (control plane, agent runtime, gateway, Forgejo and GitHub plugins), but there are no releases and no production installations. Breaking changes are expected.

## What it does

You give Dark Factory a project (a Git repository, an issue tracker and a sandbox image). You then create tasks and assign them to agents. Agents work on them in isolated sandboxes and open draft pull requests in your forge. Features marked *planned* are designed but not built yet.

- **Tasks and chats**: create tasks and follow them with a live transcript and follow-up messages; chat with an agent per project; agents delegate subtasks with dependencies (an implementation task, then a review task that wakes when the first one ends).
- **Sandboxed runs**: every run gets its own Kubernetes pod. A Rust runtime inside runs Claude Code (or another [ACP](https://agentclientprotocol.com/) harness) and connects back to the control plane over gRPC with mTLS.
- **Git is the only durable state for code**: the agent clones, commits and pushes in its own workspace. The control plane opens the draft PR. Review stays in the forge.
- **Controlled egress**: per-run network policies and a gateway proxy with host allowlists and a live egress log. Agents ask for more access through approval requests. Git and model traffic also go through the gateway, which holds the credentials.
- **Human in the loop**: one inbox for agent questions and approval requests, audit entries, run history and token counts. *Planned*: cost views (including a "what if" API price for subscription use).
- **Integrations as WASI plugins**: issue trackers and forges (Forgejo, GitHub) run as sandboxed WebAssembly components.
- **Web UI**: server-rendered (maud, htmx, Alpine). Starting tasks, reading transcripts and answering questions work on a phone.

## Goals

- **Lean**: a compiled control plane and runtime. Running several instances must be cheap.
- **Kubernetes-native**: sandboxes are restricted pods with network policies; Kata Containers optional, VM sandboxes planned.
- **Single tenant by design**: one instance and one database per tenant. No SaaS ambition.
- **Subscription friendly**: use Claude subscriptions instead of API pricing. Other providers follow.
- **Safe by default**: the agent and everything it can influence is untrusted input.
- **Opinionated**: a small, clear scope instead of one that pleases everyone.

Not goals: reproducing code review in the UI, multi-tenancy, other container platforms.

## Security

Dark Factory runs untrusted agent code, so security is a design focus, not an add-on. The agent, the repository contents and everything the harness sends are treated as untrusted input.

There are no releases yet, so none of these controls has been audited.

- **Isolation**: each run gets its own sandbox (a plain pod, Kata Containers where available). Workspaces are managed inside the sandbox and are not copied back by the control plane. Git is the only durable state for code.
- **Network**: sandboxes get generated network policies. Outbound traffic goes through the gateway proxy, which allows only listed hosts and keeps a live egress log.
- **Identity**: agents connect to the control plane over mTLS. Humans sign in through OIDC. A full permission model with agent personas and roles is planned; today only a `board-member` role is checked.
- **Least privilege**: new network access needs an approval from a human. *Planned*: approvals for tool access, and a per-instance setting for which instance-management operations an agent may do.
- **Secrets**: credentials stay in memory or in files outside the persistent volume. They are never written under `/data` and never logged.
- **Traceability**: audit entries for approvals, pushes and egress decisions; cost reporting is planned.

See [`design/egress.md`](design/egress.md), [`design/agent-run.md`](design/agent-run.md) and the [ADRs](docs/adr/README.md) for details.

## Who it is for

- People who run their own Kubernetes cluster (the first target is a bare-metal Talos homelab with Cilium, Forgejo and Keycloak) and want a team of coding agents on their own infrastructure.
- Small teams or individuals who want to run many agent tasks in parallel and keep control over network access, credentials and cost.
- Contributors who want to work on a Rust, Kubernetes and WASI code base.

It is not a hosted service and not yet a product for people who need a stable, supported release.

## Architecture

| Component | Role |
|---|---|
| Control plane (`crates/dark-factory`, `df-*`) | Web UI, API, task coordination, sandbox provisioning, PostgreSQL storage |
| Agent runtime (`crates/factory-agent`) | Runs inside each sandbox, drives the harness over ACP, talks to the control plane |
| Gateway (`crates/df-gateway`) | Separate Deployment for the egress proxy, Git proxy, inference endpoint and MCP endpoint |
| Plugins (`plugins/`) | WASI components for forges and issue trackers: Forgejo, GitHub |

Crates and their boundaries: [`docs/architecture.md`](docs/architecture.md).

## Getting started

Read [`docs/development.md`](docs/development.md) for the local setup (Rust toolchain, PostgreSQL and Dex through `just db`, `just serve-local`). The build uses Cargo (`cargo build --workspace`) and Bazel.

## License

Dark Factory is licensed under the [GNU Affero General Public License v3.0 only](LICENSE) (`AGPL-3.0-only`). Two parts are licensed under the [Apache License 2.0](contract/LICENSE) (`Apache-2.0`), so that third parties can write plugins and clients without AGPL duties:

| Path | License |
|---|---|
| `contract/` (WIT, protobuf and MCP tool contracts) | `Apache-2.0` ([`contract/LICENSE`](contract/LICENSE)) |
| `plugins/forge-common/` (shared crate of the forge and secret store plugins) | `Apache-2.0` ([`plugins/forge-common/LICENSE`](plugins/forge-common/LICENSE)) |
| everything else | `AGPL-3.0-only` ([`LICENSE`](LICENSE)) |

Third-party files vendored below `contract/` (`wit/*/deps/`) keep the license of their origin. The reasons are in [ADR-0084](docs/adr/0084-agpl-for-the-application-apache-for-contracts-and-plugin-sdk.md).

## Documentation

| Path | Content |
|---|---|
| [`product/vision.md`](product/vision.md) | Why Dark Factory exists, non-goals |
| [`product/GLOSSARY.md`](product/GLOSSARY.md) | Domain terms |
| [`product/agent-playbook.md`](product/agent-playbook.md) | How agents are expected to work |
| [`docs/architecture.md`](docs/architecture.md) | Crates, plugins and their boundaries |
| [`design/tech-stack.md`](design/tech-stack.md) | The tech stack in one place |
| [`docs/adr/`](docs/adr/README.md) | Architecture Decision Records |
| [`design/`](design/) | Deep dives: [`agent-run.md`](design/agent-run.md), [`egress.md`](design/egress.md), [`deployment.md`](design/deployment.md) |
| [`contract/`](contract/README.md) | Protobuf, WIT and tool contracts |
| [`openspec/`](openspec/README.md) | Specs and implementation changes |
| [`docs/`](docs/development.md) | Development, logging, telemetry and operations guides |
| [`AGENTS.md`](AGENTS.md) | Rules for coding agents and contributors |
