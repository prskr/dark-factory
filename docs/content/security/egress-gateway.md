---
title: Egress gateway
weight: 2
---

Sandboxes reach external hosts only through the gateway's HTTPS proxy. The proxy enforces the
egress rules per run and reports every connection through it to the live traffic view. Git and
model traffic use their own endpoints on the gateway and do not appear there. Sandboxes resolve no
DNS names themselves, which also closes DNS as an exfiltration channel.

```mermaid
flowchart LR
  S["Sandbox<br/>HTTPS_PROXY = gateway IP"] -- "CONNECT host:443" --> P["Egress proxy"]
  P -- "source IP → run → rules" --> P
  P -- "allowed" --> H["registries, …"]
  P -. "denied: 403, event" .-> L["Live traffic view"]
  CP["Control plane"] -- "PolicyWatch: registry + rules" --> P
```

## Traffic paths

| Traffic | Path | Enforced by |
| --- | --- | --- |
| Agent channel | Direct to the control plane agent port, mTLS | NetworkPolicy |
| HTTP(S) to external hosts | Egress proxy (`CONNECT` or plain HTTP forwarding) | Egress rules in the proxy; the NetworkPolicy lets the sandbox reach only the gateway |
| Git | Git proxy on the gateway | [Git proxy](git-proxy.md) |
| Model traffic | Inference endpoint on the gateway, direct (not through the egress proxy) | [Inference endpoint](inference-endpoint.md) |
| Third-party MCP tools | MCP endpoint on the gateway (`/mcp`, next to `/inference`), reached by the `ext` relay directly (not through the egress proxy) | [MCP endpoint](mcp-endpoint.md) |
| In-cluster services | Direct, as `cluster-service` rules | Generated NetworkPolicy |
| DNS | Denied | NetworkPolicy |

The pod spec sets `HTTPS_PROXY` and `HTTP_PROXY` to the gateway's ClusterIP and `NO_PROXY` plus
`hostAliases` for allowed cluster services, so no name needs DNS. `NO_PROXY` also lists
`localhost`, `127.0.0.1` and `::1`, which never leave the pod.

The control plane creates a run's `NetworkPolicy` before its pod and makes the pod its owner once it
exists. That guarantees the order of the objects, not when the network plugin enforces the policy:
Kubernetes gives no signal for it. A plugin that computes a new pod's rules while it sets up the pod's
network (Cilium, Calico) applies the existing policy from the start; a plugin that reconciles
asynchronously may leave a short window. A default-deny `NetworkPolicy` in the sandbox namespace,
which the chart renders with `sandboxNamespace.create: true`, closes it.

## What the proxy checks

| Check | Denial reason |
| --- | --- |
| The source pod IP belongs to a known run | `unknown-source` |
| `CONNECT host:port` matches an allow rule of the run (exact host or `*.suffix`, port, default 443) | `not-allowlisted` (403) |
| The TLS ClientHello names the same host (SNI) | `sni-mismatch` (tunnel closed) |
| None of the host's addresses is private, loopback, link-local, CGNAT or a cluster address; the proxy resolves the name itself | `private-destination` |
| The destination is a name, not an IP literal | `ip-literal` |
| Plain HTTP (`GET http://…`) only for rules with port 80 set explicitly | denied |

Until a gateway pod has received its first policy snapshot it denies everything and reports not
ready, so a rollout never lets traffic through unchecked. The proxy does not intercept TLS: it sees
the host, the port and the TLS handshake, not paths or headers.

A request that is `not-allowlisted` is held for up to `gateway.holdSeconds` (default 60 s) before
the 403, so a quick approval lets the original call succeed. Hosts that cannot be approved (deny
rules, denied requests) are refused at once. Details: [Held connections](../using/network-access.md#held-connections).

## Rule changes reach running sandboxes

Rules live in PostgreSQL. A change is pushed through the control plane to every gateway pod
(`PolicyWatch`) and applies to the next connection, typically within a second, without restarting
the run. Removing a host closes the run's open tunnels to it. The per-run NetworkPolicies are
re-rendered when rules or the referenced Services change, and manual edits to them are overwritten.

Editing a rule changes it in place (the Egress rules page, or the **Egress** tab of a project, see
[Projects](../using/setup.md#projects) in the setup guide) and
counts as one change: it writes an audit entry with the old and the new values
(`egress_allowlist.update` for allow rules and cluster services, `egress_deny_rule.update` for
deny rules) and publishes one policy update. An edit that narrows what a run may reach, such as moving
a rule from the instance to one project or changing its host, acts like removing the old rule
(above). **Make global** on a project's
Egress tab replaces the project rules for one host and port by one instance rule in one
transaction, so gateways see one update. How to edit rules and what the tab shows:
[Network access](../using/network-access.md#edit-a-rule).

## Live traffic

Each gateway pod keeps the latest connection events in memory (nothing is persisted per event). The
**Network traffic** page, which shows only connections through the egress proxy, merges them live from all gateway pods: a graph of sandboxes and
destinations, and a table with verdicts and reasons. A `not-allowlisted` denial raises a
`network-access` request on the task, so the agent's need shows up in the inbox. How to allow or
deny hosts: [Network access](../using/network-access.md).

## Limits

- No path or method rules: an allowed host is allowed completely.
- Tools that ignore the proxy variables cannot reach external hosts at all; their attempts are
  dropped by the NetworkPolicy and do not appear in the live view.
- The source identity relies on the CNI preserving pod IPs for in-cluster traffic.
