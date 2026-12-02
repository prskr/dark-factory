# Spec Delta

## MODIFIED Requirements

### Requirement: Credential injection
The proxy SHALL forward requests to the project's repository URL with the project's forge credential, SHALL remove any `Authorization` header sent by the client, and SHALL never return the credential to the client or write it to logs. For a forge credential of kind `github-app`, the credential SHALL be a minted token with user name `x-access-token`; each policy snapshot SHALL carry a valid token for it, or no credential when none can be obtained.

#### Scenario: Client sends its own credentials
- **WHEN** a client sends `Authorization: Basic …` with other credentials
- **THEN** the upstream request carries only the project's forge credential

#### Scenario: GitHub App credential
- **WHEN** the sandbox of `DF-7` fetches and the project's forge credential has kind `github-app`
- **THEN** the upstream request carries user name `x-access-token` and the minted token as password, and not `agent.gitUsername`

#### Scenario: Token renewed in the snapshot
- **WHEN** the cached token of the project's GitHub App credential expires in 8 minutes and the next policy snapshot is built
- **THEN** the snapshot carries a newly minted token

#### Scenario: Credential shared by a GitHub and a Forgejo project
- **WHEN** `gh-app` (API URL `https://api.github.com`) is the forge credential of project A on github.com and of project B on `git.example.org` (Forgejo plugin), and runs of both are active
- **THEN** the snapshot gives A's Git route the minted token, gives B's Git route no credential, and the control plane log has a warning naming `gh-app` and project B
