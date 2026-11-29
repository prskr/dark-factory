# Spec Delta

## MODIFIED Requirements

### Requirement: Audit entries never contain secret values
Audit details SHALL reference credentials by their name and secret reference only and SHALL never contain secret values.

#### Scenario: Credential reference edited
- **WHEN** a credential reference is created
- **THEN** the audit entry contains its name and secret reference, and no secret value
