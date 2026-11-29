# Spec Delta

## MODIFIED Requirements

### Requirement: Credentials stay write-only
A model provider SHALL reference an existing credential reference and never hold or display a secret value.

#### Scenario: Provider page
- **WHEN** a board member opens a model provider
- **THEN** the page shows the credential reference's name and secret reference but no value
