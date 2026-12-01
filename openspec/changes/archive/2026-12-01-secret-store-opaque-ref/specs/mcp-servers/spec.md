# Spec Delta

## MODIFIED Requirements

### Requirement: Credentials stay write-only
An MCP server SHALL reference an existing credential reference and SHALL never hold or display a secret value. The credential SHALL never be sent to a sandbox. A credential reference used by a server SHALL NOT be deletable. Deleting credential references is not offered yet; the database refuses to delete one that a server references.

#### Scenario: Server page
- **WHEN** an admin opens server `context7`
- **THEN** the page and the credential picker show the credential reference as `<name> (<secret reference>)`, for example `context7-key (k8s://context7/key)`, but no value

#### Scenario: Delete a used credential reference
- **WHEN** credential reference `context7-key` is deleted while `context7` uses it
- **THEN** the database refuses the deletion and `context7` keeps its credential reference
