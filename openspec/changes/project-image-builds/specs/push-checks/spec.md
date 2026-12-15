## MODIFIED Requirements

### Requirement: Protected paths
A checked commit that adds, modifies, deletes or renames a path matching one of the project's protected globs SHALL be a `df:protected-path` finding with the project's protected path mode. No path SHALL be protected outside the project's globs: `.dark-factory/**` SHALL be protected only while the project lists it.

#### Scenario: Workflow edited
- **WHEN** a commit changes `.forgejo/workflows/ci.yml` and the project protects `.forgejo/workflows/**` with mode `approval`
- **THEN** the push is rejected with `df:protected-path` and a `push-check-exception` request is raised

#### Scenario: Repository configuration edited
- **WHEN** a commit changes `.dark-factory/Containerfile` and the project protects `.dark-factory/**` with mode `approval`
- **THEN** the push is rejected with `df:protected-path` and a `push-check-exception` request is raised

#### Scenario: Repository configuration unprotected
- **WHEN** a board member removed `.dark-factory/**` from the protected globs of `DF` and a commit of a `DF` task changes `.dark-factory/Containerfile`
- **THEN** the push produces no `df:protected-path` finding

### Requirement: Per-project push policy
Board members SHALL configure per project: protected path globs (default `.dark-factory/**`, `.forgejo/workflows/**`, `.github/workflows/**`, `.gitea/workflows/**`, `CODEOWNERS`), protected path mode (default `approval`), hidden path globs (default none), secret scan mode (default `approval`), blob size limit (default 5 MiB), blob size mode (default `approval`) and linear history (default off). Changes SHALL be audited and reach gateways within a second.

#### Scenario: Policy change applies to the next push
- **WHEN** a board member adds `deploy/**` as protected path to project `DF`
- **THEN** the next push of a `DF` task that changes `deploy/values.yaml` produces a `df:protected-path` finding

#### Scenario: Hidden path applies to the next push
- **WHEN** a board member adds `talos/**` as hidden path to project `HL`
- **THEN** the next push of an `HL` task that changes `talos/cp.yaml` is rejected with `df:hidden-path`

#### Scenario: New project
- **WHEN** a board member creates project `NP`
- **THEN** its push policy page lists `.dark-factory/**` as the first protected glob with mode `approval`

## ADDED Requirements

### Requirement: Repository configuration protected on upgrade
A push policy stored before `.dark-factory/**` became a default protected glob SHALL get it as its first protected glob on upgrade, unless it already lists it. Its protected path mode SHALL stay unchanged.

#### Scenario: Existing project after upgrade
- **WHEN** project `DF` protects `deploy/**` with mode `reject` before the upgrade
- **THEN** after the upgrade its protected globs are `.dark-factory/**` and `deploy/**`, both with mode `reject`

#### Scenario: Glob already listed
- **WHEN** project `HL` protects `CODEOWNERS` and `.dark-factory/**` before the upgrade
- **THEN** after the upgrade its protected globs are unchanged
