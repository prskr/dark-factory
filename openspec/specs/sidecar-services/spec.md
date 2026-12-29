# sidecar-services Specification

## Purpose

Sidecars are service containers an admin defines for a project, such as a headless browser with an MCP server or a database to test against. Every task run starts them next to the agent in its sandbox pod, reachable at `localhost`, without state from earlier runs, behind the same egress policy as the agent. This capability covers their definition, the start gate and start failures, files from the base branch, the shared directory, isolation, the run instructions and the sidecar logs.

## Requirements

### Requirement: Sidecar definition
Users with the `admin` role SHALL create, edit, reorder and delete up to 5 sidecars per project, each with name, image, command and args, ports, env, resources, start probe (`tcp`, `http` or `none`), start timeout, scratch path and size limit, purpose (at most 500 characters), MCP endpoint, shared directory (default off) and repository files. Every change SHALL be audited. Board members without `admin` and agents SHALL have no way to create or change sidecars.

#### Scenario: Playwright sidecar
- **WHEN** an admin adds sidecar `playwright` to project `DF` with image `mcr.microsoft.com/playwright/mcp@sha256:…`, port 8931, MCP endpoint on 8931 with path `/mcp`, requests `500m`/`1Gi`, limits `2`/`2Gi` and shared directory on
- **THEN** the sidecar is stored, listed on the Sidecars tab of `DF`, and an audit entry names the change

#### Scenario: Image without digest
- **WHEN** an admin enters image `postgres:17` without a digest
- **THEN** the form shows the hint "Pin a digest (postgres:17@sha256:…) so every run uses the same image." and saving succeeds

#### Scenario: Sixth sidecar
- **WHEN** project `DF` has 5 sidecars and an admin adds another
- **THEN** the form shows a validation error and nothing is stored

#### Scenario: Board member without admin
- **WHEN** a user with only `board-member` posts a new sidecar for project `DF`
- **THEN** the request is refused with `403` and nothing is stored

### Requirement: Sidecar names, ports and MCP endpoint
A sidecar name SHALL be a DNS label of 1–40 characters, unique in the project, and not `agent`, `factory` or `ext` (the gateway MCP server of `iter4-mcp-gateway`) or `new` (the address of the page for a new sidecar). Ports SHALL be TCP ports 1–65535, at most 8 per sidecar, unique across the project's sidecars. An MCP endpoint SHALL name one of the sidecar's ports and a path starting with `/` (default `/mcp`); its transport is Streamable HTTP.

#### Scenario: Reserved name
- **WHEN** an admin saves a sidecar named `agent`
- **THEN** the form shows the validation error "agent is reserved. Choose another name; agent, factory and ext name parts of every run." at the name and nothing is stored

#### Scenario: Name of the new sidecar page
- **WHEN** an admin saves a sidecar named `new`
- **THEN** the form shows the validation error "new is the address of the page for a new sidecar. Choose another name." at the name and nothing is stored

#### Scenario: Port used by another sidecar
- **WHEN** project `DF` has sidecar `postgres` with port 5432 and an admin saves sidecar `pg2` with port 5432
- **THEN** the form shows the validation error "Port 5432 is used by sidecar postgres." and nothing is stored

#### Scenario: MCP port not among the ports
- **WHEN** an admin sets the MCP endpoint port to 9000 on a sidecar whose ports are 8931
- **THEN** the form shows the validation error "Use one of the sidecar's ports: 8931." at the MCP port

### Requirement: Sidecar resources
A sidecar MAY set CPU and memory requests and limits and an ephemeral storage request, but no ephemeral storage limit; each missing value SHALL come from `sandbox.sidecarDefaultResources`, and the form SHALL show the instance defaults as placeholders of empty resource fields. A CPU or memory request SHALL be at most its limit.

#### Scenario: Sidecar without resources
- **WHEN** an admin saves sidecar `postgres` without requests and limits and the chart defaults apply
- **THEN** it is stored, and its container in later pods has requests `100m`/`128Mi` and limits `1`/`1Gi`

#### Scenario: Own memory limit
- **WHEN** sidecar `playwright` sets only a memory limit of `2Gi`
- **THEN** its container gets the memory limit `2Gi` and the other values from `sandbox.sidecarDefaultResources`

#### Scenario: Request above limit
- **WHEN** an admin saves a sidecar with memory request `4Gi` and limit `2Gi`
- **THEN** the form shows the validation error "The request is above the limit of 2Gi." at the memory request

#### Scenario: Ephemeral storage request above the scratch size limit
- **WHEN** an admin saves sidecar `postgres` with ephemeral storage request `3Gi`, a scratch path and scratch size limit `2Gi`
- **THEN** it is stored, because the request also covers the writable layer and the logs

