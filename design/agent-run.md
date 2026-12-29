# Agent Run — Deep Dive

> Detailed design of how a single agent run executes: identity, sandbox and storage lifecycle, workspace handling, harness setup, credentials, MCP proxying and failure handling. High-level decisions live in the ADRs ([`docs/adr/`](../docs/adr/README.md), mainly ADR-0005–ADR-0010, ADR-0015–ADR-0017, ADR-0019, ADR-0022–ADR-0023); wire formats in [`contract/`](../contract/README.md). Status: **design of record**; sections say what is implemented, built behaviour is specified in `openspec/specs/`, and the "Future option" sections (§13–§16) are backlog tasks DF-42, DF-33, DF-34 and DF-32.

## 1. Terminology

| Term | Meaning |
|---|---|
| **Task** | Unit of delegated work, linked to at most one issue (an issue can have many tasks). Owns a task branch, a PVC and one transcript shared by all its runs. Identified by a per-project key, e.g. `DF-42`. Tasks form a tree (optional parent, any depth, ADR-0034); the parent is also the escalation target (ADR-0043). A task has a kind: `work` (default) or `chat` (ADR-0043: no task branch, no PR). Every task has a persona. |
| **Run** | One execution of an agent on a task inside one sandbox. A task has 1..n runs, strictly sequential. A run ends when the agent finishes, asks a question or requests approval, hits a limit, or fails. |
| **Sandbox** | A plain Kubernetes `Pod` (`restartPolicy: Never`) hosting exactly one run. Always cold-started; no warm pools. |
| **Runtime** | The Rust agent binary, mounted into the sandbox via an image volume. |
| **Harness image** | Image volume with the harness (adapter, Node.js, CLI) mounted at `/opt/harness/<harness>`; the project image needs no Node.js. |
| **Harness** | What drives the model: an external agent via ACP (e.g. Claude Code) or the runtime's built-in loop (full-harness mode). |
| **Workspace** | The task's Git working tree and caches on the PVC. |

## 2. Principles

1. **Git is the only durable store for code.** The PVC is a cache; losing it costs time, not work.
2. **The control plane never handles workspace content**, only metadata: repo, branches, PVC name, pushed SHAs, run records.
3. **Everything on the PVC is untrusted at run start.** The runtime regenerates whatever configuration it owns before using it.
4. **No long-lived credentials in the sandbox.** Authority is exercised through the control plane and scoped to the task the sandbox is bound to.
5. **The sandbox is the blast radius.** The harness may do anything inside it; protection focuses on what crosses the boundary.

## 3. Trust boundaries

```
┌──────────────── Sandbox pod (untrusted, Kata) ───────────────┐
│  Harness (Claude Code via ACP, or built-in loop)             │
│     │ stdio MCP            │ git CLI, package managers, ...  │
│     ▼                      ▼                                 │
│  Runtime (Rust, /opt/factory) ◄──► /data (task PVC)          │
└─────┬──────────────────────────┬──────────────────┬──────────┘
      │ gRPC bidi, mTLS          │ HTTP(S) via      │ direct: cluster
      │ (agent port)             │ HTTPS_PROXY;     │ targets (e.g. RBE)
      │                          │ Git: Git port    │
      ▼                          ▼                  ▼
 Control plane ──PolicyWatch──► Gateway ──► model provider, registries,
 (tools, credentials,           (egress proxy,      forge (Git, with the
  authorization, WASI plugins)   Git proxy; later   gateway's credential)
      │                          inference + MCP endpoints)
      └── WASI plugins ──► Forgejo API
```

The control plane's authorization decision is always: *sandbox identity → bound run → task → agent persona → allowed repo, tools, models, budgets.* The gateway applies the same binding to network egress (pod IP → run → allowlist), see [`egress.md`](egress.md).

## 4. Identity and connection

### 4.1 mTLS identity
- The Sandbox pod spec mounts a cert-manager **csi-driver** volume (`csi.cert-manager.io`) issued by a private CA Issuer. (csi-driver cannot use SelfSigned issuers.)
- URI SAN per pod: `spiffe://dark-factory/ns/${POD_NAMESPACE}/pod/${POD_NAME}/${POD_UID}`. csi-driver substitutes these variables at mount time, so every pod gets its own certificate.
- Short duration (hours) with `renew-before`; the key never lives in a Kubernetes Secret. The runtime watches the files and uses the rotated certificate for new connections; existing streams continue.
- Sandbox pods set `automountServiceAccountToken: false`: no Kubernetes API token inside the sandbox.

### 4.2 Control plane verification
- The agent port (tonic + rustls) requires client certificates from the private CA.
- The control plane parses the URI SAN and checks it against its informer cache: the pod exists, its UID matches, it belongs to a Sandbox the factory created, and the connection's peer IP matches the pod IP. The last check makes an exfiltrated key useless from anywhere else.
- Unknown or stale identities are rejected.

### 4.3 Stream establishment
- `Hello`: runtime version, capabilities, and the previous run id found on the PVC. The control plane answers with the bound run and the last persisted sequence number; it supports the current and the previous protocol major version.
- The runtime may report what it finds on the PVC (e.g. existing repo, task key marker), but the control plane trusts only its own sandbox → run binding.
- Reconnect with exponential backoff. Unacknowledged events are buffered on disk (`/data/runtime/outbox`, bounded) and replayed after reconnect. Delivery semantics: `contract/proto/darkfactory/agent/v1/agent.proto`.

## 5. Sandbox and storage lifecycle

### 5.1 Task PVC
- One PVC per task (e.g. `task-df-42`), created by the control plane before the first run. Tasks without a repository get a small one too: uniform lifecycle, and harness session state survives between runs.
- StorageClass `factory-workspace`: Longhorn with **one replica** — it's a cache; Git holds the durable copy. Default size configurable per project.
- **ReadWriteOnce acts as a lock**: only one sandbox can mount it. The control plane additionally serializes runs per task in its state machine, so a second run waits instead of hanging on volume attach.
- Namespace `ResourceQuota` limits total storage and PVC count; per-PVC size limits stop runaway builds.

### 5.2 Layout (stable across runs)

| Path | Content | Notes |
|---|---|---|
| `/opt/factory` (image volume, read-only) | Runtime binary, empty hooks directory, read-only Git config | Trusted; never on the PVC |
| `/data/repo` | Git working tree | cwd for the harness |
| `/data/home` | `HOME` for harness and tools (`~/.claude`, …) | harness config regenerated each run |
| `/data/cache` | Build caches (Bazel output base, cargo target dir, …) | exposed via env vars |
| `/data/runtime` | Runtime-owned: outbox, run state, temp index | harness should not touch it |
| `/run/factory` (tmpfs) | Unix socket for MCP, per-run secrets | never on the PVC |

Paths and `HOME` stay identical across runs so absolute symlinks (e.g. Bazel convenience symlinks into the output base) remain valid.

### 5.3 Sandbox creation
- The control plane creates a `Pod` per run with: the project's image, the runtime image volume at `/opt/factory`, the image volume of the run's harness at `/opt/harness/<harness>` (unless the project sets an adapter command, ADR-0022), the csi-driver certificate volume, the task PVC at `/data`, a tmpfs at `/run/factory`, the configured runtime class (Kata in the homelab), resources, and run/persona labels for network policy selection.
- Network wiring (details in [`egress.md`](egress.md) §5): `HTTP(S)_PROXY` with the gateway's ClusterIP, `NO_PROXY` and `hostAliases` for cluster targets, the control plane endpoint as an IP — no DNS needed. A generated `NetworkPolicy` (or `CiliumNetworkPolicy`) owned by the Pod is created alongside.
- Entrypoint: `/opt/factory/factory-agent run`. The project image only needs git and a shell; the harness image brings the adapter and its runtime (glibc, Alpine and distroless project images work, ADR-0022).
- No warm pools: every run cold-starts. Throughput comes from concurrent tasks, not start-up time.
- After the run, the control plane deletes the Pod; the PVC stays. A pod that ends on its own (container exit without a run report) is reported as gone and the run fails as `sandbox_lost`. While a run waits for an answer to a blocking question, the sandbox stays alive for a short keep-alive window (§6.4).

### 5.4 Isolation
- Runtime class configurable per instance/project; Kata Containers in the homelab.
- Restricted pod security context (non-root, no privilege escalation, dropped capabilities, read-only root filesystem where the project image allows it).
- No nested containers or container daemons. Container-based tests run via Bazel RBE; its endpoints are part of the project's egress allowlist (§10).

