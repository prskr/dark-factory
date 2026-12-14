# Spec Delta

## ADDED Requirements

### Requirement: Linked repository endpoint
The gateway SHALL serve Git smart HTTP for each read-only repository of a run at `https://<gateway host>:<git port>/git/<TASK-KEY>/<PROJECT-KEY>.git`, with the services, protocol versions and partial-clone filters of the task repository endpoint. The project key SHALL be the canonical key of the linked project.

#### Scenario: Blobless clone of a linked repository
- **WHEN** the runtime of run R of `DF-7`, whose project links `WEB` with `read`, runs `git clone --filter=blob:none https://<gateway>/git/DF-7/WEB.git`
- **THEN** the clone succeeds with the content of the repository of `WEB`

### Requirement: Caller identification for linked repositories
The proxy SHALL answer 403 for a linked repository path whose task key differs from the run's task, as for the task repository endpoint, and 403 with "df: `<PROJECT-KEY>` is not a linked project of this task" when the run has no read-only repository of that project. It SHALL contact no upstream in both cases.

#### Scenario: Project not linked
- **WHEN** the sandbox of `DF-7`, whose project does not link `OPS`, requests `/git/DF-7/OPS.git/info/refs?service=git-upload-pack`
- **THEN** the proxy answers 403 naming `OPS` and contacts no upstream

#### Scenario: Other task's linked repository
- **WHEN** the sandbox of `DF-7` requests `/git/DF-8/WEB.git/info/refs?service=git-upload-pack`
- **THEN** the proxy answers 403 and contacts no upstream

### Requirement: Linked project's credential
The proxy SHALL forward requests of a linked repository to the linked project's repository URL with the linked project's forge credential, under the rules of credential injection. A credential that does not fit the forge of the linked repository SHALL NOT be sent; the route then has no credential.

#### Scenario: Different credentials
- **WHEN** `DF` uses credential `forgejo-bot` and links `WEB`, which uses GitHub App credential `gh-app`, and run R of `DF-7` fetches `/git/DF-7/WEB.git`
- **THEN** the upstream request goes to the repository of `WEB` with a token minted for `gh-app`, and `forgejo-bot` is not sent

### Requirement: Linked repositories can't be pushed
The proxy SHALL reject every ref update pushed to a linked repository path with reason `df:read-only` and SHALL forward no ref update upstream, whatever the task's workspace mode. Fetching any branch of the linked repository SHALL work.

#### Scenario: Push to a linked repository
- **WHEN** the agent of `DF-7` pushes `refs/heads/fix` to `/git/DF-7/WEB.git`
- **THEN** git reports `remote rejected` with reason `df:read-only` and nothing reaches the repository of `WEB`

#### Scenario: Fetch another branch
- **WHEN** the agent of `DF-7` runs `git fetch origin release-1` in the clone of `WEB`
- **THEN** the fetch succeeds
