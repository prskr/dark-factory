# Spec Delta

## MODIFIED Requirements

### Requirement: Credential references never hold values
Board members SHALL create and edit credential references consisting of a name and a secret reference. The form SHALL reject a secret reference that breaks the secret reference grammar, showing the rule at the field. The UI and database SHALL never accept, store or display secret values.

#### Scenario: Create a reference
- **WHEN** a board member creates reference "claude-subscription" and enters `claude/token` in the field "Secret reference" after its fixed prefix `k8s://`
- **THEN** only the name and `k8s://claude/token` are stored

#### Scenario: No value field
- **WHEN** the credential form is rendered
- **THEN** it contains no input for a secret value, and the field "Secret reference" shows the hint "Secret name and key in the instance namespace, for example claude/token."

#### Scenario: Invalid secret reference
- **WHEN** a board member saves a credential reference with `claude/../token` after the prefix `k8s://`
- **THEN** the form shows `Path segment 2 must not be "." or "..".` at the secret reference field, keeps the entered text in the field, and nothing is stored

#### Scenario: Edit shows the path
- **WHEN** a board member edits a credential reference stored as `k8s://claude/token`
- **THEN** the field "Secret reference" shows the prefix `k8s://` and `claude/token` in its input

#### Scenario: Reference in the list
- **WHEN** a board member opens the credentials list
- **THEN** the subtitle reads "References to secrets in a secret store. The values never reach the control plane database." and each row shows the reference's name and, below it, its secret reference in monospace (`k8s://claude/token`)