### Requirement: Sidecar scratch size limit
A sidecar with a scratch path MAY have a scratch size limit, a Kubernetes quantity above zero. It SHALL limit the scratch directory only. Without it, the scratch directory SHALL have no size limit. A scratch size limit without a scratch path SHALL be refused.

#### Scenario: Scratch directory with a size limit
- **WHEN** an admin saves sidecar `postgres` with scratch path `/var/lib/scratch` and scratch size limit `2Gi`
- **THEN** it is stored, and the sidecar's page shows both values again

#### Scenario: Size limit without a scratch path
- **WHEN** an admin saves sidecar `playwright` with scratch size limit `512Mi` and no scratch path
- **THEN** the form shows the validation error "Set a scratch path, or leave this empty." at the scratch size limit and nothing is stored

#### Scenario: Invalid size limit
- **WHEN** an admin saves a sidecar with a scratch path and scratch size limit `0` or `lots`
- **THEN** the form shows the validation error "Use a Kubernetes quantity above zero such as 1Gi." at the scratch size limit and nothing is stored

### Requirement: Sidecar env
Env names SHALL be C identifiers; `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`, `http_proxy`, `https_proxy` and `no_proxy` SHALL be rejected, because every sidecar gets the agent's proxy settings. The form SHALL say that env values are plain text, not for secrets ("Values are stored and shown as plain text. Use development values only, never secrets.").

#### Scenario: Proxy variable in env
- **WHEN** an admin adds env `HTTPS_PROXY` to a sidecar
- **THEN** the form shows the validation error "HTTPS_PROXY is set by Dark Factory: every sidecar gets the agent's proxy settings."

### Requirement: Sidecar start timeouts
A start timeout SHALL be 10–300 s (default 120 s). For a run with sidecars, the connect timeout of `run-orchestration` ("Timeouts and lost sandboxes") SHALL be `runs.connectTimeoutSeconds` plus the sum of its sidecars' start timeouts plus 30 s, so that image pulls keep the whole connect timeout and a failing start probe ends the run with the sidecar's reason first.

#### Scenario: Start timeout too long
- **WHEN** an admin saves a sidecar with start timeout 400 s
- **THEN** the form shows the validation error "Use 10 to 300 seconds." at the start timeout and nothing is stored

#### Scenario: Deadline with two sidecars
- **WHEN** `runs.connectTimeoutSeconds` is 600 and run 1 of `DF-7` has sidecars with start timeouts 120 s and 60 s
- **THEN** the run ends `connect_timeout` only if the runtime hasn't connected 810 s after the run was created

#### Scenario: Slow pull, then a failing probe
- **WHEN** the pull of sidecar `playwright` takes 590 s, its probe then fails for its whole start timeout of 10 s, and `playwright` ignores `SIGTERM` for the 30 s grace period
- **THEN** the run ends `sandbox_lost` with a reason naming `playwright` and the failed start probe, not `connect_timeout`

### Requirement: Sidecars in task runs
Every task run SHALL start with the sidecars its project had when the run was created. The run SHALL keep that set: the pod, the system prompt and `Assign` SHALL use it, and later changes to the project's sidecars SHALL apply only to later runs. Chat runs SHALL start without sidecars.

#### Scenario: Change during a run
- **WHEN** run 2 of `DF-7` was created with sidecar `postgres` and an admin deletes `postgres` while the run is active
- **THEN** the pod keeps `postgres`, the run's system prompt still names it, and run 3 starts without it

#### Scenario: Chat run
- **WHEN** a chat run of project `DF`, which has sidecar `playwright`, is provisioned
- **THEN** its pod has no sidecar and its system prompt names none

### Requirement: Start before the agent
Each sidecar SHALL start before the agent container, in the project's order, and the agent container SHALL start only after every sidecar passed its start probe (with probe `none`: after it started). Without an explicit probe, the probe SHALL be a TCP check on the MCP port, else on the first port, else none. After the agent container started, a sidecar SHALL be restarted when it exits, and the sidecars SHALL stop when the agent container ends.

#### Scenario: Database ready before the runtime
- **WHEN** run 1 of `DF-7` starts with sidecar `postgres` on port 5432 and default probe
- **THEN** the agent container starts only after port 5432 of the pod accepts connections

#### Scenario: Sidecar crashes during the run
- **WHEN** sidecar `playwright` exits with code 1 while the harness is in a turn
- **THEN** the sidecar is restarted, the run continues, and the restart count on the task page increases