### 5.5 Garbage collection
Status: **implemented** (iteration 2, `openspec/changes/iter2-task-volume-lifecycle`; settings in [`crates/df-agent-channel/docs/configuration.md`](../crates/df-agent-channel/docs/configuration.md), reset in [`crates/df-web/README.md`](../crates/df-web/README.md)).
- Once per hour the control plane replica holding the instance Lease deletes the PVC of every task without a non-terminal run that is `completed` or `cancelled` with its last run older than `volumes.retainAfterCloseSeconds` (default `604800`, 7 days), or whose last run is older than `volumes.idleTtlSeconds` (default `2592000`, 30 days). PR merge events don't trigger a deletion; "completed + grace" covers that case.
- "Reset workspace" in the task's Status menu deletes the PVC on demand after a confirmation that names what is lost (unpushed commits, uncommitted changes without a WIP snapshot). It is rejected (409) while the task has a non-terminal run and audited as `task.reset_workspace`.
- Both lock the task row (`SELECT … FOR UPDATE`, the row the scheduler locks to start a run), re-check that no run is active, delete the PVC with a 30 s timeout and set `tasks.volume_deleted_at`. A run start for the task is skipped while the lock is held (the scheduler starts it on a later tick); the next run creates the PVC again (clearing the marker), re-clones and restores the WIP snapshot. Deleting a PVC that is already gone succeeds.
- All of this is safe because Git holds committed work and the WIP snapshot.

## 6. Run lifecycle

States: `Pending → Provisioning → Connecting → Preparing → Running ⇄ AwaitingInput | AwaitingJob → Finalizing → Succeeded | Blocked | Failed | Cancelled`. `AwaitingJob` (`awaiting_job`) is a turn ended while a job (§6.4) is pending. The runtime reports each phase transition over the stream. `Blocked` means the run ended waiting for an answer or approval; the next run resumes the task.

### 6.0 Sequence as implemented

The diagram shows one run as the code runs it today (2026-11-02). Run states are in notes. Where the code deviates from this section's design, the deviation is listed below the diagram. Notes with `⇒ event` mark where a lifecycle event is enqueued, in the transaction of that state change ([lifecycle-events.md](../docs/content/integrations/lifecycle-events.md)).

```mermaid
sequenceDiagram
    autonumber
    participant UI as Web UI / DB
    participant S as Scheduler
    participant K as Kubernetes
    participant CP as Agent channel
    participant R as Runtime
    participant H as Harness (ACP)
    participant G as Gateway
    participant F as Forge

    UI->>S: task queued or message queued (TaskMessageQueued, 15 s tick)
    S->>S: insert run, task → running
    Note over S: Pending
    Note over S: Provisioning (begin_provisioning) ⇒ event sandbox.provisioning
    S->>K: ensure_task_volume (PVC task-KEY)
    Note over S: volume_ensured ⇒ event volume.provisioned (first volume of the task only)
    S->>K: provision (Sandbox + NetworkPolicy)
    K-->>S: SandboxEvent::Started (pod IP)
    Note over S: Connecting (mark_started) ⇒ event sandbox.provisioned
    R->>CP: AgentChannel.Connect (mTLS), Hello
    CP->>CP: resolve_identity, harness_credentials
    Note over CP: Preparing (mark_connected, budget starts)
    CP->>R: HelloAck, HarnessCredentials, Assign, Prompt*
    R->>G: clone / fetch, push task branch (Git proxy)
    G->>F: forward
    G->>CP: GatewayGit.RecordPush (stored only)
    R->>H: spawn, initialize, session/new or session/load
    R->>CP: PhaseChanged(RUNNING)
    Note over CP: Running
    loop each turn
        R->>CP: TranscriptEvent TurnStarted / UserMessage (prompt delivered)
        R->>H: session/prompt
        H-->>R: session/update*
        R->>CP: TranscriptEvent*, TurnEnded
        R->>G: push task branch
        R->>CP: PushReport
        CP-->>R: ack
        opt first push ahead of base, no PR yet
            CP->>F: find_open_pull_request / create_pull_request (draft)
        end
        opt no queued prompt
            alt a job is pending
                R->>CP: PhaseChanged(AWAITING_JOB)
                Note over CP: AwaitingJob (task stays running, no idle_at)
                R->>CP: JobEnded (the job exited or timed out, also during a turn)
                CP->>CP: queue message of job.ended
                CP->>R: Prompt
                R->>CP: PhaseChanged(RUNNING)
                Note over CP: Running
            else harness waits for input
                R->>CP: PhaseChanged(AWAITING_INPUT)
                Note over CP: AwaitingInput (task → waiting, idle_at = TurnEnded + keepAliveSeconds)
                alt new prompt before idle_at
                    CP->>R: Prompt
                    R->>CP: PhaseChanged(RUNNING)
                    Note over CP: Running
                else idle_at passed
                    Note over CP: Finalizing
                    CP->>R: Release
                end
            end
        end
    end
    R->>R: stop running jobs (notice job.killed each)
    R->>H: stop
    R->>G: push task branch, force-push WIP snapshot
    R->>CP: PushReport*, RunReport(outcome, WorkspaceState)
    Note over CP: Succeeded | Failed | Cancelled (end_run_tx, task status from outcome) ⇒ event sandbox.destroyed
    CP->>K: teardown (delete Sandbox, NetworkPolicy via ownerRef, PVC kept)
    CP->>F: on_run_end (background): retry missing PR, on Completed mark ready + completion summary
    Note over UI,K: Outside a run: the retention scan or "Reset workspace" deletes the PVC ⇒ event volume.destroyed (reason retention or reset)
```

Failure and stop paths, each ending in `end_run_tx` and teardown. Each emits `sandbox.destroyed` with the outcome, except a failed provisioning, which emits `sandbox.provisioning_failed` instead:

| Path | Trigger | Outcome → state |
|---|---|---|
| Provisioning fails | error from `ensure_task_volume` or `provision` | `provisioning_failed` → Failed |
| Connect timeout | Pending/Provisioning/Connecting older than `runs.connectTimeoutSeconds` (600 s, from run creation) | `connect_timeout` → Failed |
| Sandbox lost | `SandboxEvent::Gone` (pod deleted or failed, image pull error) | `sandbox_lost` → Failed |
| Missing harness credentials | after `Hello` | `failed` → Failed |
| Budget | session timer at budget + 1× grace → Finalizing, `Cancel`; scheduler hard stop at budget + 2× grace | `cancelled` → Cancelled, hard stop → Failed |
| Task marked done | `mark_task_done` on an awaiting-input run → Finalizing, `Cancel` | `cancelled` → Cancelled |
| Runtime failure | prepare, harness spawn or finalize fails | `failed` → Failed |

`completed`, `end_turn`, `blocked`, `limit_reached` and `rate_limited` end the run as Succeeded. The task status (`in_review`, `waiting`, `blocked`, …) carries the difference.

Deviations from the design in this section:
- Finalizing is set only by the control plane (Release, Cancel, mark done), never by a runtime that ends on its own.
- `Blocked` is an outcome, not a run state.
- There is no user-triggered run cancel yet (`iter2-cancel`).
- Gateway push records (`RecordPush`) don't drive the PR flow. It runs on the runtime's `PushReport` and `RunReport`.

### 6.1 Triggers and Assign
- A run starts when a task with pending work has no active run: task assignment (human or superior agent), queued messages (chat), a routine firing, completion of a task this one depends on, or a routed webhook notification (ADR-0015).
- A subtask whose base task is its parent waits for the parent's turn (`run-orchestration`, "Subtasks on the parent's branch wait for the parent's turn"): `due_tasks` holds it back while the parent is at work (`parent_at_work`: the parent's run is `pending`, `provisioning`, `connecting`, `preparing`, `running` or `finalizing`, or `awaiting_input` with an undelivered message), as long as every undelivered message of the subtask is its assignment or a message of the parent's agent. Between the turns of an open run, `claim_held_back_messages` holds back the messages of the parent's agent the same way, unless the run is still `preparing`; the session of the run releases them on the `RunChanged` of the parent's run.
- Control plane → `Assign { run_id, task, workspace, harness, tools, budgets, continuation }`, followed by harness credentials and the queued prompts. Budgets cover wall-clock time, tokens and turns; both runtime and control plane enforce them.

