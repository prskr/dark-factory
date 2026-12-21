# Design: sandbox-placement

## Context

See proposal.md for the motivation. Current state (verified in the code at `b34074c3`):

- `df_core::config::SandboxProvisioningConfig` (`df-core/src/config.rs`) holds the instance-wide pod settings: `runtime_class_name`, `node_selector`, `tolerations`, `affinity` (`Option<serde_json::Value>`, an empty object counts as unset), `resources` (`SandboxResources`, no defaults in the binary) and `landlock` (`df_sandbox_contract::LandlockMode`, `enforce` | `disabled`). `validate()` checks them through `df-core/src/config/sandbox_pod.rs` (`validate_node_selector(option, map)`, `validate_tolerations(option, list)`, `validate_resources(resources)`; the last one names `sandbox.resources` itself).
- `df-k8s/src/config.rs` `ProvisioningConfig::from_sandbox_config` parses `sandbox.affinity` into `k8s_openapi` `Affinity` through `serde_ignored` and the semantic checks of `df-k8s/src/affinity.rs` (design D3 of `2026-11-23-sandbox-scheduling-resources`).
- `df-k8s/src/render.rs` `render_pod` reads `config.sandbox.*` for runtime class, node selector, tolerations and pull secrets, `config.affinity` for the affinity, `effective_resources(spec, config)` for the agent container (the seam prepared by D5 of that change), and `agent_env` sets `DF_LANDLOCK` from `config.sandbox.landlock`. `run_labels` inserts the user labels of `RunSandboxSpec.labels` first and the reserved `dark-factory.io/*` labels after them, so system labels win.
- `df-orchestrator/src/scheduler.rs` builds `RunSandboxSpec` (`df-core/src/seams.rs`) from the run context (`rc.project`, `rc.persona`, `rc.task`).
- `df-db/src/runs.rs` `start_queued_runs` counts active runs per kind under an advisory lock and selects due tasks with `due_tasks`, which joins `projects` and filters on `project_image_usable(...)` from the instance's `ImageSources`. A task of a project without a usable image source stays `queued`; `df-web/src/task_pages/image_wait.rs` renders the waiting reason, `df-web/src/config_pages/image_source.rs` the notice "No project image", and `dark-factory/src/main.rs` logs one startup warning listing the projects.
- Chart: `deploy/helm/dark-factory/templates/_helpers.tpl` `dark-factory.sandboxConfig` renders `sandbox.*` 1:1, `dark-factory.sandbox.checkQuota` fails the render when `sandbox.resources` lacks a CPU or memory request or limit and `sandboxNamespace.create` is true. `values.schema.json` has `additionalProperties: false` on `sandbox`.
- Projects and personas are edited only through `df-web` (`df-web/src/config_pages/project_page.rs`, `df-web/src/config_pages/persona_page.rs`, `df-web/src/config_pages/personas.rs`); no factory tool or MCP tool writes them.

## Goals / Non-Goals

**Goals:**

- Operators define any number of named sandbox profiles in the instance configuration, freely composed of the existing pod settings, without code that knows label keys, pools or runtime classes.
- Board members choose a profile by name per project and per persona; they cannot place a sandbox anywhere else.
- An instance without profiles behaves exactly as today.
- A profile that disappears from the configuration never silently changes where or how a task's sandbox runs.

**Non-Goals:**

- Per-profile concurrency limit: backlog (proposed at archive).
- Pinning the selection in Git: DF-144.
- Profile per run kind: rejected; a chat runs with its persona, so the persona's profile covers it.
- Profiles for image build pods and for sidecar resources: rejected (proposal, Out of Scope).
- Grouping profiles by tag in the picker: rejected.
- Showing the effective profile on the run or task page: rejected for now; the pod label `dark-factory.io/sandbox-profile` and the project and persona pages show it.

## Decisions

### D1. Profiles live in the instance configuration as `sandbox.profiles` (ADR-0086)

```yaml
sandbox:
  runtimeClassName: gvisor        # base, unchanged
  nodeSelector: { example.org/pool: sandbox }
  tolerations: [{ key: example.org/sandbox, operator: Exists, effect: NoSchedule }]
  resources: { requests: {...}, limits: {...} }
  profiles:
    light:
      description: Small arm64 nodes for research and review
      tags: [arm64, low-cost]
      # Replaces the base selector: repeat the dedicated-pool label so sandboxes stay off
      # other nodes. The tolerations are inherited.
      nodeSelector: { example.org/pool: sandbox, kubernetes.io/arch: arm64 }
      runtimeClassName: gvisor
      landlock: disabled
      resources:
        requests: { cpu: 100m, memory: 256Mi }
        limits:   { cpu: "1", memory: 1Gi }
    large:
      resources:
        requests: { cpu: "2", memory: 8Gi }
        limits:   { cpu: "8", memory: 16Gi }
```

