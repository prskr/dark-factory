# Vision

Dark Factory is an **agent sandbox orchestrator**. It gives coding agents environments in which they can work unsupervised, so that the humans don't have to worry about permissions, credentials or blast radius. Instead of watching an agent's every step, a human defines the boundary once and lets the agent run freely inside it.

## The boundary

- **Sandbox:** every run gets its own sandbox: a restricted pod with its own workspace volume and a generated network policy. Git is the only durable state for code (ADR-0009).
- **Proxies hold the keys:** all traffic leaving the sandbox goes through the gateway (ADR-0029), and the sandbox itself holds no long-lived credential (ADR-0010). The gateway's parts:
  - **HTTP proxy:** host allowlists and deny rules, plus a live egress log.
  - **Git proxy:** pushes only to the task's refs, push checks, secret scanning, and signature checks.
  - **Inference endpoint:** model access through the gateway, with usage measured there (ADR-0050).
  - **MCP endpoint:** third-party tools with credentials injected by the gateway (ADR-0032).
- **Escalation through approvals:** when an agent needs more access, it asks. A human approves or denies the request in one inbox, and every decision is audited (ADR-0038).
- **Optional stronger isolation:** Kata Containers today. Cloud VM sandboxes later (DF-69, `design/cloud-vm-sandboxes.md`), behind the `SandboxProvider` seam (ADR-0030).

## Where it is going

The boundary gets finer-grained. A full permission model (DF-29) controls exactly which tools an agent may use, including the harness's built-in tools, and which calls are allowed, which need an approval and which are denied outright. The same model extends to MCP tools: tool review, filters and per-persona grants (DF-28).

## Around the boundary

Personas, tasks, chats, delegation and draft pull requests are how work reaches the sandboxes. The original inspiration was Paperclip's "agents as employees". Dark Factory is a separate, opinionated implementation:

- **Lean:** the control plane and the in-sandbox runtime are compiled Rust. One instance (control plane plus PostgreSQL) per tenant, cheap enough to run several in a homelab.
- **Single tenant by design** (ADR-0013).
- **Subscription friendly:** Claude Code runs on Claude subscriptions instead of API pricing.
- **Review stays in the forge** (ADR-0036).

## Target environment

- **Platform:** the control plane runs on Kubernetes. Sandboxes are Kubernetes Pods, with VMs planned as a second provider.
- **Cluster prerequisites:** cert-manager with csi-driver, a CNI that enforces `NetworkPolicy` (Cilium is supported, not required), and an OIDC provider.
- **First target:** the author's homelab (Talos, Cilium, Longhorn, Harbor, Forgejo, Keycloak, Kata Containers).
- **Priorities:** the sandbox runtime's memory footprint matters. Raw performance and cold-start time do not (ADR-0022): throughput comes from many concurrent tasks.

## Non-goals

- Code review in the UI: line comments, threads and approvals stay in the forge.
- Multi-tenancy, or a hosted service.
- Pleasing everyone: a small, clear scope over broad configurability.

## Where the rest lives

| What | Where |
|---|---|
| Built behaviour | `openspec/specs/<capability>/spec.md` |
| Decisions | [`docs/adr/`](../docs/adr/README.md) |
| Domain terms | [`GLOSSARY.md`](GLOSSARY.md) |
| How agents work in Dark Factory | [`agent-playbook.md`](agent-playbook.md) |
| Crates and boundaries | [`docs/architecture.md`](../docs/architecture.md) |
| Planned work | Kaneo project "Dark Factory" (`DF-<n>`), skill `backlog` |