### 6.2 Prepare workspace
Branch naming: task branch `factory/task/<key>`, WIP snapshot branch `factory/wip/<key>` (e.g. `factory/task/DF-42`). These must not nest: Git can't hold both `refs/heads/factory/<key>` and `refs/heads/factory/<key>/wip`. A task started from an existing branch (ADR-0025) uses that branch as its task branch and still snapshots to `factory/wip/<key>`; the control plane sends the stored branch as `Workspace.task_branch`, so prepare and finalize don't distinguish it either. A branch missing at the first prepare fails the task. `<base>` is the task's effective base branch (`df_db::base_branch`, `task-tree` "Effective base branch"): the branch of its base task (`tasks.branch`; including subtasks based on their parent), or once the base task is Done that task's own base branch, applied recursively; without a base task the base of an attached pull request, else the project's default branch (ADR-0034, ADR-0041). The control plane resolves it and sends it as `Workspace.base_branch` (the Git route and the PR base use the same value), so prepare and finalize don't distinguish the cases. Before the first run of a task with a base task starts, the scheduler creates the base task's branch from that task's own base branch through the forge if the branch doesn't exist (a refused creation ends the run `failed` with `base branch: <reason>`), so the clone below finds it.

```
if /data/repo/.git does not exist:
    git clone --filter=blob:none --no-checkout <repo_url> /data/repo
    write runtime-owned .git/config (§7)
    if origin has <task branch> with own commits (not an ancestor of origin/<base>):
                                       git checkout -B <task branch> origin/<task branch>
    elif the task is on an existing branch: fail prepare (BranchMissing), push nothing
    else:                              git checkout -B <task branch> origin/<base>
    follow the base (below)
    remote_sha := origin/<task branch> as fetched (kept in /data/runtime/remote_sha, §6.4)
    if origin has factory/wip/<key>:   restore WIP files into the worktree
                                       (git restore --source=<wip> --worktree -- <paths that differ from HEAD, except hidden paths>)
else:
    sanitize: rewrite .git/config (§7), regenerate harness config (§6.3)
    git fetch origin <base> <task branch>
    follow the base (below)
    if local has commits not on origin (failed earlier push): push them first (§6.5)
    compare local vs origin task branch:
        equal         → nothing to do
        remote ahead  → git merge --ff-only
        diverged, policy with-lease and origin == remote_sha
                      → the local history was rewritten (rebase) by a killed run:
                        git push --force-with-lease=<task branch>:<remote_sha>   (§6.4)
        diverged      → don't resolve automatically; record "diverged" in run context
                        (agent instruction or human decision, per project policy)
    remote_sha := origin/<task branch> after the fetch (when equal), a fast-forward or a successful push;
                  a diverged prepare keeps the stored value
no git clean — preserving caches is the purpose of the PVC

follow the base (ADR-0041, before the WIP restore; never for a task on an existing branch):
    if the local task branch tip, and origin/<task branch> if there is one, are ancestors of origin/<base>
    and the tip differs from origin/<base>  (the task has no commits of its own):
        git merge --ff-only origin/<base>
        if origin has <task branch>:  git push origin <task branch>:<task branch>   # plain fast-forward; a branch origin lacks is not created
    on failure: leave the branch as it is, warn; the next prepare tries again
```

Blobless clone rather than shallow: full commit graph for `log`/`blame`, cheap rebases onto an updated base, blobs fetched on demand.

### 6.3 Configure harness
Regenerated from `Assign` on every run, overwriting whatever is on the PVC:
- **ACP mode**: harness settings under `/data/home` (permissions, hooks only from the control plane), MCP servers: the runtime's `factory` server and, once available, the gateway's MCP endpoint (§9) — nothing else; environment for this run. Where the harness supports enforced/managed settings, the runtime writes those.
- **Full-harness mode**: the runtime's own loop configuration; model access via the gateway's OpenAI-compatible inference endpoint (not over the agent stream).

Trust policy for configuration found in the repository:

| Source in repo | Treatment |
|---|---|
| `AGENTS.md`, `CLAUDE.md` | Accepted as model instructions |
| Repo skills (`.agents/skills`, `.claude/skills`) | Accepted unless the project disables them |
| MCP server definitions (`.mcp.json`, …) | Not used by the runtime until a `repository-mcp-server` approval (ADR-0038) activates an entry (planned for iteration 4); the runtime then starts that stdio server in the sandbox and passes it in `session/new`, without credentials from the factory (§9) |
| Harness hooks/settings in the repo | Whatever the harness honours runs inside the sandbox only; none of the runtime's privileged operations depend on them |
| `.dark-factory/config.toml` | Never read from the worktree. The control plane reads it from the base branch and applies only the approved version (§16) |
| Repository Git hooks (`.githooks/`, `.pre-commit-config.yaml`, …) | Only run when a commit hook command configured in Dark Factory calls them (§7.1) |

### 6.4 Execute
- **ACP mode**: spawn the adapter, `session/new` (or `session/load`, see below) with cwd `/data/repo` and the runtime's MCP server; translate `session/update` notifications into the Dark Factory transcript schema (ADR-0017) and stream them to the control plane.
- **First prompt** of a run: the trigger plus all queued messages.
- **Queued messages during a run**: delivered turn-based — the runtime sends them as the next prompt after the current turn ends. ACP has no mid-turn injection; a human who needs to interrupt uses cancel.
- **Pushes during the run**: after every turn whose `HEAD` differs from the last pushed commit, the runtime pushes the task branch and reports it; the control plane opens the draft PR on the first push that is ahead of base (ADR-0025). Under the project's `with-lease` rewrite policy (ADR-0033), a `HEAD` that does not contain `remote_sha` (the commit the runtime itself last fetched or pushed; never `refs/remotes/origin/*`, which the agent's own `git fetch` moves) is pushed with `--force-with-lease=refs/heads/<task branch>:<remote_sha>`; everything else is a plain push, and under `never` nothing is forced. A rejected lease maps to `REJECTED_NON_FAST_FORWARD`: the runtime rewrites nothing on its own.
- **Permission requests** (`session/request_permission`): answered by a control-plane policy — auto-approve inside the sandbox by default, escalate selected categories to a human as a `harness-permission` approval request (ADR-0038).
- **Blocking questions and approvals** (raised via factory tools to a human or another agent, ADR-0038): the run enters `AwaitingInput`, the sandbox stays alive for a short keep-alive window. An answer within the window is delivered as the next prompt in the same run; otherwise the run finalizes as `Blocked` and the answer later starts a new run.
- **Jobs** (ADR-0078): for long commands the agent calls `run_job`, which starts `sh -c <command>` with the harness's rights in its own process group, logs to `/tmp/df-jobs/<id>/output.log` and returns at once; `cancel_job` stops it. At most 4 run at a time. When a job exits or times out, the runtime sends `JobEnded` and the control plane queues it as a message of the system principal `job.ended` (a run that is already ending gets only a transcript notice). A turn that ends while a job is pending leaves the run `awaiting_job`, also after a blocking question: no keep-alive applies; a stop and the budget end it.
- **Full-harness mode**: same tool registry, model calls through the inference gateway.
- **Continuity across runs**: the transcript belongs to the task. The harness's session state in `/data/home` allows `session/load` where the adapter supports it; otherwise the new session is seeded with a summary from the control plane (strategy pluggable later, DF-141). `Assign` rebuilds the summary from all transcript items of the task except those of the run being assigned (a reconnect mid-run never sees its own half-finished run). It holds the task header (title and description, cut to 4 KiB), user text (hidden blocks left out), agent text and one line per tool call (`Tool: <kind> <title> <input> (<status>)`: the input is the command, the paths, the search pattern or the URL, cut to 160 bytes; every call keeps its own line). The calls of the last 2 turns (the recent window) also show their output, indented below the line: the first 512 and last 1,536 bytes of the text, diffs as `diff <path> (+a -b lines)`, together at most 24 KiB. The cap is 64 KiB: at the cap, entries are dropped oldest first in this order: tool lines and agent messages outside the window, outputs inside the window (the line stays), user messages outside the window, entries inside the window; the newest entry stays. When entries were dropped, a line after the header gives their number and points to the factory tool `search_history` and the task key. The runtime puts the summary into the first prompt framed as data (a preamble, then `<earlier-work-summary>` … `</earlier-work-summary>`, tags of that name inside the summary neutralized by replacing their `<` with `[`), before the memory block. The project setting `continuation_summary` (`mechanical` by default, or `minion`) chooses the strategy; `minion` applies only with a factory minion model, else the mechanical summary is used (`Assign` never calls a model). With `minion`, the transaction that ends a run enqueues a `minion.continuation_summary` job (at most one waiting per task), which runs in an outbox dispatcher of its own: it sends the stored summary and the oldest whole turns of the ended runs after it that fit the minion's input, stores the updated text with the transcript item id it covers, and enqueues a follow-up job while items remain. `Assign` then sends the header, the stored summary (at most 32 KiB, a longer one keeps its first 8 KiB and last 24 KiB) and the mechanical entries after it and of the recent window; without a stored summary it sends the mechanical one, so a run never waits for a model.
- **Cancellation**: control plane sends `Cancel`; the runtime stops the harness and still finalizes.

