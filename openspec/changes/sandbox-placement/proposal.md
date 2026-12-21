# Proposal: sandbox placement profiles

Backlog: DF-146 "Sandbox profiles" (Kaneo), upstream issue prskr/dark-factory#639.

## Why

`sandbox.nodeSelector`, `sandbox.tolerations`, `sandbox.affinity`, `sandbox.runtimeClassName`, `sandbox.resources` and `sandbox.landlock` apply to every sandbox pod of an instance. Operators often have nodes of different size, cost and kernel: a large x86 node for implementation work, small arm64 nodes that would be enough for research or review personas, a node with a gVisor runtime class where Landlock ABI 6 is not available (issue #620). With one instance-wide placement every run lands on the pool that fits the heaviest work, and a second runtime with other Landlock support cannot be used at all. Design D5 of `openspec/changes/archive/2026-11-23-sandbox-scheduling-resources` prepared this change (`effective_resources` in `df-k8s/src/render.rs`).

## What Changes

- **Sandbox profiles in the instance configuration.** New key `sandbox.profiles`: a map from profile name to a sandbox profile. A profile may set any of `nodeSelector`, `tolerations`, `affinity`, `runtimeClassName`, `resources` and `landlock`, plus an optional `description` and `tags` for display. The code hard-codes no label key, pool name or runtime class; it validates the structure with the existing validators of `sandbox.*` and refuses to start on an invalid profile. Profile names are DNS labels.
- **GitOps only.** Profiles come only from the instance configuration (Helm value `sandbox.profiles`, rendered 1:1 into the ConfigMap). No web route, API or factory tool creates, edits or deletes one. A profile change is a configuration change and rolls the control plane like any other.
- **Per-field replacement.** A field a profile sets replaces the base field (`sandbox.<field>`) as a whole; a field it leaves out is inherited. An explicitly empty map or list (`nodeSelector: {}`, `tolerations: []`, `affinity: {}`, `resources: {}`) clears the base value. A profile cannot clear the base runtime class: an empty `runtimeClassName` in a profile is a configuration error.
- **Selection by name.** Projects (group "Sandbox" of the General tab) and personas (a group "Sandbox" of its own after "Agent") get the field "Sandbox profile": the configured profiles as radio rows (name, description, tags), plus "Instance default" (project) or "Project setting" (persona). The persona's profile wins over the project's, the project's over the instance's own `sandbox.*` values. Stored as nullable `sandbox_profile` on `projects` and `personas`, audited like other edits. A submitted name that is not configured is refused.
- **Profile frozen on the run.** The resolved profile is stored on the run (`runs.sandbox_profile`) when the run is created, in the transaction that checked it; provisioning and re-provisioning use it. The Landlock mode a pod is created with is stored on the run (`runs.landlock`) for the Assign.
- **Fail closed on a removed profile.** When the resolved profile of a task (persona, then project) is not configured, the task cannot start a run and keeps its status. The task details say why, the startup log warns naming the projects and personas, and their settings pages show the notice "Sandbox profile not configured" with the selection kept and described as not configured. Same pattern as "Project without usable image source". A run that reaches provisioning with an unknown profile anyway (replicas with different configurations during a rollout) ends `provisioning_failed`.
- **Pod label.** A sandbox pod with a profile carries `dark-factory.io/sandbox-profile: <name>`, so admission policies and affinity terms can match on it.
- **Landlock per profile.** `landlock: enforce|disabled` per profile sets `DF_LANDLOCK` of the pod and decides whether the system prompt lists the writable directories: a gVisor profile can run without Landlock next to runc or Kata profiles that keep it (#620).
- **Who reaches a profile.** Every board member can choose every profile, and every agent reaches every persona's profile by creating a task for that persona. A project's profile is no floor; the docs and ADR-0086 say that every profile must be acceptable for every project's code.
- **Chart.** `sandbox.profiles` (default `{}`) with a values schema (`additionalProperties: false` per profile, DNS-label names, the field schemas of `sandbox.*`, non-empty `runtimeClassName`). With `sandboxNamespace.create: true` the quota check runs for every profile that sets `resources`.
- **Docs.** Operations page about sandbox profiles, the existing page `sandbox-nodes-and-resources.md`, security page `sandbox.md` (Landlock per profile, the board-member boundary), using pages for the project and persona field.

## Capabilities

### New Capabilities

- `sandbox-profiles`: definition and validation of sandbox profiles in the instance configuration, how a profile combines with the base `sandbox.*` values, selection per project and persona, resolution order, fail-closed behaviour for a profile that is not configured, and the absence of any write path outside the instance configuration.

### Modified Capabilities

- `sandbox-provisioning`: runtime class, node selector, tolerations, affinity and resources of a sandbox pod come from the run's sandbox profile where it sets them; the profile label on the pod.
- `sandbox-filesystem-isolation`: `DF_LANDLOCK` and the "Sandbox" section of the system prompt follow the run's profile.
- `helm-deployment`: `sandbox.profiles` values and schema; the quota check per profile.
- `run-orchestration`: a due task waits while its resolved sandbox profile is not configured; an unknown profile at provisioning ends the run `provisioning_failed`.
- `configuration-management`: the "Sandbox profile" field in the grouped project form and the grouped persona form.

## Out of Scope

- **Per-profile concurrency limit** (runs at the same time per profile, set in Git): backlog (proposed at archive). It needs per-profile counting in `df-db/src/runs.rs` `start_queued_runs` under the start lock; the resolved profile on the run (`runs.sandbox_profile`) is added by this change.
- **A task an agent creates inheriting its creator's profile, or per-profile permissions** (so a project's profile is a floor for agent-created tasks): DF-29 (full permission model).
- **Project personas** (a persona that belongs to one project, so only that project's agents reach it and its profile): separate change `project-personas`, proposed next to this one. This change works with today's instance-wide personas and needs nothing from it.
- **Pinning a project's or persona's profile in Git** (shown read-only in the UI): DF-144 (declarative configuration import). The database stays authoritative for the selection (ADR-0020).
- **Profile per run kind (task or chat)**, named in DF-146: rejected. A chat runs with its persona, so a chat persona's profile covers the case.
- **Grouping profiles by tag in the picker**: rejected; tags are shown, not used for grouping. An instance has a handful of profiles.
- **Profiles for image build pods**: rejected. Build pods are not sandboxes and keep their own scheduling values.
- **Profiles for sidecar resources** (in-flight change `sidecar-services`, `sandbox.sidecarDefaultResources`): rejected for this change. Pod-level fields of a profile (node selector, tolerations, affinity, runtime class) apply to the whole pod including sidecars; `resources` and `landlock` apply to the agent container only.
- **Documenting gVisor itself** (runtime class table, Landlock under runsc): issue #620; this change only documents a gVisor profile as an example of Landlock per profile.
- **Tech debt** reported by `cargo xtask tech-debt for --change openspec/changes/sandbox-placement`: see the list under "Tech debt" below.

## Tech debt

Entries of the touched paths, all out of scope:

- TD-20 (client CA file depends on the issuer, `deploy/helm/dark-factory/values.yaml`): the change adds only `sandbox.profiles` there.
- TD-127 (the GitHub plugin's default `extraHosts` admit every Azure storage account, `deploy/helm/dark-factory/values.yaml`): the GitHub plugin values are untouched.
- TD-122 (no browser test of the Artifacts tab's live appearance) and TD-148 (contrast of the default code themes), both listed for `crates/df-e2e/tests/`: the new e2e tests are new files and touch neither the Artifacts tab nor the code themes.

## Dependencies and order

- `sidecar-services` (in flight) adds sidecar containers and a quota pre-check ("Pod the quota can never admit") to the same pod, and modifies "Agent is told about the sandbox" of `sandbox-filesystem-isolation` (`/var/factory/shared`), which this change modifies too. The change implemented second rebases: the pre-check reads the agent container's effective resources from the profile (task 4.4), and the merged requirement keeps both the shared directory and the run's effective Landlock mode. Until it lands, a profile whose pod can never fit the quota is retried as `capacity` (design, Risks).
- `project-links-read-only-repos` (in flight) adds a read-only repositories paragraph to the system prompt; with this change it follows the run's effective Landlock mode where it depends on Landlock.
- `mistral-vibe-harness` (in flight) modifies the persona requirement "Personas" in `configuration-management`; this change modifies "Grouped persona form" only.

## Impact

- **Configuration:** `df-core/src/config.rs` (`SandboxProvisioningConfig.profiles`), `df-core/src/config/sandbox_pod.rs` (new `SandboxProfile`, validators take the option path).
- **Database:** migration adding nullable `sandbox_profile` to `projects`, `personas` and `runs`, and `landlock` to `runs`; `df-db/src/catalog.rs` (records, create/update), `df-db/src/runs.rs` (`start_queued_runs`, `due_tasks` filter on configured profile names, the resolved profile stored on the run).
- **Orchestrator:** `df-orchestrator/src/scheduler.rs` (the run's profile into `RunSandboxSpec.sandbox_profile`).
- **Agent channel:** `df-agent-channel/src/assign.rs` (system prompt with the run's stored Landlock mode).
- **Provider:** `df-core/src/seams.rs` (`RunSandboxSpec.sandbox_profile`; `provision` reports whether it created the pod), `df-k8s/src/config.rs` (parsed affinity per profile), `df-k8s/src/render.rs` (effective placement, label, `DF_LANDLOCK`).
- **Control plane binary:** `dark-factory/src/main.rs` (startup warning).
- **Web:** `df-web/src/config_pages/project_page.rs`, `df-web/src/config_pages/persona_page.rs`, `df-web/src/config_pages/personas.rs`, `df-web/src/config_pages.rs`, a new `df-web/src/config_pages/sandbox_profile.rs` (field and notice), `df-web/src/task_pages/image_wait.rs` (waiting reason).
- **Chart:** `deploy/helm/dark-factory/values.yaml`, `values.schema.json`, `templates/_helpers.tpl`, `templates/sandbox-namespace.yaml`, tests in `deploy/helm/dark-factory/tests/`.
- **Docs:** new `docs/content/operations/sandbox-profiles.md`; updates of `docs/content/operations/sandbox-nodes-and-resources.md`, `docs/content/security/sandbox.md`, `docs/content/using/setup.md` (projects and personas), `docs/content/operations/troubleshooting.md`, `docs/content/operations/_index.md`, `docs/content/operations/upgrades.md` (select profiles after the rollout), `deploy/helm/dark-factory/README.md`, `crates/factory-agent/docs/configuration.md` (`DF_LANDLOCK` per profile).
- **Domain model:** glossary term "Sandbox profile" (new, `product/GLOSSARY.md`, section Runs); ADR-0086 "Sandbox profiles are defined in the instance configuration and chosen by name" (new).
