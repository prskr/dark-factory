## MODIFIED Requirements

### Requirement: Test discovery
The runner SHALL run every test binary under `crates/df-e2e/tests/`, except binaries whose source file starts with the line `//! e2e-local: skip: <reason>`. The runner SHALL keep no list of test names. A new test file SHALL run without changing the runner.

#### Scenario: New test file
- **WHEN** a developer adds a new file under `crates/df-e2e/tests/` and runs `just e2e-local`
- **THEN** its tests run without any change to the runner

#### Scenario: Excluded binary
- **WHEN** a test file starts with `//! e2e-local: skip: container-backed test of the seed program`
- **THEN** its binary is built but not run, and the runner prints that it was skipped with the reason `container-backed test of the seed program`

#### Scenario: List mode
- **WHEN** a developer runs `E2E_LIST=1 just e2e-local`
- **THEN** the runner prints the selected and the skipped binaries with their reasons and exits without a cluster step
