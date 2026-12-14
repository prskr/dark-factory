# Spec Delta

## ADDED Requirements

### Requirement: Read-only repositories in Assign
`Assign.workspace.read_only_repos` SHALL list each read-only repository of the run, ordered by project key: the linked project's key and name, its repository URL on the Git proxy (`/git/<TASK-KEY>/<PROJECT-KEY>.git`, no credentials), its base branch and its hidden globs. It SHALL be empty for a project without links.

#### Scenario: Assign with a linked project
- **WHEN** run 1 of `DF-7` connects, `DF` links `WEB` ("Website", base branch `main`, hidden glob `secrets/**`) with `read`, and the gateway Service is `df-gateway.df.svc` with Git port 8443
- **THEN** `Assign.workspace.read_only_repos` has one entry with key `WEB`, name "Website", URL `https://df-gateway.df.svc:8443/git/DF-7/WEB.git`, base branch `main` and hidden glob `secrets/**`

#### Scenario: Linked project's repository URL never reaches the sandbox
- **WHEN** run 1 of `DF-7` connects and `DF` links `WEB`
- **THEN** the assignment does not contain the repository URL of `WEB`