#### Scenario: Run ends
- **WHEN** the agent container of the run ends
- **THEN** the pod's sidecars stop and the pod reaches a final phase

#### Scenario: Sidecar listening only on loopback
- **WHEN** sidecar `playwright` listens on `127.0.0.1:8931` only and has the default TCP probe on 8931
- **THEN** its start probe fails, because the probe connects to the pod IP, and the run ends with a reason naming `playwright` and the failed start probe

### Requirement: Sidecar start failures
A sidecar start failure reported by the provider (`sandbox-provisioning`, "Sidecar start events", "Startup probe failures" and "Sidecar image pull events") SHALL end the run `sandbox_lost` with the provider's reason, without waiting for the connect timeout. Automatic resume SHALL apply as for any lost sandbox.

#### Scenario: Wrong image
- **WHEN** the image of sidecar `postgres` can't be pulled
- **THEN** the run ends `sandbox_lost` with reason `sidecar postgres: image pull failed: <image>` within 30 seconds of the kubelet reporting the failure

#### Scenario: Probe never passes
- **WHEN** sidecar `playwright` with start timeout 60 s listens on 8930 but its probe checks 8931
- **THEN** about 60 s after the sidecar started, the kubelet kills it, and the run ends `sandbox_lost` with a reason naming `playwright` and the failed start probe, before the connect timeout

#### Scenario: Entrypoint needs root
- **WHEN** the entrypoint of sidecar `legacy` exits with code 1 because it doesn't run as root
- **THEN** the run ends `sandbox_lost` with reason `sidecar legacy failed to start: Error (exit code 1)`

### Requirement: Sidecars at localhost
Sidecar ports SHALL be reachable from the agent container at `localhost:<port>` without an allowlist entry and without passing the egress proxy, also for clients that honour the proxy variables, and SHALL NOT be reachable from outside the pod.

#### Scenario: Agent connects to the database
- **WHEN** the agent runs `PGPASSWORD=dev psql -h localhost -p 5432 -U dev app` in a run with sidecar `postgres` on port 5432
- **THEN** the connection succeeds and no egress log entry is written

#### Scenario: HTTP client with proxy variables
- **WHEN** the agent runs `curl http://localhost:8931/mcp` with the container's proxy variables
- **THEN** the request reaches sidecar `playwright` directly and no egress log entry is written

#### Scenario: Other pod
- **WHEN** a pod of another run connects to the pod IP of `DF-7`'s run on port 5432
- **THEN** it doesn't connect, because the network policy drops the traffic

### Requirement: Stateless sidecars
Sidecars SHALL keep no state across runs: every run starts every sidecar from its image. A sidecar with a scratch path SHALL get an empty directory there at every run start, writable by user 1000.

#### Scenario: Fresh database each run
- **WHEN** run 2 of `DF-7` starts with sidecar `postgres`, scratch path `/var/lib/postgresql/data` and env `PGDATA=/var/lib/postgresql/data/pgdata`
- **THEN** the directory is empty, whatever run 1 wrote, and PostgreSQL initializes its cluster in `pgdata`

### Requirement: Sidecar file entries
A sidecar SHALL have at most 10 file entries. Each entry SHALL name a repository path (relative, without `.`, `..` or empty segments) and an absolute mount path, and MAY be marked executable (mode `0555` instead of `0444`). The file mounts, the scratch path and `/var/factory/shared` (when the shared directory is on) SHALL NOT overlap: none SHALL equal or lie below another. Whether the repository path exists SHALL NOT be checked at save.

#### Scenario: Dex configuration
- **WHEN** an admin adds to sidecar `dex` the file entry `dev/dex.yaml` mounted at `/etc/dex/config.yaml`
- **THEN** it is stored

#### Scenario: Path leaving the repository
- **WHEN** an admin enters the repository path `../secrets.env`
- **THEN** the form shows the validation error "Use a path inside the repository, without ., .. or empty parts." at the path and nothing is stored

#### Scenario: Mount below the shared directory
- **WHEN** an admin enters the mount path `/var/factory/shared/config.yaml`
- **THEN** the form shows the validation error "The shared directory is mounted at /var/factory/shared. Choose a mount path outside it." at the mount path and nothing is stored

#### Scenario: Scratch path on the shared directory
- **WHEN** an admin saves a sidecar with the shared directory on and scratch path `/var/factory/shared`
- **THEN** the form shows the validation error "The shared directory is mounted there. Choose another path." at the scratch path and nothing is stored