### 6.5 Finalize
1. Stop the running jobs (SIGTERM to each process group, SIGKILL after 5 s) with a `job.killed` notice per job and no `JobEnded`, then stop the harness gracefully (timeout, then kill).
2. Rewrite `.git/config` again (§7).
3. Push the task branch with an explicit refspec. Fast-forward pushes are plain; rewritten history (e.g. after a rebase) is pushed with `--force-with-lease=<ref>:<expected>` only if the project's branch rewrite policy allows it (`never` / `with-lease` (default) / `always`, ADR-0033). `<expected>` is the remote SHA the runtime last fetched or pushed:
   `git push <repo_url> refs/heads/factory/task/<key>:refs/heads/factory/task/<key>`.
   If rejected because the remote moved (lease no longer matches): fetch, don't retry with force, mark the task diverged.
4. WIP snapshot without touching the agent's index or branch:
   ```
   export GIT_INDEX_FILE=/data/runtime/wip.index
   git read-tree HEAD
   git add -A                          # respects .gitignore
   tree=$(git write-tree)
   if tree differs from HEAD^{tree}:
       size cap; drop paths matching the secret-file denylist (.env*, *.pem, *.key, id_*, ...)
       commit=$(git commit-tree "$tree" -p HEAD -m "WIP snapshot, run <run_id>")
       git push --force <repo_url> "$commit:refs/heads/factory/wip/<key>"
   else:
       delete remote factory/wip/<key> if it exists
   ```
   No secret scanning happens in the sandbox; the Git proxy scans every push centrally (§11.1) and rejects a WIP snapshot with a secret.
5. Report to the control plane: outcome, task branch SHA, WIP SHA, push status, workspace size, harness session id. Token usage per turn (model, input/output/cache-read/cache-write tokens) is already in the transcript.
6. Flush remaining events from the outbox, close the stream, exit. The control plane deletes the Sandbox.

### 6.6 Failure modes

| Failure | Effect | Handling |
|---|---|---|
| Pod killed mid-run | No finalize | Unpushed commits and uncommitted work stay on the PVC; next run's prepare pushes them; run marked failed |
| PVC lost | Caches and unpushed work lost | Re-clone, restore from WIP branch; at most the work since the last push/finalize is lost |
| Push rejected (non-fast-forward or lease mismatch) | Remote moved, or rewrite not allowed by policy | No unconditional force push; task marked diverged; resolved at next prepare per policy |
| Forge unreachable | Push fails | Work kept on the PVC; retried at next prepare; task flagged |
| Token or time limit reached | Run stops | Finalize normally; run ends with the limit as reason; task resumable with a new run |
| Provider rate limit | Run stops | Finalize normally; outcome `rate_limited` with retry time if known. The task gets that time (one hour ahead if unknown) as its resume time and the scheduler starts the next run then, without a message |
| Sandbox lost, runtime did not connect, provisioning failed | Run ends `sandbox_lost`, `connect_timeout` or `provisioning_failed` | Task is re-queued with a backoff of 2 min x (resumes + 1), up to `runs.maxAutoResumes` (3) consecutive times, then `failed`. A message or a run with a `RunReport` resets the count. A harness crash (`failed`) is not resumed |
| Provider quota exceeded | Provisioning rejected | Run ends `provisioning_failed` with detail `capacity`; task re-queued after 2 min, the resume count is unchanged |
| Run created, sandbox never provisioned (replica stopped) | Run stays `pending`/`provisioning` | Scheduler tick provisions it again after 1 min (idempotent) |
| Many due tasks | Many sandboxes at once | At most `runs.maxConcurrent` (4) non-terminal runs per instance; further tasks wait, oldest resume time first |
| Control plane restart | Stream drops | Runtime reconnects (any replica) and resumes from the last persisted seq; run continues. After finalize the runtime keeps reconnecting for up to 10 minutes until the `RunReport` is acknowledged; a pod that exits without it ends `sandbox_lost` and is resumed |
| Push rejected by the Git proxy's checks (`df:secret-scan`, `df:protected-path`, ...) | Push fails | The agent gets a `push.rejected` message with the masked findings and rewrites its unpushed commits, or a human approves the `push-check-exception` request; the runtime pushes again after the next turn (§11.1). A rejected WIP snapshot stays on the PVC |
| Certificate rotation / expiry | New connections need the new cert | Runtime reloads files; reconnects if the stream fails |
| PVC full | Builds fail | Quota limits damage; runtime reports; human resets workspace |

## 7. Git hardening

### 7.1 Runtime-owned `.git/config`
- **Allowlist, not denylist**: the runtime generates `.git/config` from a template derived from what a fresh clone of the same Git version writes (including the partial-clone keys `remote.origin.promisor` / `partialclonefilter`), plus its own overrides. Unknown keys, `include`/`includeIf`, `url.*.insteadOf`, filters, extra credential helpers and `core.fsmonitor` disappear.
- Also removed: `.git/config.worktree`.
- Template overrides:
  - `core.hooksPath` → the generated commit-hook directory `/run/factory/git-hooks` if commit hooks are configured, otherwise `/opt/factory/hooks-empty` (read-only image volume). The runtime's own operations always use the empty directory.
  - remote URL from `Assign`: the gateway's Git proxy URL `https://<gitHost>:<gitPort>/git/<task key>.git` (§11)
  - `credential.helper` set to empty, which resets helpers from every other config scope; the sandbox holds no forge credential
  - `[http "<proxy URL prefix>"] sslCAInfo` pointing at the CA that signs the gateway certificate, scoped to the proxy so other HTTPS remotes keep the system trust store
  - commit identity of the run's persona (`Assign.workspace.commit_identity`: display name and commit email; no built-in fallback, an `Assign` without one fails the run)
  - signing: `gpg.format=ssh`, `gpg.ssh.program=/opt/factory/df-git-sign` (a read-only shim of the runtime image), `user.signingKey=key::<public key>` from `Assign.workspace.signing_public_key` and `commit.gpgSign=true` (§12). The runtime owns these keys: the denylist below keeps user and project entries out, and they come last. The WIP snapshot (`git commit-tree`) is not signed.

#### Configurable entries (instance and project scope)
- Admins can add Git config entries at instance and project scope — e.g. `rebase.autoStash`, `rebase.updateRefs`, `pull.rebase`, `merge.conflictStyle`, `rerere.enabled`, `diff.algorithm`. Multi-valued keys are allowed.
- The control plane validates and merges them and sends them in `Assign.workspace.git_config`. The runtime renders `.git/config` in this order: fresh-clone template → instance entries → project entries → runtime-owned keys (above). Later layers win; the runtime-owned keys can't be overridden.
- **Denylist** — rejected when an entry is saved, and again by the runtime when rendering:
  - anything that runs a program: `core.hooksPath`, `core.fsmonitor`, `core.sshCommand`, `core.gitProxy`, `core.askPass`, `core.editor`, `core.pager`, `pager.*`, `sequence.editor`, `filter.*`, `diff.external`, `diff.*.textconv`, `diff.*.command`, `merge.*.driver`, `gpg.*`, `alias.*` values starting with `!`;
  - anything that redirects traffic or touches credentials: `remote.*`, `url.*`, `branch.*.remote`, `branch.*.pushRemote`, `credential.*`, `http.*`, `protocol.*`;
  - configuration loading and runtime-owned areas: `include.*`, `includeIf.*`, `user.*`, `submodule.*` (project option instead), `lfs.*`, `core.worktree`, `core.bare`, `extensions.*`, `commit.gpgSign`, `tag.gpgSign` (the signing keys are runtime-owned, §12).
