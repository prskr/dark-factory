# run-network-policy Specification

## Purpose

Every run gets a generated network policy and network wiring so the sandbox reaches only the control plane, the egress proxy and its allowed cluster targets — without DNS (`design/egress.md` §5, ADR-0029; Kubernetes mode only in iteration 1).

## Requirements

### Requirement: Proxy and control plane wiring
Sandbox pods SHALL get `HTTPS_PROXY`/`HTTP_PROXY` (and lower-case variants) pointing to the gateway Service's ClusterIP and proxy port, the control plane agent endpoint as `<ClusterIP>:9443` plus its TLS server name, and `NO_PROXY` listing every cluster target of the run.

#### Scenario: No DNS needed
- **WHEN** the runtime starts
- **THEN** it reaches the control plane and the proxy using IP addresses from its environment

### Requirement: Cluster targets reachable by name
For each `cluster-service` entry applying to the run (instance and project scope) whose Service is not headless, the pod SHALL get `hostAliases` mapping both `<svc>.<ns>.svc.<cluster-domain>` and `<svc>.<ns>.svc` to the Service's ClusterIP.

#### Scenario: NativeLink target
- **WHEN** project `DF` has target `nativelink/scheduler` ports `[50051]`
- **THEN** the pod resolves `scheduler.nativelink.svc.cluster.local` via `/etc/hosts` to the Service's ClusterIP

### Requirement: Headless cluster targets
A headless Service with `allowDns` SHALL get no `hostAliases` and relies on DNS. A headless Service without `allowDns` SHALL be rejected.

#### Scenario: Headless target with DNS
- **WHEN** a target is a headless Service with `allowDns`
- **THEN** the pod gets no `hostAliases` for it and the policy allows kube-dns on port 53

#### Scenario: Headless target without DNS
- **WHEN** a target is a headless Service without `allowDns`
- **THEN** the target is rejected

### Requirement: Policy evaluated after Service translation
The `hostAliases` point to the ClusterIP while the policy allows the backing pods or endpoint addresses, so egress policy SHALL be evaluated after Service translation (kube-proxy DNAT or the CNI's own service handling). Any CNI enforcing upstream `NetworkPolicy` that does so is supported, Cilium included (`design/egress.md` §5, ADR-0029).

#### Scenario: ClusterIP of a target
- **WHEN** the sandbox connects to the ClusterIP of an allowed target on an allowed port
- **THEN** the connection succeeds
- **WHEN** it connects to the ClusterIP of a Service that is not a target
- **THEN** the connection fails

### Requirement: Generated per-run policy
For each run the control plane SHALL create a `NetworkPolicy` selecting only that run's pod, owned by that pod, with no ingress and egress only to: control plane pods on the agent port; gateway pods on the proxy port; each cluster target; kube-dns on port 53 only if a target sets `allowDns`.

#### Scenario: Internet blocked
- **WHEN** the sandbox opens a direct TCP connection to 1.1.1.1:443
- **THEN** the connection fails

#### Scenario: Policy removed with the pod
- **WHEN** the pod of run 1 of `DF-1` is deleted by anyone other than the control plane
- **THEN** its NetworkPolicy is garbage-collected by Kubernetes

### Requirement: Cluster target egress rules
The per-run policy SHALL allow each cluster target on the Service's target ports: for a Service with a selector, its pods (namespace selector plus the Service's selector); for a selector-less Service, its EndpointSlice addresses as `/32` (`/128` for IPv6) `ipBlock` rules.

#### Scenario: Target port mapping
- **WHEN** Service port 50051 maps to target port 8080
- **THEN** the policy allows port 8080 to the selected pods

#### Scenario: Service without selector
- **WHEN** a target Service has no selector
- **THEN** its EndpointSlice addresses are rendered as `/32` ipBlocks

### Requirement: Policies follow the database
When cluster-service entries change, or a referenced Service or EndpointSlice changes, or a run's policy was edited manually, the leader control plane replica SHALL re-render and overwrite the policies of all active runs within 30 seconds. A run whose cluster target is temporarily unresolvable and has no earlier resolution on this replica SHALL keep its current policy until the target resolves.

#### Scenario: Target added mid-run
- **WHEN** a cluster-service entry is added to project `DF` while `DF-1` runs
- **THEN** the run's NetworkPolicy allows the new target within 30 seconds

#### Scenario: Manual edit
- **WHEN** someone edits a run's NetworkPolicy by hand
- **THEN** the leader restores the rendered version within 30 seconds

#### Scenario: New leader cannot resolve a target
- **WHEN** a replica becomes leader while `DF-1` runs with target `nativelink/scheduler`, and its first lookup of that Service times out
- **THEN** the NetworkPolicy of `DF-1` keeps its rule for `nativelink/scheduler`, a warning naming the target is logged, and the policy is rendered again once the lookup succeeds

#### Scenario: Deleted target Service
- **WHEN** the Service of target `nativelink/scheduler` is deleted while `DF-1` runs
- **THEN** the run's NetworkPolicy no longer allows that target within 30 seconds

### Requirement: Git proxy reachable by name
Sandbox pods SHALL get a `hostAliases` entry mapping the Git proxy host name (`<fullname>-gateway.<namespace>.svc`) to the gateway Service's ClusterIP, SHALL list that name in `NO_PROXY`, and the generated per-run policy SHALL allow egress to gateway pods on the Git port.

#### Scenario: Clone without DNS
- **WHEN** the runtime clones `https://df-gateway.df.svc:8443/git/DF-7.git`
- **THEN** the name resolves through `/etc/hosts`, the connection bypasses the egress proxy and the network policy allows it

### Requirement: Policy before the pod
The control plane SHALL create a run's per-run `NetworkPolicy` before it creates the run's pod, and SHALL set the pod as the policy's owner once the pod exists. A policy without owner SHALL be deleted when the run is torn down. The guarantee is the order of the objects: when the network plugin enforces the policy is up to the plugin, and the sandbox security documentation SHALL state that assumption.

#### Scenario: Policy exists before the pod
- **WHEN** run 1 of `DF-7` with sidecar `playwright` is provisioned in a namespace without a default-deny policy
- **THEN** the run's policy is created before the pod

#### Scenario: Order seen on a cluster
- **WHEN** a watch on network policies and pods with the run's `dark-factory.io/run-id` label runs while run 1 of `DF-7` starts on the e2e cluster
- **THEN** the watch sees the policy added before the pod

#### Scenario: Owner set after the pod
- **WHEN** the pod of run 1 of `DF-7` has been created
- **THEN** its policy has the pod as owner and is garbage-collected with the pod

#### Scenario: Interrupted between policy and pod
- **WHEN** a replica stops after creating the policy of run 1 of `DF-7` and before creating its pod
- **THEN** the next provisioning attempt reuses the policy, creates the pod and sets the owner; a teardown before that deletes the ownerless policy
