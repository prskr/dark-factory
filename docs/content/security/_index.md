---
title: Security
weight: 9
---

Dark Factory runs code that an AI agent writes and executes. The design assumes that the agent, the
repository contents and everything the agent produces are untrusted, and puts the protection at the
boundary of the sandbox instead of inside it.

## What is trusted

| Trusted | Untrusted |
| --- | --- |
| The control plane, the gateway, the `migrate` job | The harness and every process it starts |
| PostgreSQL, the Kubernetes API, cert-manager | The repository contents, including `.git`, hooks and configuration files |
| The humans with the `board-member` role | Everything on the task volume at the start of a run |
| The forge, the model provider (as services, not their content) | Tool output, web content and anything an agent sends to the control plane |

## Principles

- **The sandbox is the blast radius.** Inside its pod the agent may do anything. Protection covers
  what crosses the boundary: network traffic, Git pushes, messages to the control plane.
- **No long-lived credentials in the sandbox.** The forge credential never enters it: the
  [Git proxy](git-proxy.md) adds it on the way out, and the control plane calls the forge API itself.
  The model credential stays in the gateway too: the harness gets a placeholder key and the
  [inference endpoint](inference-endpoint.md) adds the real one. A sandbox holds no secret. The
  same holds for the persona's signing key: the agent's commits are signed by the control plane at
  commit time, and the [Git proxy](git-proxy.md) rejects a commit without that signature. The
  credentials of third-party MCP servers stay in the gateway as well: the
  [MCP endpoint](mcp-endpoint.md) adds them, and replaces them in anything an upstream sends back.
- **A secret store plugin is trusted.** Whoever installs one trusts it with every secret stored
  through it and with its own login credential: it can read, change and leak them, because it has
  network access to its backend. The host limits it to the hosts configured for it and sends it only
  references of its own scheme ([Secret stores](../operations/secret-stores.md#trust)).
- **OAuth grants are encrypted in the database.** Access and refresh tokens Dark Factory obtains
  are stored with XChaCha20-Poly1305 or AES-256-GCM, bound to their row; the data key is in the
  default secret store, not in the database. This protects against readers of the database and its
  backups, not against someone who can write to it (for example change a client's token endpoint):
  write access to the database is control of the instance. The control plane's Role may delete
  Secrets in the instance namespace, to discard a lost data key
  ([OAuth grants](../operations/oauth-grants.md)).
- **Git is the only durable store for code.** The task volume is a cache; the runtime regenerates
  the files it owns (`.git/config`, hooks path) before using the repository.
- **Default deny on the network.** A sandbox reaches the control plane, the gateway and nothing else
  unless a rule allows it. See [Egress gateway](egress-gateway.md).
- **Every privileged change is audited.** Egress rules, push policies, stops, cancellations,
  decisions on requests and every push attempt are recorded with the actor.

## Sandbox isolation

| Layer | Setting |
| --- | --- |
| Runtime class | Kata Containers microVM where configured (`sandbox.runtimeClassName`); without it the sandbox shares the node kernel |
| Pod security | The sandbox namespace enforces Pod Security `restricted`: non-root, no privilege escalation, all capabilities dropped |
| Kubernetes API | No service account token (`automountServiceAccountToken: false`); the sandbox namespace holds no Secrets other than the image pull secrets the operator places there ([details](../operations/private-sandbox-images.md)); they are never mounted into a sandbox |
| Network | A generated NetworkPolicy per run: egress only to the control plane agent port, the gateway and allowed cluster services; no ingress; no DNS |
| Images | The runtime and the harness are mounted as read-only image volumes; no container daemon, no nested containers |
| Filesystem | With `sandbox.landlock: enforce` (the default), the harness runs in a Landlock domain: no access to the runtime's TLS key and outbox, no writes to system directories, no signals to the runtime (`disabled` gives this up, see [opting out](sandbox.md#opting-out); [details](sandbox.md)) |

## Identity

Each sandbox pod gets its own short-lived certificate from cert-manager's CSI driver, with the URI
SAN `spiffe://dark-factory/ns/<namespace>/pod/<name>/<uid>`. The private key never lands in a
Kubernetes Secret. The control plane accepts a connection only if the namespace is the sandbox
namespace, the pod exists with that UID and the instance's labels, and the connection comes from the
pod's IP, so a copied key is useless from anywhere else. The gateway identifies sandboxes by source
pod IP through a registry the control plane pushes to it.

Every action of an agent is bound to its run: sandbox identity, run, task, persona and project
decide which repository, branches, hosts and tools it may use.

## Humans

Users log in through OIDC (see [Authentication](../authentication/)); every page needs the role
`board-member`. Sessions are server-side; the browser only holds an HTTP-only cookie. Agents cannot
approve their own requests: approvals need a human, and the control plane applies the approved
action itself.

## Webhook receiver

The optional [webhook receiver](../operations/webhook-receiver.md) is made to be the only public
part of an instance. It serves `POST /webhooks/{plugin}` (and the ACME challenge), limits bodies
to 1 MiB and requests per client address, and runs no plugin. Its gRPC port speaks TLS only and
accepts a JWT signed by the control plane; it holds public keys only and has no credential for the
control plane, which dials it. Limit that port to the control plane where you can.

What a **compromised receiver** can do:

- Read the webhook secrets of the opted-in plugins, which it holds in memory. Other plugins'
  secrets never leave the control plane.
- Read every delivery, and withhold, delay or replay it. A replayed review or comment wakes the task
  again. With the secret it can also sign events of its own, as far as the forge could.
- For a plugin with a **static credential**, inject any payload: the credential binds nothing to it
  and the control plane does not check again. The status page shows the trust level of each plugin.
  For HMAC plugins (the bundled `github` and `forgejo`) the control plane checks every signature
  again.

The spool holds delivery payloads and headers unencrypted until they are acked: protect its volume
like the repository contents they describe. A static credential's header is removed before the
event is written.

## Health ports

The control plane and the gateway answer the kubelet's probes (`/healthz`, `/readyz`) on a port of
their own, `8081` by default (`controlPlane.ports.health`, `gateway.ports.health`). It speaks plain
HTTP, needs no login and serves nothing else. No Service names it and no NetworkPolicy rule opens
it, so pods, sandboxes and the ingress cannot reach it. The kubelet connects from the node, and
Kubernetes always lets the node's own traffic through a NetworkPolicy.

- **Reachable from the node**, including pods that run with `hostNetwork`. They learn whether the
  pod is up and its database reachable, nothing more.
- **Cilium** (checked against 1.20) lets the node's traffic reach local pods by default
  (`--allow-localhost=auto` resolves to `always` in Kubernetes). With the agent option
  `--allow-localhost=policy` it does not: add a policy with `fromEntities: [host]` for the health
  port, or the pods never become ready ([Troubleshooting](../operations/troubleshooting.md)).
- With `networkPolicy.enabled: false` every pod of the cluster can reach the port.

## Known limits

- Without Kata Containers the sandbox is a regular container on the node kernel.
- The egress proxy sees host names and TLS handshakes, not request contents (no TLS interception).
  An allowed host is allowed with every path.
- Network traffic that ignores the proxy settings is dropped by the NetworkPolicy and does not show
  in the live traffic view.
- Dark Factory is pre-MVP and has had no external security review.