- The full list lives in code next to the template and is reviewed on every Git upgrade. A denylist (rather than the allowlist used for what's found on the PVC) is acceptable here because entries come from people configuring the instance, not from the sandbox, and an allowlist would block the knobs this feature exists for.
- Changing Git config entries requires an admin-level permission that isn't grantable to agents by default (ADR-0011).

#### Commit hooks for the harness (instance and project scope)
- Dark Factory stores commit hook commands per hook type: `pre-commit`, `prepare-commit-msg`, `commit-msg`. Examples: `pre-commit run --hook-stage pre-commit` (pre-commit framework), `lefthook run pre-commit`, `cargo fmt --check`, or a repository script such as `./.githooks/pre-commit`. The tools must be in the project image.
- Scopes: project for project tooling (linters, formatters, fast tests); instance for generic hooks (e.g. a `prepare-commit-msg` hook adding a `Task: DF-42` trailer, or an early check against the WIP secret-file denylist). Instance commands run first, then project commands; the first failure fails the hook; each command has a timeout.
- At run start the runtime generates `/run/factory/git-hooks` (tmpfs, outside the repository, regenerated every run) with one script per configured hook type and points the harness's `core.hooksPath` at it. The runtime's own Git operations keep the empty hooks directory.
- A failing hook makes `git commit` fail with the hook's output, which the agent sees as tool output and fixes — the intended feedback loop.
- `pre-push` isn't offered: the runtime does the pushes, and its Git operations never run hooks. Slow test suites belong in CI, not in `pre-commit`.
- **Feedback, not enforcement:** an agent can bypass client-side hooks (`--no-verify`, editing hook scripts or repository config, changing `core.hooksPath` mid-run). Enforcement stays with CI and the Git proxy's push checks (§11); project instructions should tell agents not to skip hooks.

### 7.2 Runtime Git invocations
Always with:
- `-c core.hooksPath=/opt/factory/hooks-empty -c core.fsmonitor=false -c credential.helper=`
- `-c protocol.allow=never -c protocol.https.allow=always`
- `-c submodule.recurse=false`
- `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/opt/factory/gitconfig` — `HOME` is on the PVC, so `~/.gitconfig` is untrusted
- `GIT_TERMINAL_PROMPT=0` and an empty `GIT_ASKPASS` (overrides `core.askPass` and `SSH_ASKPASS`): git never prompts
- Clone, fetch and push are retried after 1 s, 5 s and 15 s on transient failures: connection errors, HTTP 503 and the gateway's 403 `df: unknown source` (the gateway has no snapshot with the new pod's IP yet). Other 403s, 502 and `[remote rejected]` are final.

### 7.3 Submodules and LFS
- Submodules off by default; per-project opt-in with a URL allowlist.
- LFS: if enabled for the project, the runtime adds the LFS filter itself; `git-lfs` must be in the project image.

## 8. Credentials in the sandbox

| Item | In sandbox? | Lifetime | Notes |
|---|---|---|---|
| mTLS client key | Yes (csi volume, never a Secret) | Hours, auto-rotated | Identity, not a bearer token; bound to pod UID and pod IP |
| Kubernetes SA token | No | — | `automountServiceAccountToken: false` |
| Inference provider keys | No | — | Full-harness mode uses the gateway's inference endpoint, which injects provider credentials |
| 3rd-party MCP credentials | No | — | Only the gateway talks to upstream MCP servers (the control plane only for catalog discovery) |
| Forge token | No | — | The gateway's Git proxy injects it upstream (§11); the agent contract has no credential request (fields 14/16 reserved) |
| Harness auth (e.g. Claude subscription) | Yes | Delivered per run over the stream, kept on tmpfs | Never in the pod spec. API-key-based harness auth could move to the gateway if the harness supports a base URL override |
| Project build/test secrets (private registries, test DBs) | Out of scope for now | — | Candidate for the same proxy pattern later |

The mTLS identity and third-party harness auth are the only credentials in the sandbox. Removing tokens doesn't remove authority — the sandbox can still act through the control plane — so per-task authorization in the control plane is the real control.

## 9. Tools: factory server and gateway MCP endpoint
The harness sees two MCP servers, both configured by the runtime (ADR-0027, ADR-0032):

- **`factory`** — the factory tools, which act on Dark Factory's state (iteration 1: update the PR, comment on the issue, report progress, complete the task; later: ask a question, request an approval (ADR-0038), create a task for another persona (delegation, ADR-0043), answer a question (`answer_question`), merge a subtask's PR into the task's own branch if `subtask_merge` allows it (ADR-0034), artifacts). Configured as a stdio command (`/opt/factory/factory-agent mcp`); no network listener — the subprocess connects to the parent runtime via a Unix socket on tmpfs (`/run/factory/mcp.sock`). The runtime answers `tools/list` from `Assign.tools` and forwards calls as typed tool-call messages over the agent stream; the control plane authorizes them against the task binding and executes them (database, run control, WASI plugins). The job tools `run_job` and `cancel_job` are the exception: the runtime executes them in the sandbox and forwards nothing (§6.4). Large results can be stored as artifacts and returned by reference.
- **Gateway MCP endpoint** *(later)* — third-party MCP servers (e.g. forgejo-mcp), aggregated by the gateway over Streamable HTTP. The gateway identifies the sandbox by pod IP, injects upstream credentials, exposes only the run's tool set (enabled catalog ∩ persona grants ∩ project restrictions) and offers `search_tools` / `load_server` when that set is large. No token is needed in the sandbox.
- **Stdio MCP servers** never run in the gateway, which would put untrusted code next to all upstream credentials. Two options: a server that needs no project context runs behind a stdio → HTTP bridge and is registered as an HTTP upstream of the gateway; a server that needs the workspace runs in the sandbox as a project-scoped server from `.mcp.json`, activated by a `repository-mcp-server` approval (§6.3). Project-scoped servers get no credentials from the factory.

In full-harness mode the runtime's own loop uses both directly, without the stdio hop.

## 10. Network egress
Summary; full design in [`egress.md`](egress.md) and ADR-0029.
- Every run gets a generated network policy (`NetworkPolicy` by default, `CiliumNetworkPolicy` in Cilium mode), owned by its Sandbox and reconciled when allowlists or referenced Services change. No ingress.
- Egress allowed to: the control plane agent port, the gateway's proxy and Git ports, and the run's **cluster targets** (e.g. an in-cluster NativeLink scheduler for Bazel RBE) and **CIDR targets**. DNS is denied unless a target needs it.
- All other HTTP(S) to the outside — the model provider, package registries — goes through the gateway's egress proxy, which enforces the run's host allowlist (instance, project, persona and task scopes). Allowlist changes reach running sandboxes within a second.
- Git goes straight to the gateway's Git port (§11), not through the egress proxy: the Git host is a `hostAliases` entry and in `NO_PROXY`. The forge host is not on any sandbox allowlist.
- The gateway's live egress log shows allowed and denied connections per run, with one-click allowlisting of denied hosts.