The chart renders `sandbox.profiles` 1:1 into the instance configuration (the ConfigMap the control plane already reads), so profiles are versioned with the operator's Helm values in Git, and a change rolls the control plane like every other configuration change (`checksum/config`). The control plane reads the configuration once at startup; profiles never change while a process runs.

Alternatives: a separate ConfigMap (a second mount and a reload path for no gain); a CRD (ADR-0020 rejects custom resources, and the control plane would need watch RBAC on it); profiles in the database edited by admins (loses the property that only the Git-managed configuration decides where sandboxes may run, which is the point of #639).

### D2. Types in `df-core`: `SandboxProfile` with optional fields

```rust
/// A named placement and size of sandbox pods (`sandbox.profiles.<name>`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SandboxProfile {
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub tags: Vec<String>,
    // Each `Some` replaces the base field of the same name, also when empty (D3).
    #[serde(default)] pub node_selector: Option<BTreeMap<String, String>>,
    #[serde(default)] pub tolerations: Option<Vec<SandboxToleration>>,
    #[serde(default)] pub affinity: Option<serde_json::Value>,
    #[serde(default)] pub runtime_class_name: Option<String>,
    #[serde(default)] pub resources: Option<SandboxResources>,
    #[serde(default)] pub landlock: Option<LandlockMode>,
}

// SandboxProvisioningConfig
/// Named sandbox profiles; empty: every sandbox uses the fields above.
pub profiles: BTreeMap<String, SandboxProfile>,
```

`deny_unknown_fields` turns a typo (`nodeSelectors`) into a startup error; `SandboxToleration` and `SandboxResources` already deny unknown fields. `affinity` in a profile does not use the base's `non_empty_object` filter: `affinity: {}` in a profile is `Some(empty object)` and clears the base affinity (D3).

`SandboxProvisioningConfig::validate` validates every profile with the base validators and an option path of `sandbox.profiles.<name>.<field>`:

- name: `crate::host::is_dns_label` (lowercase, 1–63 characters). The name ends up in a pod label value and in the `sandbox_profile` columns (D5);
- `nodeSelector`, `tolerations`: the existing validators with the profile path;
- `resources`: `validate_resources` takes the option path as a parameter (today it hard-codes `sandbox.resources`);
- `affinity`: must be an object (as the base); the deep check is in `df-k8s` (D4);
- `runtimeClassName`: `Some("")` (or blank) is an error that says to leave the field out to inherit: a profile cannot clear the base runtime class, so it can never move a sandbox off an operator's mandated runtime by accident;
- `description` at most 300 characters; each tag non-blank and at most 63 characters.

### D3. A set field replaces the base field as a whole

For each of `nodeSelector`, `tolerations`, `affinity`, `runtimeClassName`, `resources` and `landlock`: the profile's value if it sets the field, else the base `sandbox.<field>`. No per-key merging.

- It lets a profile move a sandbox to another pool: a merged node selector could only add labels, never replace `example.org/pool: large` with `small`, and merged tolerations could never drop a base toleration.
- The result is readable from two places of the configuration without Helm-like merge rules.
- `resources` replaces as a whole (not per `requests`/`limits` map): a profile states the complete size it grants, so a board member's choice never yields a mix the operator didn't write down. This answers the open point of D5 of `2026-11-23-sandbox-scheduling-resources`.

Alternative: per-key merge like Helm values. Rejected: base tolerations and selector labels could not be removed, and the effective pod would depend on merge rules an operator has to know.

### D4. `df-k8s`: effective placement through one function

`ProvisioningConfig` gets the parsed affinity per profile: `profile_affinities: BTreeMap<String, Option<Affinity>>`, filled in `from_sandbox_config` with the same `parse_affinity` as the base. `AffinityError` gets the option path (`sandbox.affinity` or `sandbox.profiles.<name>.affinity`) so the startup error names the profile. An empty object parses to `None` (no affinity).

`effective_resources(spec, config)` is replaced by:

```rust
/// Where and how the run's pod runs: the profile's fields over the base (design D3).
struct Placement<'a> {
    profile: Option<&'a str>,
    runtime_class_name: Option<&'a String>,
    node_selector: &'a BTreeMap<String, String>,
    tolerations: &'a [SandboxToleration],
    affinity: Option<&'a Affinity>,
    resources: &'a SandboxResources,
    landlock: LandlockMode,
}

fn placement<'a>(spec: &'a RunSandboxSpec, config: &'a ProvisioningConfig)
    -> Result<Placement<'a>, RenderError>;
```

`render_pod` and `agent_env` read only `Placement` for these fields. The profile name comes from `RunSandboxSpec.sandbox_profile`, which the scheduler copies from the run (D6). An unknown profile name gives `RenderError::UnknownSandboxProfile { name }` ("sandbox profile <name> is not configured"), which `provider.rs` maps to `ProviderError::InvalidSpec` like `NoHarnessImage`, so no pod is created and the run ends `provisioning_failed` with the detail "invalid sandbox specification: sandbox profile <name> is not configured" (spec "Unknown sandbox profile at provisioning"). Since the profile is frozen on the run in the same transaction that checked it (D6), this only happens when the provisioning replica's configuration differs from the starting replica's, during a rollout.

`run_labels` removes `dark-factory.io/sandbox-profile` from the user labels and inserts it from `Placement.profile` together with the other reserved labels, so the label exists exactly when the run has a profile.

### D5. Selection stored as nullable names on `projects` and `personas`

Migration:

```sql
ALTER TABLE projects ADD COLUMN sandbox_profile TEXT
    CHECK (sandbox_profile ~ '^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$');
ALTER TABLE personas ADD COLUMN sandbox_profile TEXT
    CHECK (sandbox_profile ~ '^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$');
```

`NULL` means "Instance default" (project) and "Project setting" (persona). No foreign key: profiles are not in the database. The `CHECK` keeps any stored value a valid label value, also against a bug in the form code. Existing rows get `NULL`, so an upgrade changes nothing.

`df-db/src/catalog.rs`: `ProjectRecord.sandbox_profile`, `PersonaRecord.sandbox_profile`, and the create/update functions take it; the existing audit entries of project and persona edits carry its old and new value.

Form validation in `df-web` (new module `df-web/src/config_pages/sandbox_profile.rs`, shared by both forms): a submitted name is accepted when it is empty, a configured profile, or the name the entity already stores (so other edits of an entity with a removed profile still save; spec "Other edits saved"). Anything else gives "Choose one of the offered sandbox profiles." Form fields other than the name are not read; nothing in a submission can change a profile's content.

### D6. Resolution frozen on the run, and the fail-closed start filter

Resolution: `persona.sandbox_profile`, else `project.sandbox_profile`, else none. It happens once per run, in the transaction of `start_queued_runs` that creates the run, and is stored on the run, like the commit identity (`runs_freeze_commit_identity`):

```sql
ALTER TABLE runs ADD COLUMN sandbox_profile TEXT;  -- resolved at creation, NULL: none
ALTER TABLE runs ADD COLUMN landlock TEXT
    CHECK (landlock IN ('enforce', 'disabled'));   -- mode of the last provisioned pod (D7)
```

1. **Start filter** (`df-db/src/runs.rs` `due_tasks`): joins `personas pe ON pe.id = t.persona_id` and adds

   ```sql
   AND (COALESCE(pe.sandbox_profile, p.sandbox_profile) IS NULL
        OR COALESCE(pe.sandbox_profile, p.sandbox_profile) = ANY($7))
   ```

   with `$7` the configured profile names. `due_tasks` returns the resolved name with each task, and the run `INSERT` binds exactly that value, so the stored profile is the one the filter checked, even if a persona or project is edited between the two statements (only the task row is locked). `start_queued_runs` and `release_idle_chat_run` take the names next to `ImageSources` (one small struct `StartFilter { images, profiles }` if the parameter list grows past the lint limit). A task whose resolved profile is not configured is not due: it keeps its status (`queued`, or `rate_limited` until its resume time), takes no slot, and is due again once its selection resolves to a configured profile or none. Whether it then starts still depends on the other start conditions: a usable project image, a free slot of its kind and its resume time. Started runs are not affected.
2. **Provisioning** (`df-orchestrator/src/scheduler.rs`): `RunSandboxSpec.sandbox_profile = run.sandbox_profile`. Re-provisioning a stale run uses the same frozen name with the current definition of that profile (the configuration of the provisioning replica); the next run of the task resolves the selection again, so a changed selection applies from the next run on.
3. **Assign** (`df-agent-channel/src/assign.rs`): the Landlock part of the system prompt follows the Landlock mode the run's pod was created with (D7).

Freezing removes the race between the start filter and provisioning (a board member changes the selection after the run was created) and gives the pod, the Assign and later the per-profile concurrency limit one source.

Why fail closed and not a fallback to `sandbox.*`: a fallback silently moves a task to another pool, size or runtime than the operator and the board member chose (a profile may pin a microVM runtime the base does not have, or a pool sized for the work). It is also the established pattern of "Project without usable image source". Fail closed is about not changing placement silently, not an enforcement of a minimum isolation: a task can always get another persona's profile (Risks, "Every board member and every agent can reach every profile"). A renamed profile is handled exactly like a removed one; there is no alias mechanism.

Visibility:

- `dark-factory/src/main.rs`: next to the image source warning, one `tracing::warn!` with the projects and personas whose stored profile is not configured (`df-db` query listing both).
- Task details: the waiting reason of `run-orchestration` "Runs wait for a configured sandbox profile", shown for a `queued` task like the image wait. `df-web/src/task_pages/image_wait.rs` becomes the module for every start wait of a queued task (renamed to `start_wait.rs`, enum `StartWait` with the image variants and `Profile { name, source }`, where `source` is the persona or the project that selected it, for the link). The image wait is checked first, because the image blocks a task of every persona.
- Settings pages: the notice "Sandbox profile not configured" and the "not configured" row (`configuration-management`, "Selected sandbox profile not configured"), rendered by `df-web/src/config_pages/sandbox_profile.rs` like `df-web/src/config_pages/image_source.rs` renders "No project image".

### D7. Landlock per profile

The run's effective Landlock mode is the profile's `landlock` if set, else `sandbox.landlock`; one function in `df-core` (`SandboxProvisioningConfig::landlock_for(profile)`) computes it for both places below, so they cannot disagree on one replica. It reaches:

- the pod: `DF_LANDLOCK` from `Placement.landlock` (`df-k8s`); the runtime is unchanged, it already reads the mode per pod;
- the run: the mode is stored on the run (`runs.landlock`, `enforce` | `disabled`, nullable), because the Assign may be served by another replica with another configuration during a rollout. `SandboxProvider::provision` reports whether it created the pod or found it already there (today `df-k8s/src/provider.rs` treats `409 AlreadyExists` as success); the scheduler writes `runs.landlock` only when the pod was created, so the stored mode always describes the pod that exists, also when two replicas provision the same run;
- the system prompt: `harness_files` passes the run's stored mode to `system_prompt` instead of `ctx.config.landlock`, so the "Sandbox" section (writable directories) is present exactly when the pod enforces Landlock. A run without a stored mode (created before the upgrade) uses `ctx.config.landlock`, as today. The sections added by in-flight changes (`/var/factory/shared` of `sidecar-services`, read-only repositories of `project-links-read-only-repos`) follow the same mode.

Under a profile with `landlock: disabled` the harness runs without the filesystem and signal scoping of ADR-0054: it can read the runtime's mTLS key and outbox and signal the runtime. The pod boundary, the egress proxy and the Git proxy are unchanged. This is what makes a gVisor profile usable next to runc or Kata profiles (#620, prskr's comment). Who can reach such a profile: Risks.

