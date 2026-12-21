# ADR-0086: Sandbox profiles are defined in the instance configuration and chosen by name

- **Status:** Proposed (change `sandbox-placement`)
- **Date:** 2026-12-20
- **Related:** [ADR-0008](0008-configuration-split-provisioning-protocol.md), [ADR-0020](0020-configuration-in-database.md), [ADR-0030](0030-kubernetes-only-with-sandbox-provider-seam.md), [ADR-0054](0054-filesystem-isolation-in-the-sandbox.md)

## Context

Node selector, tolerations, affinity, runtime class, resources and Landlock mode of sandbox pods are instance-wide (`sandbox.*` of the instance configuration). Operators with nodes of different size, cost or kernel want some projects and personas to run elsewhere. These settings decide which nodes run untrusted agent code and with which isolation, so who may change them matters. Projects and personas are configured by board members in the UI and stored in the database (ADR-0020).

## Decision

- Named sandbox profiles exist only in the instance configuration (`sandbox.profiles`), which the operator keeps in Git (Helm values). No UI, API or agent tool creates, changes or deletes one.
- Projects and personas store only a profile name, chosen in the UI from the configured profiles. The persona's profile wins over the project's; without either, the `sandbox.*` values apply.
- A profile field replaces the base field of the same name as a whole; a profile cannot clear the base runtime class.
- A selected profile that the configuration no longer defines fails closed: the task does not start, and nothing falls back to another profile or to `sandbox.*`.
- A run's profile is resolved when the run is created and kept for the run.
- The selection is never read from the repository configuration file ([ADR-0039](0039-repository-configuration-activated-by-approval.md)), like runtime class, node placement and resources.

## Consequences

- A board member can only choose among placements the operator approved; they cannot pick nodes, drop the runtime class or raise resources beyond a profile.
- Every board member can choose every profile, and every agent reaches every persona's profile by creating a task for that persona (`create_task` accepts any persona of the instance; the persona's profile wins). A project's profile is therefore no floor: the base `sandbox.*` and every profile must be acceptable for the untrusted code of every project. A profile with weaker isolation (for example `landlock: disabled` for gVisor, which lets the harness read the runtime's mTLS key and outbox) is a choice for the whole instance. Per-profile permissions wait for DF-29.
- A profile change is a configuration change and restarts the control plane; removing a profile in use stalls the tasks that select it until someone changes the selection.
- The selection lives in the database and the definition in the configuration, so a stored name can dangle; the UI and the startup log show it.

## Alternatives considered

- **Profiles in the database, edited by admins:** any admin could place sandboxes anywhere, and the placement would no longer be reviewed with the rest of the cluster configuration in Git.
- **Custom resources:** ADR-0020 rejects them; the control plane would need watch RBAC outside its sandbox namespace.
- **Fall back to `sandbox.*` for a removed profile:** keeps tasks running, but silently moves them to another pool, size or runtime than the one chosen.
- **Per-key merge of profile and base (like Helm):** a profile could never drop a base toleration or selector label, and the effective pod would depend on merge rules.