**Future option — DNS server in the gateway.** Like the HTTP proxy, the gateway could also serve DNS for sandboxes (pod `dnsPolicy: None`, `dnsConfig` pointing at the gateway's ClusterIP). Details in [`egress.md`](egress.md) §12.

## 11. Git smart-HTTP proxy
Status: **implemented** (iteration 2, `openspec/changes/archive/2026-11-01-iter2-git-proxy`; behaviour reference in [`crates/df-gateway/README.md`](../crates/df-gateway/README.md), "Git proxy"). It runs in the gateway Deployment (ADR-0029), not in the control plane process; the control plane supplies the task → repository route and the forge credential in the same policy snapshot that feeds the egress allowlists.

- **Endpoint**: `https://<gitHost>:<gitPort>/git/<task key>.git` on the gateway Service (`<fullname>-gateway.<namespace>.svc`, a `hostAliases` entry in the sandbox). The control plane sends this URL as `repo_url` in `Assign`.
- **Identification**: by source pod IP from the snapshot (`403 df: unknown source` until the snapshot contains the pod). A sandbox may only use its own task key (`403 other-task`).
- **Forwarding**: `info/refs`, `git-upload-pack` and `git-receive-pack` go to the task's forge repository with the credential injected; fetch bodies are streamed. Forge unreachable → `503`; forge rejects the credential (`401`/`403`) → `502` without `WWW-Authenticate`; every other forge answer is relayed with its status and body.
- **Push path**: the body is spooled (≤ `gateway.maxPushSizeBytes`, else `413`), the mirror is refreshed, the pack is indexed into a quarantine with the mirror as alternate, then ref rules and push checks run. Only the task branch (fast-forward) and `refs/heads/factory/wip/<key>` (any update) are allowed; a push is accepted or rejected as a whole, rejections answer with `report-status` `ng <ref> df:…`.
- **Push records**: every push attempt is stored through `GatewayGit.RecordPush` (`REJECTED`, `FORWARDING` before the first byte reaches the forge, then `ACCEPTED` / `UPSTREAM_FAILED`). Without a stored `FORWARDING` record nothing is forwarded.
- **Retries** live in the runtime (§7.2), not in the gateway.

### 11.1 Push checks
Status: **implemented** (iteration 2, `openspec/changes/iter2-push-checks`; settings in [`crates/df-gateway/README.md`](../crates/df-gateway/README.md), "Push policy (per project)").

- **What is checked**: the commits a push adds (reachable from a pushed SHA, not from any forge ref; at most 10,000, else `df:push-too-large`). Commits already on the forge are not checked again, so a rebase onto a new `main` checks only the agent's commits.

  | Check | Reason | Mode |
  |---|---|---|
  | Secret scan: every added blob, binary ones included, against the vendored rule set (`crates/df-core/rules/secrets.yml`, no live validation) | `df:secret-scan` | project setting (default `approval`) |
  | Commit identity: author and committer email equal the commit email of the run's persona (`GitRoute.commit_email`, frozen on the run when it is created, [ADR-0062](../docs/adr/0062-persona-identity.md)); commits of another persona, a human or a bot, also when rewritten by a rebase, are rejected | `df:identity` | always `reject` |
  | Commit signature: every added commit carries an SSH signature (namespace `git`) that verifies against the current public signing key of the run's persona (`GitRoute.signing_public_key`, read live from the persona, [ADR-0063](../docs/adr/0063-generated-per-persona-signing-keys.md)); the detail says "missing signature", "signed by another key" or "invalid signature", and the `push.rejected` message tells the agent to re-sign | `df:signature` | always `reject` |
  | Protected paths: added, changed, deleted or renamed paths matching a glob (default `.dark-factory/**`, `.forgejo/workflows/**`, `.github/workflows/**`, `.gitea/workflows/**`, `CODEOWNERS`) | `df:protected-path` | project setting (default `approval`); `.dark-factory/**` is a default glob like the others, not always rejected (ADR-0039) |
  | Blob size (default 5 MiB) | `df:blob-too-large` | project setting (default `approval`) |
  | Linear history (off by default): no merge commits | `df:merge-commit` | always `reject` |

- **WIP snapshots** (`factory/wip/<key>`) get only the secret scan and the size limit, both `reject`, and never raise requests. They are recognized by the target ref, never by commit content, and are not signed; commits that are only on the WIP branch are checked, signature included, when the task branch is pushed.
- **Findings** carry check, path, line and a masked preview (first 4 characters, at most 12). The matched value is never stored, logged or sent. `report-status` answers `ng <ref> df:<check> <path>[:<line>] (<detail>)`, all findings of the ref joined.
- **Approval-gated findings**: a task-branch push rejected only by `approval` findings raises one `push-check-exception` request on the task, listing the findings. Approving it (scope task only) stores one exception per finding fingerprint (secret: rule + blob + line, protected path: path, size: path + blob); the gateway gets them with the next snapshot, and the next push of the same commits passes. A new secret or a different blob needs a new approval.
- **Feedback to the agent**: a task-branch push rejected by checks queues a system message (reason `push.rejected`) with the masked findings and whether an approval was requested. No message while one is undelivered, and at most 3 between two accepted pushes.
- **Accepted push**: closes the task's pending `push-check-exception` requests (`push-accepted`) and resets the message counter.
- **Runtime**: maps `df:secret-scan` to `PUSH_STATUS_REJECTED_SECRET_DETECTED` and the other check reasons to `PUSH_STATUS_REJECTED_BY_CHECK`, keeps "last pushed commit" unchanged and pushes again after the next turn (`contract/README.md`).

```mermaid
sequenceDiagram
  participant R as Runtime
  participant G as Gateway (Git proxy)
  participant C as Control plane
  participant H as Board member
  R->>G: push task branch (after the turn)
  G->>C: RecordPush REJECTED (findings, approval_requested)
  C-->>C: raise push-check-exception, queue push.rejected
  G-->>R: ng refs/heads/factory/task/KEY df:secret-scan ...
  alt agent fixes its commits
    C->>R: Prompt (push.rejected)
    R->>G: push amended commit
    G->>C: RecordPush ACCEPTED
    C-->>C: close request (push-accepted)
  else human approves
    H->>C: approve request (task)
    C->>G: snapshot with exceptions
    C->>R: Prompt (request.decided)
    R->>G: push the same commits
    G->>C: RecordPush ACCEPTED
  end
```

### 11.2 Design and planned extensions

- **Runtime change**: only the remote URL in `Assign` changed; the credential helper is gone.
- **Forwarding**: the gateway maps task → upstream repo and bot credential (both pushed by the control plane), forwards `info/refs`, `git-upload-pack` and `git-receive-pack`, injecting auth. Protocol v2 and partial-clone filters pass through.
- **Push checks (server-side hooks)**: the proxy is the only point every push passes through, so pre-receive checks belong here.
  - *Mechanism:* thin packs reference objects the push doesn't contain, so the gateway keeps a cached bare mirror per repository (rebuildable, on ephemeral or volume storage). Each push is received into a quarantine on top of the mirror, checked, and forwarded upstream only if all checks pass. Rejections go back through `report-status`, so git shows `remote rejected (reason)`. For pushes made by the runtime, the runtime feeds the rejection into the agent's next turn so it can fix the commits.
  - *Built-in checks:* ref rules (below); **secret scanning** of every pushed pack (Kingfisher or similar, live validation off) — the only secret scan, covering pushes by the runtime and by the harness alike, which a scan inside the sandbox couldn't; **commit identity** (author and committer must be the bot, so an agent can't commit as a human); **commit signature** (every task-branch commit must carry the SSH signature of the run's persona, §12).
  - *Configurable per project:* **protected paths** (e.g. `.forgejo/workflows/**`, `CODEOWNERS`; `.dark-factory/**` is the first default glob, §16) — the most important one, because CI runs with secrets and a modified workflow could leak them; size and file-type limits (large files that belong in LFS, binaries); linear history (no merge commits).
  - *Approval-gated rules* can't hold a push open (git would time out). They reject it and open a `push-check-exception` approval request (ADR-0038); once approved for the task, the next push passes.
  - *Plugin extension point:* a `push-check` WIT world executed by the gateway's Wasmtime host. The host gives read-only access to the pushed refs, commits, changed paths and blob contents; the plugin returns allow, reject with reason, or approval required. No network access, no credentials, deterministic. Built-in checks stay native; plugins cover project conventions such as commit message formats (e.g. Conventional Commits, a required `Task: DF-42` trailer).
- **Ref enforcement**: `receive-pack` ref update commands are pkt-lines in front of the packfile. The proxy parses them and allows only the task's branch (non-fast-forward updates only if the branch rewrite policy permits; `receive-pack`'s old-value check provides the lease semantics) and `refs/heads/factory/wip/<key>` (force allowed), rejecting everything else before forwarding. The branch → task mapping comes from the database (ADR-0025).
- **Benefits**: no forge token and no forge egress in the sandbox; audit log of every push; per-task ref enforcement independent of forge features.
- **Costs**: the gateway is in the clone data path (bandwidth), Git protocol details to get right, LFS handled separately.
- **Implementation candidate: [gitoxide](https://github.com/GitoxideLabs/gitoxide)** for parsing — pkt-line decoding (ref commands), pack parsing including deltified objects (quarantine), tree diffs (changed paths for protected paths) and blob reads (secret scanning). Its server-side protocol (`upload-pack`/`receive-pack` serving) is not implemented, but the proxy only parses and forwards. Status as of 2026-10: [`crate-status.md`](https://github.com/GitoxideLabs/gitoxide/blob/main/crate-status.md).
- **Not planned: a restricted `git` CLI in the sandbox.** A `git` replacement exposing only allowed commands (e.g. no `--no-verify`) wouldn't enforce anything: the real binary stays in the image for tools that need it (cargo, pre-commit, Bazel, build scripts), and the agent can write `.git` directly. Enforcement stays here, at the boundary. Nudges such as refusing `--no-verify` go into the harness settings (deny rules or hooks in `Assign.harness.acp.settings_json`).

## 12. Commit signing without keys in the sandbox
Status: **implemented** per persona (`openspec/changes/persona-commit-signing`, [ADR-0063](../docs/adr/0063-generated-per-persona-signing-keys.md)).

- **Not in the proxy:** a signature is part of the commit object, so signing in the proxy would rewrite every pushed commit and change its ID and those of all descendants. The sandbox's branch would then diverge from the remote, and the runtime would have to reset after every push, racing the agent's next commits.
- **At commit time, via a signing service:** Git calls `gpg.ssh.program`, a read-only shim of the runtime image (`/opt/factory/df-git-sign`, which runs `factory-agent git-sign`). The shim sends the commit payload over the runtime socket (`git_sign`); the runtime relays it as `SignRequest` on the agent stream to the signing service in the control plane (`df-agent-channel`), which answers with the SSH signature (`SignResponse`). Commit IDs never change, and it works for commits made by the harness and by the runtime alike. A request is not stored and not sent again after a reconnect: without an answer within 10 s the shim fails and so does the commit, and the agent commits again.
- **Keys are generated by Dark Factory, one Ed25519 key per persona** (ADR-0063; this reverses the earlier "generation stays outside the running system"). The control plane creates the Kubernetes Secret `df-persona-key-<persona id>` (key `id_ed25519`, secret reference `k8s://df-persona-key-<persona id>/id_ed25519`, the instance labels `app.kubernetes.io/name`, `app.kubernetes.io/managed-by` and `app.kubernetes.io/instance`) when a persona is saved, or before the first run of a persona that has none. It reads the Secret into memory for each signature. The database holds only the public key and the fingerprint (`personas.signing_public_key`, `signing_fingerprint`). The Secret is the source of truth: if the database holds another public key (a rotation that failed half way), the service takes over the Secret's key, writes the audit entry `persona.signing_key.reconcile` and publishes `egress_policy` before it signs. A rotation (board member, persona page) replaces the Secret and the columns under a row lock of the persona and writes `persona.signing_key.rotate` with both fingerprints.
- **Guards:** the service signs only a payload of at most 1 MiB that parses as a commit whose author and committer name and email equal the run's persona identity, for a run that has not ended. Every signature (`commit.sign`: persona, run, task, key fingerprint, tree id) and every refusal (`commit.sign_refused`) is audited. The sandbox can request signatures but never obtain the key; a rotation replaces it with one action.
- The signing settings (`gpg.format`, `gpg.ssh.program`, `user.signingKey`, `commit.gpgSign`) are runtime-owned keys; user entries for them stay denied (§7.1). `user.signingKey` carries the public key from `Assign` because Git needs a value; the shim ignores it.
- The Git proxy requires a valid signature of the persona's current key on every commit a task-branch push adds (`df:signature`, §11.1). The gateway gets only the public key.
- **Forge verification is manual:** the persona page shows the public key, its fingerprint and the commit email; a board member registers them on the forge's bot account (how-to: `docs/content/using/verify-persona-commits.md`). Forgejo also needs the key marked verified, which takes a signature over a Forgejo token made with the private key: on an instance that loads the `forgejo` plugin the persona page signs the pasted token in the namespace of the entered Forgejo domain (Forgejo's `DOMAIN`, never `git`) and audits it as `persona.signing_key.forge_verify` with the domain. Registering through the forge plugin and external signers (Vault Transit, a KMS) are in the backlog (DF-153, DF-154).
- Not signed: WIP snapshots and tags. The shim answers `-Y verify` and `-Y find-principals` with an error: signatures are not verified in the sandbox.

