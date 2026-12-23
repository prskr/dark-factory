---
title: Sandbox filesystem isolation
weight: 4
---

The sandbox runtime and the harness run as the same user in one container. Without further
protection, a prompt-injected harness could read the runtime's private key, rewrite the transcript
outbox, signal the runtime or change the system directories of the project image. The runtime
therefore starts every harness inside a Landlock domain, a kernel feature that restricts a process
and everything it starts without privileges. The runtime itself stays outside the domain. This holds
with `sandbox.landlock: enforce` (the default); [`disabled`](#opting-out) gives it up.

## Threat model

| The harness could otherwise | What stops it |
| --- | --- |
| Read `/run/factory/tls/tls.key` and impersonate the sandbox towards the control plane | No access to the TLS directory; the harness reads a copy of the public CA certificate only |
| Rewrite the outbox in `/data/runtime` and with it the transcript the control plane receives | No access to `/data/runtime` |
| Signal, trace or read the memory of the runtime | Landlock signal scoping, ptrace and `/proc/<pid>/mem` access across the domain are refused |
| Modify system directories (`/usr`, `/etc`, `/opt`) of the project image | Read and execute only |
| Run unrestricted after a failed setup | The wrapper exits before it starts the command; there is no best-effort mode |

Network access is not part of this: [NetworkPolicy and the egress gateway](egress-gateway.md) cover
it.

## How the harness is started

```mermaid
flowchart LR
  R["factory-agent run<br/>(unrestricted)"] -- "starts" --> W["factory-agent sandbox -- adapter…"]
  W -- "applies the domain, exec" --> H["Harness adapter<br/>(inside the domain)"]
  H --> T["Shell tools, MCP server,<br/>project toolchains"]
  H -. "runtime socket" .-> R
```

The runtime starts the adapter command of the run (the harness image's adapter or the project's own)
as `factory-agent sandbox -- <command>`. The subcommand builds the rules, applies them to itself and
replaces itself with the command, so the harness and all its descendants inherit the domain. If any
step fails, it prints the reason to stderr and exits with status 125 without running the command;
the run then ends `FAILED`.

## Ruleset

The rules follow the directory layout of the runtime (`DF_DATA_DIR`, `DF_RUN_DIR`, `DF_TLS_DIR`,
defaults below). Every other path is denied.

| Path | Access |
| --- | --- |
| Every top-level directory of `/` that is not a symlink, except those containing the data, run and TLS directories (`/data`, `/run`) | Read files, read directories, execute |
| `/data/repo` (workspace), `/data/home` (`$HOME`), `/tmp`, `/dev` | All filesystem rights of Landlock ABI 6 |
| `/var/factory/shared`, only when the pod mounts the [sidecars'](../using/sidecars.md) shared directory there | All filesystem rights of Landlock ABI 6 |
| `/run/factory/ca/` | Read files, read directories |
| Everything else, including `/data/runtime`, `/run/factory/tls` and the rest of `/run/factory` | None |

Consequences:

- A toolchain in any top-level directory (`/usr`, `/opt/go`, `/usr/local`, `/home/dev`) works without
  configuration. The rules come from the root directory listing at the start of each run, not from a
  list of system directories.
- A tool that writes outside `/data/repo`, `/data/home`, `/tmp` and `/dev` (for example `~/.npm` with a
  `HOME` other than `/data/home`, or `/var/tmp`) fails with `Permission denied`. Point such caches
  into `/data/home` or `/tmp` in the project image. The system prompt of every run names the
  writable directories.
- The non-default `DF_DATA_DIR` and `DF_RUN_DIR` move the grants with them.

### Symlinks and aliases

Landlock binds a rule to the inode its path resolves to, so the runtime treats links with care.

- **Top-level symlinks** (`/bin` to `usr/bin`, `/var/run` to `/run`) get no rule. `/bin/sh` still
  works because it resolves into `/usr`; `/var/run` grants nothing under `/run`.
- **Unreadable top-level directories** (`/lost+found`, a `0700` `/root` of the project image) that
  the sandbox user can't open for lack of permission get no rule: file permissions already deny
  them, and without a rule so does Landlock. Any other failure to open a top-level directory, and
  any failure on the writable roots or the CA directory, stops the wrapper with status 125.
- **Writable roots** (`/data/repo`, `/data/home`) must be real directories with no symlink in their
  path. Otherwise the wrapper exits with status 125 and the run ends `FAILED`. This catches a link
  left on the task volume by an earlier unrestricted run, such as `/data/home` pointing at
  `/data/runtime`. Symlinks inside the writable directories (a Bazel `bazel-bin` link into the
  cache) work, and stay confined to the granted directories.
- **The outbox directory** `/data/runtime` is written by the runtime itself, so a link there would
  redirect the runtime's writes into the writable home. When the runtime starts, before it creates
  anything below `/data` or opens the outbox, it treats `/data/runtime` like a writable root: if it
  is a symlink or has one in its path, the runtime exits and the run fails. Symlinks inside it
  (a segment replaced by a link) are removed; only the link goes, never its target.
- **Hard links** into `/data/runtime` that an unrestricted run left in the workspace or home would
  give write access to the outbox. At the same point the runtime replaces every file below
  `/data/runtime` that has more than one link with a copy.

### CA certificate

cert-manager's CSI driver rotates the TLS directory by giving `ca.crt` a new inode on every renewal,
so a rule on the file would break at the first renewal, and a rule on the directory would expose
`tls.key`. The runtime copies `ca.crt` to `/run/factory/ca/ca.crt` at startup and on every
reconnect (it reloads the TLS files then), through a temporary file and a rename. The harness reads
the copy: `NODE_EXTRA_CA_CERTS` and the workspace's `http.<proxy URL>.sslCAInfo` point at it.

## Signals, sockets and the environment

- **Scoping.** The domain scopes signals and abstract Unix sockets. The harness can't send signals
  to the runtime or to processes outside the domain, and can't connect to abstract sockets created
  outside it. Landlock also refuses `ptrace` and `/proc/<pid>/mem` access across the domain. The
  runtime can still signal its child, the harness. The pathname socket `/run/factory/runtime.sock`
  stays reachable, so the factory tools work.
- **Environment.** The harness does not get the runtime's own variables: every `DF_*` variable
  is removed (by the wrapper, or by the runtime itself with `sandbox.landlock: disabled`)
  except `DF_RUNTIME_SOCK`, `DF_RUN_DIR` and `DF_LOG_FORMAT`, which the MCP server needs, and
  `DF_HARNESS_CA_FILE`, a harness variable the control plane sets in `Assign` (the instance CA
  file the Mistral Vibe image's interpreter reads). Variables of the
  project image and of the run stay, so toolchain variables like `PATH` or `JAVA_HOME` keep working.
  None of the removed variables is a secret.
- **Descriptors.** The harness inherits stdin, stdout and stderr only.
- **Privileges.** `no_new_privs` is set (the pod spec sets it as well).

## Kernel requirements

The runtime needs Landlock ABI 6: Linux 6.12 or newer with `landlock` in the kernel's LSM list. The
domain uses exactly the rights and scopes of ABI 6 on every kernel; newer kernels add no rights that
could cut off the runtime socket.

| Runtime class | The kernel that counts |
| --- | --- |
| runc (default) | The node's kernel: Linux 6.12 or newer, `landlock` in the LSM list |
| Kata Containers | The guest kernel. Landlock is enabled in the stock guest kernel since Kata 3.32.0 |

### Checking a cluster

The first command prints the kernel version and the LSM list of a node (runc). The debug pod mounts
the node's filesystem at `/host`; the LSM list is only visible if the node has securityfs mounted:

```bash
kubectl debug node/<node> -it --image=busybox -- \
  sh -c 'uname -r; cat /host/sys/kernel/security/lsm'
```

For Kata, check the guest instead: run a pod with the runtime class in the sandbox namespace and
read the same files inside it. Its `uname -r` is the guest kernel; the LSM list shows only if
securityfs is mounted in the guest (`mount -t securityfs` needs privileges the pod does not have).
The namespace enforces the Pod Security level `restricted`, so the pod sets the security context
that level requires (busybox runs as root otherwise). Replace `<sandbox namespace>`
(`sandboxNamespace.name`, default `dark-factory-sandboxes`) and `<runtime class>`
(`sandbox.runtimeClassName`):

```bash
kubectl -n <sandbox namespace> run landlock-check --rm -it --restart=Never --image=busybox \
  --overrides='{
    "spec": {
      "runtimeClassName": "<runtime class>",
      "securityContext": {
        "runAsNonRoot": true, "runAsUser": 1000, "runAsGroup": 1000,
        "seccompProfile": {"type": "RuntimeDefault"}
      },
      "containers": [{
        "name": "landlock-check",
        "image": "busybox",
        "stdin": true, "tty": true,
        "command": ["sh", "-c", "uname -r; cat /sys/kernel/security/lsm"],
        "securityContext": {
          "allowPrivilegeEscalation": false,
          "capabilities": {"drop": ["ALL"]},
          "runAsNonRoot": true, "runAsUser": 1000,
          "seccompProfile": {"type": "RuntimeDefault"}
        }
      }]
    }
  }'
```

An output that lists `landlock` and a version of 6.12 or newer means the kernel supports the
domain. A missing list proves nothing either way; the run test below does.

Before it writes the harness files, the runtime probes the kernel. If the ABI is below 6, it does not
start the harness, emits a `sandbox.landlock_unavailable` notice (`Landlock ABI 5 found, 6 required`
or `Landlock is not available in this kernel`, each followed by the opt-out hint) and ends the run
`FAILED`. A run is the quickest check of a cluster: if it starts, the kernel supports the domain.

## Opting out

Set `sandbox.landlock: disabled` in the Helm values (default `enforce`; no other value is accepted)
to run without the domain, for example on nodes whose kernel can't be upgraded:

```yaml
sandbox:
  landlock: disabled
```

The setting is instance-wide; there is no per-project switch. With `disabled`:

- the runtime starts the harness directly and logs the warning
  `Landlock disabled by instance configuration; harness runs unrestricted` at the start of every run;
- the system prompt no longer names the writable directories;
- the harness can read the TLS private key, write the outbox, signal the runtime (same user) and
  modify whatever file permissions allow. The runtime's own `DF_*` variables stay hidden from it.

The control plane passes the value to every sandbox pod as `DF_LANDLOCK`
(see the [runtime reference](../reference/sandbox-runtime/configuration.md)).

## Session state of a read-only workspace

A run with a [read-only workspace](../architecture/agent-runs.md#read-only-workspaces) has no
volume. The runtime packs the harness session files into the `RunReport` when the run ends and
restores them in the next run. This is runtime code outside the domain working on files the harness
controls (it can plant symbolic links, FIFOs, hard links and huge or sparse files, and race a
background process against the packing), so it follows fixed rules. The control plane never reads
the archive.

**Packing**, after the harness has stopped:

- The harness runs as the leader of its own process group, and the runtime kills the group before it
  packs (best effort: a process that left the group itself can still run, so the rules below do not
  rely on it).
- Only the directories of the harness profile below `HOME` are read (`.claude/projects` for Claude
  Code, `.local/share/opencode` for OpenCode, `.vibe/logs/session` for Mistral Vibe). The runtime
  validates each declared directory on the raw string: no leading `/`, no empty, `.` or `..`
  component. An invalid one fails the run before the harness starts.
- It works on file descriptors, never on paths: every directory is opened from its parent
  descriptor with `O_NOFOLLOW`, every file with `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY`. A symbolic
  link fails to open and a FIFO does not block. Type and link count come from `fstat` on the open
  descriptor: directories and regular files with one link are packed; symbolic links, hard-linked
  files, devices, FIFOs and sockets are left out, and one notice
  `harness.session_state_skipped` names how many.
- A file is read through its reported size: one that shrinks while it is read ends packing with an
  empty archive and the same notice, naming the file. A sparse file of any size is not read when it
  does not fit.
- Limits: 64 MiB of uncompressed tar stream (headers, padded data and end blocks), 10,000 entries
  and 8 MiB compressed. Above one of them the archive is empty and the notice
  `harness.session_state_too_large` names the size; the control plane then drops its state.
- Entries carry mode bits only (`0600` files, `0700` directories), no owner and no times.

**Restoring**, once, before the harness starts, only when none of the declared directories exists
below `HOME` (a fresh volume):

- The archive is refused above 8 MiB, and a zstd frame that declares a window above 8 MiB (exactly
  8 MiB is fine) is refused before it is decoded. The whole decompressed stream, PAX and GNU
  long-name headers included, is capped at 65 MiB; at most 10,000 entries are read.
- Each entry must be a regular file or a directory with a relative path without an empty, `.` or
  `..` component, below a declared directory. Symbolic links, hard links, devices and anything
  else fail the whole restore.
- Directories and files are created from the `HOME` descriptor with every component opened with
  `O_NOFOLLOW`, files with `O_CREAT | O_EXCL`. A symbolic link above or at a declared path is not
  written through.
- A failed restore removes what it wrote (by descriptor, without following links), adds the notice
  `harness.session_restore_failed` with the reason and starts a new session with the summary instead
  of calling `session/load`.

## Skills

[Skills](../using/skills.md) the control plane delivers are written by board members (or ship with
Dark Factory) and are trusted. Skills in the repository are untrusted input like `AGENTS.md`: the
runtime never hides or removes them and only warns when one has the name of a delivered skill.

The runtime owns the harness's skill directories below `HOME`. Before it starts the harness it
checks that `HOME` is a real directory without a symlink in its path (also with Landlock disabled),
and removes and writes the skill directories with operations relative to a directory descriptor that
open every component without following links. A link the agent planted at a skill directory or at
one of its parents is removed as a link; its target stays unchanged. Modes change only on
directories the runtime opened that way, never on files or links, so a planted link or hard link
cannot make the runtime change another file. Skill files and directories are written read-only; the
harness runs as the same user and can change the modes, so this is a signal and not a barrier, and
the next run replaces the directory anyway.

## Sidecars

[Sidecars](../using/sidecars.md) are containers an admin adds to a project's run pods. Treat a
sidecar as untrusted as the sandbox: the agent controls it through its ports (a browser runs any
script the agent asks for).

- **Isolation.** A sidecar runs as user 1000 without privilege escalation, with all capabilities
  dropped and the `RuntimeDefault` seccomp profile. It mounts no runtime or harness image, no
  certificate, no `/run/factory`, no task volume and no service account token, and shares no process
  namespace with the agent. Landlock does not apply inside it.
- **One identity at the gateway.** All containers of a pod share one IP, so a sidecar has the
  agent's identity at the egress proxy, the Git proxy (it can push to the task branch) and the model
  and MCP endpoints. It gains nothing the agent doesn't have, but a malicious image gets the task's
  powers. Choose images with care and pin them by digest.
- **Browser pages.** A page a browser sidecar loads can send requests to `localhost` ports, such as
  the agent's development server. Browser rules limit what the page reads, not what it sends. The
  egress rules limit which sites load.
- **Tool permissions are not a boundary.** The agent reaches every sidecar port from its shell,
  whatever tools its harness offers. The boundary is what the sidecar can do: no credentials and the
  task's egress rules.
- **Network policy before the pod.** The run's `NetworkPolicy` exists before any container starts;
  when the network plugin enforces it is described under
  [Egress gateway](egress-gateway.md). Dark Factory renders Kubernetes `NetworkPolicy` objects
  only.
- **Files from the repository** come from one commit of the project's base branch, never from a task
  branch or the working copy, and files matching a hidden path are refused. Dark Factory does not
  control how changes reach the base branch: whatever the project lets onto it (a review, a bot,
  auto-merge) is what its sidecars load.
- **Listeners of the harness.** The runtime listens on no TCP port. Whether a harness listens on a
  loopback port has not been verified. If it does without authentication, a sidecar, or a page its
  browser loads, could drive the harness. Weigh this before you add sidecars to a project whose
  personas use [OpenCode](../using/opencode.md), which may start an internal HTTP server.
- **Not verified with Landlock or Kata.** The end-to-end tests run sidecars with runc and on a
  kernel without Landlock ABI 6.

## Image builds

A project can build its project image from `.dark-factory/` of its repository ([operator
guide](../operations/image-builds.md)). The Containerfile of that directory is code from the
repository, so the build is kept away from what the factory protects:

| Concern | What holds |
| --- | --- |
| Who starts a build | Only a board member. A push, a merge or an agent never starts one. |
| How an agent changes the Containerfile | Through a push to its task branch, which the Git proxy holds as a change to the protected path `.dark-factory/**` until a board member approves it ([push checks](git-proxy.md#push-checks)); the change reaches the base branch only through the pull request. A project that removes the glob accepts that its agents change the file without approval. |
| Credentials in the build | The builder container gets only the context: no Secret, no service account token. Only the pusher, which starts after the builder succeeded, mounts the push Secret. |
| What the build can reach | A build pod runs in the build namespace under a NetworkPolicy: no ingress; egress to DNS, to the internet and to listed in-cluster destinations only. The cloud metadata and link-local ranges and the cluster's pod and service ranges (`buildNamespace.excludedCidrs`) are blocked. `RUN` steps can reach any public host. |
| The control plane in the build namespace | Pods, pod logs, ConfigMaps and events, and `get` on the push Secret by name (`resourceNames`): build retention reads the push credential once per scan to delete replaced images, holds it in memory and never logs it. No other Secrets, no `pods/exec` or `pods/attach`. |
| The built image | Pushed under the operator's registry prefix, pinned by digest at provisioning. Runs use it under the same confinement as any project image. |

## Limits

- The runtime process is unrestricted: it needs the rotated TLS key, the outbox and the workspace.
- The root filesystem of the sandbox stays writable for the runtime. Only the harness tree is
  confined.
- Landlock has no permissive mode and no network rules here. A project whose tools need other
  writable paths sees `Permission denied` from the tool, not a Dark Factory message.