### D8. Chart

- `values.yaml`: `sandbox.profiles: {}` with a commented example (a small arm64 profile and a large one).
- `values.schema.json`: `sandbox.profiles` is an object with `propertyNames` `^[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$` and `additionalProperties` a profile schema with `additionalProperties: false`, `description` (string, `maxLength` 300), `tags` (array of strings, `minLength` 1, `maxLength` 63), `runtimeClassName` (string, `minLength` 1), `landlock` (`enforce` | `disabled`), and `nodeSelector`, `tolerations`, `affinity`, `resources` referencing the same `$defs` as the base keys (`toleration`, `affinity` and `quantities` exist already; the node selector and the resources object get one each), so base and profile cannot drift.
- `_helpers.tpl` `dark-factory.sandboxConfig`: renders each profile, a field only when the profile has the key (`hasKey`), so an empty map or list in the values reaches the instance configuration and clears the base (spec "Empty map kept"); quantities with `quote` as for the base.
- `dark-factory.sandbox.checkQuota`: also loops over the profiles that have `resources` and names `sandbox.profiles.<name>.resources.<kind>.<cpu|memory>` in the message.
- Tests in a new `deploy/helm/dark-factory/tests/sandbox_profiles_test.yaml`.

### D9. UI

Both fields are radio rows like the "Project image" choice (`df-web/src/config_pages/image_source.rs`): one row per option with the profile name, the description below it and the tags as small chips. The project form shows the field in the group "Sandbox" after Adapter command. The persona form shows it in a group "Sandbox" of its own after "Agent" (General tab, and the "New persona" modal between "Agent" and "Commits"), with the hint "Wins over the project's sandbox profile." It is not part of the "Agent" group because `POST /personas/refresh` (`df-web/src/config_pages/personas.rs`) replaces `#agent-fields` when the harness or provider changes, which would drop the selection. The field and its group are hidden when the instance configures no profile and the entity stores none, so an instance without profiles looks exactly as today. The boards are drawn with `prepare-change` and listed in `design-boards.md`; the spec's texts are the content.