#### Scenario: Nested file mounts
- **WHEN** an admin saves sidecar `dex` with file mounts `/etc/dex` and `/etc/dex/config.yaml`
- **THEN** the form shows the validation error "/etc/dex/config.yaml lies below /etc/dex. Mounts of a sidecar must not overlap." and nothing is stored

#### Scenario: File entry on a hidden path
- **WHEN** project `DF` hides `secrets/**` and an admin saves sidecar `postgres` with the file entry `secrets/seed.sql`
- **THEN** the sidecar is stored and the form shows the warning "secrets/seed.sql matches the hidden path secrets/** of this project. Runs with this sidecar fail until one of them changes."

#### Scenario: Executable init scripts
- **WHEN** sidecar `postgres` has the file entry `db/init` at `/docker-entrypoint-initdb.d`, marked executable
- **THEN** `/docker-entrypoint-initdb.d/01-setup.sh` has mode `0555` in the sidecar, so the entrypoint runs it instead of sourcing it

### Requirement: Sidecar files from the base branch
A sidecar's file entries SHALL be read from one commit of the project's base branch, resolved at the run's first provisioning attempt and kept for every later attempt of that run, never from a task branch or the working copy. A directory entry SHALL keep its layout below the mount path. The files SHALL be read-only in the sidecar, and a change on the base branch SHALL reach the next run.

#### Scenario: Dex starts with its configuration
- **WHEN** run 1 of `DF-7` starts with sidecar `dex` and the file entry `dev/dex.yaml` at `/etc/dex/config.yaml`
- **THEN** `dex` reads the content of `dev/dex.yaml` at the base branch's tip from `/etc/dex/config.yaml`, and a write to that file fails

#### Scenario: Init scripts directory
- **WHEN** sidecar `postgres` has the file entry `db/init` (with `01-schema.sql` and `seed/02-data.sql`) at `/docker-entrypoint-initdb.d`
- **THEN** the sidecar sees `/docker-entrypoint-initdb.d/01-schema.sql` and `/docker-entrypoint-initdb.d/seed/02-data.sql`

#### Scenario: Change on the task branch
- **WHEN** the agent of `DF-7` changes `dev/dex.yaml` on its task branch and the next run of `DF-7` starts
- **THEN** sidecar `dex` gets `dev/dex.yaml` from the base branch, not the agent's version

#### Scenario: Provisioned again
- **WHEN** run 1 of `DF-7` is provisioned again after a new commit reached the base branch
- **THEN** its sidecars get the files of the commit stored with run 1

### Requirement: Sidecar file failures
A run whose sidecar files can't be used (missing path, symlink or submodule, a path matching one of the project's hidden paths, more than 200 files or 900 KiB over all sidecars, a forge without file reading, a forge that can't be reached) SHALL end `provisioning_failed` before its pod is created, with a reason naming the sidecar and the path. Automatic resume SHALL apply as for other provisioning failures.

#### Scenario: Missing file
- **WHEN** run 1 of `DF-7` starts with sidecar `dex` and `dev/dex.yaml` doesn't exist on the base branch
- **THEN** no pod is created and the run ends `provisioning_failed` with a reason naming `dex` and `dev/dex.yaml`

#### Scenario: Too many bytes
- **WHEN** the file entries of the run's sidecars add up to 1 MiB
- **THEN** no pod is created and the run ends `provisioning_failed` with a reason naming the 900 KiB limit

#### Scenario: Forge unreachable
- **WHEN** the forge can't be reached while run 1 of `DF-7` reads its sidecar files
- **THEN** the run ends `provisioning_failed` with a reason naming the forge, and the task is resumed per "Automatic resume after infrastructure failures"

#### Scenario: Hidden path in a file entry
- **WHEN** project `DF` hides `secrets/**` and sidecar `dex` has the file entry `secrets/dex.yaml`
- **THEN** no pod is created and the run ends `provisioning_failed` with a reason naming `dex`, `secrets/dex.yaml` and the glob `secrets/**`

### Requirement: Sidecar egress
Every sidecar SHALL get the agent container's proxy settings. Its connections through the proxy SHALL follow the task's allowlist, appear in the task's egress log and raise `network-access` requests for denied hosts, as for the agent. Its direct connections SHALL be limited by the run's network policy like the agent's (control plane, gateway, the project's cluster targets).

#### Scenario: Browser opens an allowed site
- **WHEN** sidecar `playwright` opens `https://docs.rs` and `docs.rs` is allowed for the task
- **THEN** the page loads and the egress log of the task shows the connection

#### Scenario: Denied site
- **WHEN** sidecar `playwright` opens `https://example.com`, which is not allowed
- **THEN** the connection is denied and a `network-access` request for `example.com` is raised for the task

