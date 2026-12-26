---
title: Sidecar services
linkTitle: Sidecars
weight: 13
---

A sidecar service is a container that runs next to the agent in the run's pod, for example a
database or an identity provider for the application the agent works on. The agent reaches it at
`localhost`; the run instructions name each sidecar, its ports and its purpose. A run uses the
sidecars its project had when the run was created.

For their resources and the sandbox quota see
[Sandbox nodes and resources](../operations/sandbox-nodes-and-resources.md#sidecars).

## Define sidecars

Users with the role `admin` define a project's sidecars on the **Sidecars** tab of its settings page
(`/projects/<key>?tab=sidecars`); other users don't see the tab. A project has up to 5.

The tab lists each sidecar with its image, ports and the requests and limits its container gets
(**instance defaults** marks a sidecar without own values), and the sum of them, which every task
run's pod needs on top of the agent. Sidecars start in the order of the list; **Move up** and
**Move down** change it. **Delete** asks first. Runs that are already active keep their sidecars.

**Add sidecar** and **Edit** open the sidecar's page:

| Group | Fields |
| --- | --- |
| Container | Name (also the MCP server name; not `agent`, `factory`, `ext` or `new`), image, command and arguments (one per line; `$(NAME)` expands a variable of the container), environment variables. Variables are stored and shown as plain text: use development values, never secrets. |
| Network | Ports, unique across the project's sidecars. Listen on all interfaces (`0.0.0.0`): the start probe connects to the pod IP. |
| Resources | CPU and memory requests and limits and an ephemeral storage request, but no ephemeral storage limit: the kubelet applies the sum of these limits to the whole pod. An empty field uses the instance default. |
| Start | Start probe (TCP, HTTP or none; by default TCP on the MCP port, else on the first port), start timeout, scratch path and scratch size limit. |
| Files | [Files from the repository](#files-from-the-repository). |
| Agent | Purpose, shown to the agent; **MCP server** with its port and path; **Shared directory** at `/var/factory/shared`. |

Saving shows a hint when the image has no digest, and a warning when a file entry matches a
[hidden path](hidden-paths.md) of the project.

While a task's run has its pod, the task page lists the sidecars and shows their
[logs](tasks.md#sidecar-logs).

## Example: a browser with Playwright MCP

The agent starts the application it works on in its own container and drives a headless browser
against it at `localhost`. Create a sidecar:

| Field | Value |
| --- | --- |
| Name | `playwright` |
| Image | `mcr.microsoft.com/playwright/mcp:v0.0.88@sha256:e2b408bd18452f9fcdbdda0d00c8377c430aaa6525cdc647e06557e4ec240fd3` |
| Arguments | `--isolated`, `--host`, `0.0.0.0`, `--port`, `8931`, `--proxy-server=$(HTTPS_PROXY)`, `--output-dir`, `/var/factory/shared`, one per line |
| Ports | `8931` |
| Limits | memory `2Gi` |
| MCP server | port `8931`, path `/mcp` |
| Shared directory | on |
| Purpose | `Headless browser for the app you run. It saves screenshots below /var/factory/shared.` |

- The image already starts headless Chromium with `--no-sandbox`, which the
  [pod's restrictions](#what-a-sidecar-may-do) require; the arguments only add to that.
- `--host 0.0.0.0` lets the start probe reach the server. The agent calls it as `localhost:8931`;
  that the server's host check admits this name has not been verified in a sidecar pod.
- `--proxy-server` passes the proxy to the browser, on the assumption that Chromium does not read
  the proxy variables and loads pages on `localhost` directly. None of this has been verified in a
  sidecar pod.
- A browser needs its own memory limit: the instance default (1Gi) can get it killed. What a
  sidecar doesn't set comes from the
  [instance defaults](../operations/sandbox-nodes-and-resources.md#sidecars), which never
  contradict its own values.
- The image is over 1 GB: the first run on a node waits for the pull.

A run then works like this:

1. The agent starts the application, for example on port 3000.
2. It calls the tools of the MCP server `playwright`: `browser_navigate` to
   `http://localhost:3000`, then `browser_take_screenshot` without a file name.
3. The tool answers with the path of the image below `/var/factory/shared`. The agent passes it, as
   an absolute path, to [`write_artifact`](artifacts.md), and you see the screenshot in the task.

To upload a file in the browser, the agent puts it below `/var/factory/shared` first.

## Example: PostgreSQL

| Field | Value |
| --- | --- |
| Name | `postgres` |
| Image | `docker.io/library/postgres:17-alpine`, pinned with its digest |
| Environment | `POSTGRES_PASSWORD=dev`, `POSTGRES_DB=app`, `PGDATA=/var/lib/scratch/pgdata` |
| Ports | `5432` |
| Scratch path | `/var/lib/scratch` |
| Files | `dev/db-init` mounted at `/docker-entrypoint-initdb.d` |
| Purpose | `Database of the app at localhost:5432, database app, user postgres, password dev.` |

`PGDATA` must be a subdirectory of the scratch path: the path itself belongs to root, and `initdb`
cannot change its mode. The default TCP probe passes only after the init scripts ran, because the
image listens on no TCP port before that. Agents learn connection details from the purpose text;
Dark Factory sets no variables such as `DATABASE_URL` in the agent's environment.

## How sidecars run

- **Start.** Sidecars start one after another, in the order of the list, and the agent starts after
  the last start probe passed. A sidecar has its start timeout (10 to 300 seconds, default 120) to
  pass. The connect deadline of a run with sidecars grows by the sum of their start timeouts plus
  30 seconds. A sidecar that exits before the agent started, or that fails its probe, ends the run
  with its name in the reason ([Troubleshooting](../operations/troubleshooting.md#a-task-does-not-start)).
  Later the kubelet restarts it and the run goes on.
- **No state.** Every run starts every sidecar from its image. The scratch path, if set, is an empty
  directory in each run. A run ends when a scratch directory grows above its scratch size limit: the
  kubelet evicts the pod and the run ends as a lost sandbox ([Troubleshooting](../operations/troubleshooting.md)).
- **Ports.** All containers of the pod share one network: a sidecar's ports are taken for the
  agent's own servers. Nothing outside the pod can reach them.
- **Task runs only.** [Chats](chats.md) get no sidecars.

## Network access

Every sidecar gets the agent's proxy variables (`HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`), so it
reaches the hosts the task may reach, through the same proxy. Its requests show in the task's
[network traffic](network-access.md#network-traffic-page), which cannot tell them from the agent's, and a denied host raises a
[network access request](network-access.md). A browser asks for every host a page loads from, so
expect more requests than from an agent alone. Without the proxy a sidecar has no way to the
internet.

## Shared directory

Sidecars with **Shared directory** on and the agent see the same directory at `/var/factory/shared`,
under the same path, and both can write to it. It is empty at the start of a run and gone after it.
[`write_artifact`](artifacts.md) accepts files from it, up to 8 MiB and within the limits of
artifacts (an image up to 3.75 MiB): screenshots and PDFs fit, browser traces and videos often
don't.

## What a sidecar may do

A sidecar runs like the agent: as user 1000, without privilege escalation and with all capabilities
dropped. An image that needs root exits, and the run ends with its name. A sidecar gets no factory
credential, certificate or task volume. It is as untrusted as the agent, who can make it do whatever
its ports allow; see
[Sandbox filesystem isolation](../security/sandbox.md#sidecars). Only admins choose images.

## MCP servers and `.mcp.json`

A sidecar with **MCP server** set is registered with every harness under the sidecar's name, next to
the factory tools. A Claude Code project can instead keep an entry in the repository's `.mcp.json`
that points at `http://localhost:<port>/mcp`. Use one of the two for a sidecar: with both, the
harness has two servers of the same name. Permissions on a sidecar's tools are guidance only, since
the agent can call the port from its shell.

## Replace a `compose.yml`

| compose | sidecar |
| --- | --- |
| `image`, `entrypoint`, `command`, `environment` | Image, command, arguments, environment variables |
| A bind-mounted file or directory of the repository | A [file entry](#files-from-the-repository) |
| `healthcheck` with `depends_on` | Start probe and the order of the list |
| Published ports | Ports; the agent uses `localhost` |
| Named volumes | Not available: sidecars keep no state. Seed data with init scripts or from the agent |
| `privileged`, host networking, a Docker socket | Not available |

## Files from the repository

A service often needs configuration that lives in the repository. A sidecar's **file entries** mount
such files into its container. Each entry has:

| Field | Meaning |
| --- | --- |
| path | A file or directory in the repository, relative to its root |
| mount | The absolute path in the sidecar |
| executable | Mode `0555` instead of `0444` for all files of the entry |

A file is mounted at the mount path itself. A directory keeps its layout below the mount path.

### Examples

Dex reads one configuration file:

| path | mount | executable |
| --- | --- | --- |
| `dev/dex.yaml` | `/etc/dex/config.yaml` | no |

Start it with the arguments `dex serve /etc/dex/config.yaml`.

PostgreSQL runs the scripts in `/docker-entrypoint-initdb.d` when it initializes its database:

| path | mount | executable |
| --- | --- | --- |
| `dev/db-init` | `/docker-entrypoint-initdb.d` | no |

The PostgreSQL entrypoint runs an executable `*.sh` file and sources one that is not executable, so
an `exit` in a sourced script ends the entrypoint. The repository's file mode is not carried over:
set **executable** for scripts that must run on their own.

### What a sidecar gets

- **The base branch only.** The files are read from the tip of the project's base branch when the run
  is provisioned for the first time, and every later attempt of that run reads the same commit. A
  change on a task branch or in the agent's working copy does not reach a sidecar; a change merged
  into the base branch reaches the next run.
- **Read-only.** A sidecar cannot write to the mount.
- **A mount hides** what the image has at that path. Mounting a directory onto
  `/docker-entrypoint-initdb.d` hides the image's scripts there.
- **Limits** per run, over all sidecars: 200 files and 900 KiB.
- **No symlinks or submodules**, and no file that matches one of the project's
  [hidden paths](hidden-paths.md): the agent controls what runs in a sidecar, so it could read it.

Sidecar files are configuration, not secrets: a secret checked into the repository reaches the
sidecar like any other file, and the agent can reach it through the sidecar. Whatever your project
lets onto its base branch (a review, a bot, auto-merge) is what its sidecars load.

A run whose files cannot be read ends `provisioning_failed` before its pod is created; see
[Troubleshooting](../operations/troubleshooting.md#a-task-does-not-start).
