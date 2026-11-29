# Spec Delta

## MODIFIED Requirements

### Requirement: Credential references never hold values
Board members SHALL create and edit credential references consisting of a name and a secret reference. The form SHALL reject a secret reference that breaks the secret reference grammar, showing the rule at the field. The UI and database SHALL never accept, store or display secret values.

#### Scenario: Create a reference
- **WHEN** a board member creates reference "claude-subscription" → `k8s://claude/token`
- **THEN** only the name and `k8s://claude/token` are stored

#### Scenario: No value field
- **WHEN** the credential form is rendered
- **THEN** it contains no input for a secret value

#### Scenario: Invalid secret reference
- **WHEN** a board member saves a credential reference with `k8s://claude/../token`
- **THEN** the form shows an error at the secret reference field, keeps the entered text in the field, and nothing is stored

#### Scenario: Reference in the list
- **WHEN** a board member opens the credentials list
- **THEN** each row shows the reference's name and its secret reference