## 13. Future option: workspace changes view
Browse a task's repository in the dashboard, including changes the agent hasn't committed yet — current as of the last turn, not continuously.

- **Snapshot per turn:** the runtime pushes the WIP snapshot (§6.5 step 4) after every turn, not only at finalize, alongside the per-turn push of the task branch. Same denylist, same `PushReport`.
- **Isolation from the agent:** the snapshot uses its own index file, creates a commit no local branch points to (`git commit-tree`) and pushes it by hash to the URL (no remote-tracking ref appears). The agent's index, staged/unstaged state, HEAD, branches, reflog and working tree are untouched; its `git status`/`diff`/`log` look the same before and after.
  - Snapshots are taken only at tool-call boundaries: the runtime tracks the harness's tool calls from ACP `session/update` (started → completed/failed) and snapshots only while none is running, so a half-written file is never captured. A mid-turn request ("refresh now") waits for the running tool call to finish, up to a timeout; a snapshot forced by the timeout is marked as possibly incomplete in the UI. Concurrent writes are safe for Git's object store, and the separate index avoids `index.lock` conflicts.
  - Performance: start the snapshot index from a copy of the agent's index (consistent, since Git replaces it atomically) so the stat cache is reused and only changed files are hashed.
  - Unreferenced snapshot commits accumulate; Git's automatic maintenance prunes them, or the runtime runs `git gc` at finalize.
- **One read path — Git:** committed changes are base … task branch, uncommitted changes are task branch … WIP snapshot, and the file browser shows the repository at the WIP snapshot. This works whether or not a sandbox is running and survives a lost PVC.
- **Refresh now:** while a run is active, the UI can ask for an immediate snapshot. The control plane sends a small `SnapshotWorkspace` command over the agent stream; the runtime pushes a snapshot and reports it. No file contents travel over the agent protocol.
- **Reading:** first from the forge through a `repository` capability of the integrations plugin (compare refs, read a file at a ref, list a tree); once the Git proxy exists, from the gateway's cached mirror (§11), which is faster and forge-independent.
- **UI:** a "Changes" view on the task with changed files (committed / uncommitted), unified or side-by-side diffs, a file browser at the snapshot, and the snapshot's turn and time. Read-only and desktop-only: no comments or review on lines — the view links to the pull request, where review happens (ADR-0035, ADR-0036).
- **Caveats:**
  - Per-turn snapshot pushes may trigger CI on forges that run workflows for every branch. Either exclude `factory/wip/*` in workflow filters, or move snapshots to a ref namespace outside branches (e.g. `refs/factory/wip/<key>`) — to verify whether Forgejo accepts pushes to such refs.
  - Workspace content is untrusted: the UI renders files and diffs as escaped text (syntax highlighting server-side), never as HTML or SVG.

## 14. Future option: workspace lifecycle hooks
Script snippets the runtime executes at fixed points of a run, defined in Dark Factory at instance and project scope.

| Phase | When | Typical use |
|---|---|---|
| `workspace-init` | After workspace prepare, only when the workspace was freshly created (first clone, or after "reset workspace") | Install pre-commit, fetch dependencies, warm build caches |
| `run-start` | After workspace prepare on every run, before the harness starts (ACP or built-in loop) | Refresh dependencies, start helper processes |
| `run-end` | After the harness stopped, before finalize (push and WIP snapshot, §6.5) | Stop background processes, remove build junk — reflected in the snapshot |

- **Definition:** inline snippet or a reference to a script in the repository (e.g. `./scripts/df-setup.sh`). Agents can change repository scripts on their task branch, affecting later runs of that task — acceptable because of the next point.
- **Privileges:** hooks run as the harness user with exactly the harness's environment — no access to `/data/runtime`, the mTLS key or anything else only the runtime holds. A hook can't do anything the agent couldn't already do.
- **Execution:** `/bin/sh -c` in the project image, cwd `/data/repo`, the harness's proxy settings (fetches go through the egress allowlist and show up in the live log), plus `DF_TASK_KEY`, `DF_RUN_ID`, `DF_HOOK_PHASE`, `DF_BASE_BRANCH`. Timeout per hook; output and exit code are recorded as transcript events.
- **Failure policy per hook:** `fail` ends the run before the harness starts with a clear reason; `warn` continues. `run-end` hooks are always `warn` — finalize must push regardless.
- **Git hooks** are not set up through lifecycle hooks (e.g. `pre-commit install`, which writes to `.git/hooks` and is ignored because of `core.hooksPath`). Commit hooks are configured directly in Dark Factory (§7.1) and generated by the runtime every run.
- **Turn-based hooks:** in ACP mode, the harness's native hooks (e.g. Claude Code hooks) can already be configured through the harness settings the control plane sends (`Assign.harness.acp.settings_json`). Equivalent turn/tool hooks for the built-in loop are a later addition.
- The run phase `Preparing` covers `workspace-init` and `run-start`; `Finalizing` starts with `run-end`.

## 15. Future option: sidecar services

