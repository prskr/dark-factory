# Spec Delta

## MODIFIED Requirements

### Requirement: Credentials stay write-only
A model provider SHALL reference an existing credential reference and never hold or display a secret value.

#### Scenario: Provider page
- **WHEN** a board member opens a model provider
- **THEN** the page and the credential picker show the credential reference as `<name> (<secret reference>)`, for example `claude-sub (k8s://claude/token)`, but no value