#### Scenario: Direct connection
- **WHEN** sidecar `postgres` connects directly to `1.1.1.1:443`, without the proxy
- **THEN** the connection fails

### Requirement: Shared directory
When a run has a sidecar with the shared directory on, the agent container and every such sidecar SHALL see the same empty directory at `/var/factory/shared`, writable by both. The harness SHALL have full access to `/var/factory/shared` under Landlock, and files in it SHALL be usable with `write_artifact` (8 MiB per file).

#### Scenario: Screenshot as artifact
- **WHEN** sidecar `playwright` saves `/var/factory/shared/login.png` and the harness calls `write_artifact` with `path: "/var/factory/shared/login.png"`
- **THEN** the artifact is stored with the file's bytes

#### Scenario: File for an upload
- **WHEN** the agent writes `/var/factory/shared/fixture.csv`
- **THEN** sidecar `playwright` can read `/var/factory/shared/fixture.csv`

### Requirement: Sidecar isolation
A sidecar SHALL have no access to the runtime's files, the certificate or the task volume, and SHALL NOT see the agent container's processes, nor the agent the sidecar's. The pod shape that ensures it is in `sandbox-provisioning`, "Restricted sidecar containers".

#### Scenario: No certificate in the sidecar
- **WHEN** a process in sidecar `playwright` lists `/run/factory`
- **THEN** the directory doesn't exist

#### Scenario: Agent can't see sidecar processes
- **WHEN** the agent lists processes in its container
- **THEN** no process of a sidecar is shown

### Requirement: Sidecars in the run instructions
The system prompt of a run with sidecars SHALL list each sidecar with name, ports, purpose, MCP server name (if it has an MCP endpoint) and `/var/factory/shared` (if it mounts the shared directory), and SHALL say that they are reachable at `localhost` and that their ports are taken. A run without sidecars SHALL have no such part.

#### Scenario: Prompt with two sidecars
- **WHEN** run 1 of `DF-7` starts with sidecars `playwright` (port 8931, MCP, shared directory) and `postgres` (port 5432, purpose `postgres://localhost:5432/app, user and password dev`)
- **THEN** the system prompt names both with their ports, `playwright` as MCP server `playwright` with `/var/factory/shared`, and `postgres` with its purpose

### Requirement: Sidecar logs for humans
While a task's current run has a pod with sidecars, the Overview of the task page SHALL list each sidecar in a "Sidecars" section (after the properties) with its state, restart count and a "Log" action, desktop only. The action SHALL open a modal "Log of sidecar <name>" with the last 500 lines (at most 256 KiB) of the sidecar's log and a "Refresh" button. After the pod is gone, the section SHALL say "Logs are gone with the sandbox.".

#### Scenario: Read a sidecar log
- **WHEN** a board member opens the log of sidecar `postgres` on the page of `DF-7` while run 3 is active and `postgres` was restarted twice
- **THEN** a modal "Log of sidecar postgres" shows "DF-7 run 3 · running · 2 restarts · last 500 lines" and the last lines of the `postgres` container log with line numbers

#### Scenario: Refresh
- **WHEN** `postgres` wrote new lines since the modal opened and the board member chooses "Refresh"
- **THEN** the modal shows the new lines

#### Scenario: Pod gone
- **WHEN** the run of `DF-7` has ended and its pod is deleted
- **THEN** the task page shows no log action and the "Sidecars" section says "Logs are gone with the sandbox."

### Requirement: Sidecars section starts collapsed
The "Sidecars" section of the task page SHALL be a disclosure that starts collapsed, like "Runs", and its header SHALL carry the number of sidecars. Nothing of the section SHALL show in the collapsed details strip (from 1280 px).

#### Scenario: Section starts collapsed
- **WHEN** a board member opens the page of `DF-7` whose current run has two sidecars
- **THEN** the "Sidecars" section shows only its header with the count 2, and the reader opens it to see the rows

#### Scenario: Collapsed details strip
- **WHEN** the details column of the task page is collapsed to its strip (from 1280 px)
- **THEN** nothing of the "Sidecars" section shows in the strip

### Requirement: Sidecar log rendering
The sidecar log modal SHALL render the log like a build log (`image-builds`, "Build log view"): monospace, escape codes removed, line numbers, long lines scrolling sideways, every line shown as text.

#### Scenario: Escape codes
- **WHEN** a sidecar log line contains ANSI color codes
- **THEN** the line is shown without them

#### Scenario: Markup in the log
- **WHEN** a sidecar log line contains `<script>alert(1)</script>`
- **THEN** the line is shown as text and no script runs