### D10. Runtime classes with `scheduling` and admission policies

A RuntimeClass can carry `scheduling.nodeSelector` and `scheduling.tolerations`. Kubernetes merges them into the pod at admission: the tolerations are added, the node selectors are combined, and a pod whose node selector conflicts with the RuntimeClass's is rejected (unverified, Kubernetes RuntimeClass docs and the `RuntimeClass` admission plugin; task 1.1). Consequences, documented:

- A profile that inherits or sets such a runtime class needs no node selector or toleration of its own for that node; one that sets a conflicting `nodeSelector` key makes every run end `provisioning_failed` with the API message.
- An admission policy that denies sandbox pods without a given runtime class keeps working: a profile inherits the base runtime class unless it sets another one, and it cannot clear it (D2). A policy can also match the new label `dark-factory.io/sandbox-profile`.

## Risks / Trade-offs

- [A profile removed in Git stalls the tasks that select it] → Intended (D6); the startup warning, the task's waiting line and the notices on the project and persona pages name the cause and the fix.
- [Every board member and every agent can reach every profile] → Board members choose any configured profile for any project or persona. Agents reach every persona's profile too: `create_task` (`df-agent-channel/src/tools/delegation.rs`) accepts any persona handle of the instance, the new task runs in the agent's own project, and the persona's profile wins. So a project's profile is no floor: a prompt-injected agent in a project on a `kata` profile can create a task for a persona whose profile has `landlock: disabled` or another runtime class. Consequence, stated in ADR-0086 and the docs: the base `sandbox.*` and every profile must be acceptable for the untrusted code of every project; profiles choose placement and size among acceptable options, they do not raise isolation for some projects. Per-profile permissions, or a task an agent creates inheriting its creator's profile, belong to DF-29 (full permission model). The separate change `project-personas` narrows the reach: an agent then gets only instance-wide personas and those of its own project, so a profile meant for one project can sit on that project's personas. Pinned by spec scenario "Agent-created task uses its persona's profile".
- [A profile drops the dedicated sandbox pool] → Fields replace, not merge (D3): a profile that sets `nodeSelector` or `tolerations` without the base's dedicated-pool label and toleration lets sandboxes run on other nodes. The D1 example and the docs repeat the pool label, and the docs warn.
- [A profile with resources larger than the namespace quota] → The chart's check only checks presence of CPU and memory values, not totals. Until `sidecar-services` lands, the API server rejects such a pod with an `exceeded quota` message, which the provider classifies as `capacity` (retried with back-off, no resume counted), also when the pod could never fit. With `sidecar-services` (requirement "Pod the quota can never admit"), the pre-check fails it as `provisioning_failed` instead; that pre-check reads the agent container's effective resources from the profile (Dependencies in proposal.md, task 4.4). Documented in the quota section.
- [A node selector that no node satisfies] → As today: the pod stays `Pending` and the run ends `connect_timeout`; the troubleshooting row now names profiles too.
- [Task volumes on node-local storage] → A writable task's PVC may be bound to a node of its first profile; switching the project or persona to a profile on other nodes leaves later runs `Pending` (volume node affinity conflict). Same risk as changing `sandbox.nodeSelector` today (D9 of the earlier change); documented.
- [Replicas with different profile sets during a rollout] → A run started by one and provisioned by the other ends `provisioning_failed` and is resumed per the usual rules (spec "Unknown sandbox profile at provisioning").
- [Upgrade rollout from a version without profiles] → Old replicas ignore the new columns and provision with plain `sandbox.*` while the rollout runs. The upgrade notes say to select profiles only after the rollout has finished.

## Migration Plan

No breaking change. The migrations add nullable columns (`projects.sandbox_profile`, `personas.sandbox_profile`, `runs.sandbox_profile`, `runs.landlock`); the chart's default `sandbox.profiles: {}` renders no profile; without profiles, pods, forms and the run start are unchanged. Select profiles only after the rollout of the new version has finished (Risks). Rollback: as for every release (`docs/content/operations/upgrades.md`, "Rolling back"): restore the database backup, then roll back the release. Selections made after the upgrade are lost with the backup.

## Open Questions

None.