> Built by the change `sidecar-services` (`openspec/changes/sidecar-services`, after archiving `openspec/specs/sidecar-services`), with deviations from this section: a startup probe instead of a readiness probe; no state across runs (no data mode `task`); proxy settings in every sidecar; defined by `admin` in the UI, with resources optional and instance defaults; repository files mounted from the base branch instead of lifecycle hooks; MCP servers and a shared directory at `/var/factory/shared`; credentials in the purpose text, not in the agent's environment; the per-run policy created before the pod. The reasons are in the change's design, "Deviations from `design/agent-run.md` §15". The text below is the original idea.
Service containers that run next to the agent in the sandbox pod — e.g. a PostgreSQL the agent develops against — defined in Dark Factory per project, so the agent never needs to provision containers itself (no nested containers, ADR-0023).

- **Mechanism:** extra containers in the run's Pod spec (`render_pod`), as Kubernetes native sidecars (init containers with `restartPolicy: Always`). They start before the agent container, a startup or readiness probe gates the start of the runtime, and they stop with the pod at the end of the run.
- **Reachability:** containers of a pod share the network namespace, so the agent reaches a sidecar at `localhost:<port>`. That traffic never leaves the pod: no allowlist entry, no network policy, no proxy. The control plane lists the configured sidecars (name, ports, purpose) in the run's instructions so the agent knows they exist.
- **Definition (project scope, humans only):** name, image, ports, env, resources, probe, data mode. Images come from the project configuration like the sandbox image (ADR-0022); agents can neither add sidecars nor change images — at most request it as a human decision (ADR-0038).
- **Data:** `ephemeral` (default, `emptyDir` — a fresh service each run) or `task` (a directory on the task PVC, `/data/sidecars/<name>`, so state survives across runs of the task and is deleted with the PVC). Schema migrations and seed data run as workspace lifecycle hooks (§14), e.g. a `run-start` hook calling the project's migration command.
- **Credentials:** sidecar services are throwaway development instances; credentials are plain values in the definition and also given to the agent's environment (e.g. `DATABASE_URL`). Real secrets don't belong in sidecars.
- **Isolation:**
  - With Kata, all containers of the pod share one VM: the isolation boundary stays the same, the VM's memory grows by the sidecars' limits.
  - The sidecar is as untrusted as the sandbox: the agent can talk to it freely, and the pod's egress policy applies to it as well. Proxy settings aren't injected into sidecars, so they have no outbound access unless their image honours an explicitly configured proxy.
  - No shared process namespace: the agent can't see sidecar processes or their environment beyond what's configured.
- **Cost:** image pulls and service start-up add to the cold start of every run (accepted, ADR-0022); `task` data mode avoids re-seeding.
- **Logs:** humans see sidecar logs in the UI (read through the Kubernetes API, desktop view); for the agent, a factory tool returning a sidecar's recent log lines — so it can debug e.g. failed queries — is a later addition.
- **Not covered:** services that need their own pod or privileged setup (e.g. a Kubernetes cluster, Docker daemon) — container-based integration tests keep running via Bazel RBE (ADR-0023); and sidecars shared between tasks, which would couple tasks' state.
- **To verify:** native sidecar support in the pod spec with the Kata runtime class (native sidecars are stable since Kubernetes 1.33).

## 16. Future option: repository configuration file
Project settings maintained in the repository as `.dark-factory/config.toml`, activated only after a human approves them in Dark Factory. Decision and rejected alternatives: ADR-0039.

### 16.1 Contents
| Setting | Notes |
|---|---|
| Commit hook commands (§7.1) | Run after instance and project commands |
| Lifecycle hooks (§14) | Failure policy defaults to `warn` |
| Environment variables | Non-secret values only |
| Git config entries (§7.1) | Same denylist as entries made in the UI |
| Project image, sidecars (§15) | Each image must match the instance image allowlist |
| Egress `http-host` entries | Project scope ([`egress.md`](egress.md)); no further approval |
| Cluster targets | By name, from targets an admin defined |

Everything else stays in the UI (and the declarative import, DF-144): credentials, runtime class, security context, service account, node placement, resources, PVC size, budgets, branch rewrite policy, subtask settings, push checks, MCP servers and tool grants, persona settings. Everything the file triggers runs inside the sandbox as the harness user.

**Image allowlist** (instance setting): glob patterns over full image references. `*` matches within one path segment, `**` across segments.

- Applies to all project and sidecar images, from the repository and from the UI.
- Checked when an image is saved in the UI, when a repository version is validated, and again at run provisioning. A non-matching image fails provisioning with a clear reason, so a tightened allowlist takes effect on the next run.
- **Empty allowlist = implicitly open:** with no patterns configured, every image is allowed.

| Pattern | Allows |
|---|---|
| `harbor.example.com/**` | every image of the registry |
| `harbor.example.com/dev/*` | every image directly under `dev/` |
| `harbor.example.com/dev/rust:1.99` | one image and tag |

### 16.2 Format
```toml
version = 1

[image]
ref = "harbor.example.com/dev/rust:1.99"

[env]
CARGO_TARGET_DIR = "/data/cache/cargo-target"

[git.config]
"rebase.autoStash" = "true"

[commit_hooks]
pre-commit = ["lefthook run pre-commit"]

[[lifecycle_hooks]]
phase = "run-start"
run = "./scripts/df-setup.sh"
timeout = "5m"
on_failure = "warn"

[[sidecars]]
name = "postgres"
image = "harbor.example.com/library/postgres:17"
ports = [5432]
env = { POSTGRES_PASSWORD = "dev" }

[egress]
http_hosts = ["crates.io", "static.crates.io", "index.crates.io"]
cluster_targets = ["nativelink"]
```
The schema above is illustrative. Unknown fields are rejected, so a typo fails validation instead of silently dropping a hook. `dark-factory config validate <file>` runs the same validation offline (e.g. in CI).

### 16.3 Activation
```mermaid
stateDiagram-v2
    [*] --> Detected: run provisioning or push event on base branch
    Detected --> Invalid: validation fails
    Detected --> Pending: valid, differs from approved
    Pending --> Approved: human approves effective diff
    Pending --> Superseded: newer version detected
    Pending --> Rejected: human denies
    Approved --> [*]: used by runs provisioned afterwards
```
- The control plane reads the file through the forge plugin at the project's base branch from the database. It never reads it from the forge's default-branch setting, a task or parent branch, or the PVC. Symlinks, LFS pointers and submodule entries are rejected, and the size is capped.
- A pending, invalid or rejected version never blocks runs: they use the last approved version (or database settings only if none was ever approved). If the forge is unreachable, the last approved version is used.
- The approval request (`project-config`, ADR-0038) belongs to the project, not a task, and shows the diff of the effective settings. The run record stores the config version a run used.
- Self-protection: `.dark-factory/**` is the first default protected glob of every project (§11, mode `approval` by default), no longer always rejected, so an agent can prepare `.dark-factory/Containerfile` for image builds (ADR-0060) through an approved push. A project can change the mode or remove the glob. The file is still activated only through the approval request above, so removing the glob does not bypass it.
- Layering: instance → project (database) → approved repository config → task. List entries add up; for single values the later layer wins; runtime-owned Git keys can't be overridden. The project page shows the effective configuration with the source of every value.

### 16.4 Per-task selection
| `repo_config` | Effect |
|---|---|
| `approved` (default) | Last approved version |
| `ignore` | Database settings only, e.g. while the approved config breaks runs |
| `ref` | Version at a commit the human picks at task creation, resolved to a SHA and pinned; the form shows the effective diff, creating the task counts as approval for its subtree |

Resolved like the subtask settings of ADR-0034: the task's own value, else the nearest ancestor's, else `approved`. Humans set any value without an extra permission; agents creating subtasks may only set `ignore`.

Configuration from the base branch can be ahead of or behind the code on an older task branch, e.g. a hook calling a command the branch doesn't have yet. `warn` as the default failure policy and `ref` for testing cover this.

## 17. Open questions
- Separate UIDs for runtime and harness to protect `/data/runtime` and `.git/config` within the sandbox.
- Keep-alive window length for `AwaitingInput` (responsiveness vs resource use).
- [gitoxide](https://github.com/GitoxideLabs/gitoxide) instead of the Git CLI for the runtime's own operations (prepare, push, WIP snapshot): no hooks or config-triggered programs by construction, typed errors. Blocked as of 2026-10 by missing push and partial-clone (promisor) support; revisit when both exist. Until then a mixed setup would put two Git implementations on one repository, and the runtime would have to read whatever format the agent's `git` writes (index versions, extensions, reftable).
