## MODIFIED Requirements

### Requirement: Runtime-owned .git/config
Before using the repository and again at finalize, the runtime SHALL replace `.git/config` with a configuration generated from an allowlisted fresh-clone template plus its own keys (remote URL from `Assign`, partial-clone keys, an empty credential helper list, the instance CA bundle as `http.<proxy URL>.sslCAInfo` in an `[http "<scheme://host:port/>"]` section, commit identity from `Assign`, hooks path per `commit-hooks`), and SHALL delete `.git/config.worktree`.

#### Scenario: Planted configuration
- **WHEN** the agent added `core.fsmonitor`, `url.*.insteadOf`, an `include.path` and a credential helper to `.git/config`
- **THEN** after the next rewrite none of them exist and the remote URL equals `Assign.workspace.repo_url`

#### Scenario: Proxy certificate trusted
- **WHEN** the runtime fetches from the Git proxy URL
- **THEN** TLS verification succeeds with the instance CA from the pod's certificate volume and fails for any other issuer
- **AND** HTTPS URLs on any other host keep the system trust store

#### Scenario: Hooks path changed by the agent
- **WHEN** the run has commit hooks and the agent set `core.hooksPath=/data/home/hooks` in `.git/config`
- **THEN** after the next rewrite `core.hooksPath` is the generated commit hook directory again
