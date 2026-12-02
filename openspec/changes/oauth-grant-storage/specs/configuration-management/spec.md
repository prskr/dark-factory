# Spec Delta

## ADDED Requirements

### Requirement: OAuth credential references in the list
The credentials list SHALL show a credential reference of kind `oauth` with its name, the kind "OAuth", and its OAuth client's full resource URL, or the host of its token endpoint when the client has no resource, or "not connected" when it has no OAuth client. The credential form SHALL NOT offer the kind `oauth`, and no credential picker SHALL offer an `oauth` reference.

#### Scenario: Connected OAuth credential
- **WHEN** a board member opens the credentials list and `docs-mcp` is an `oauth` reference whose client has resource `https://mcp.example.com/mcp`
- **THEN** its row shows `docs-mcp`, "OAuth" and `https://mcp.example.com/mcp`, and no token

#### Scenario: Connected without resource
- **WHEN** `forgejo-app` is an `oauth` reference whose client has no resource and token endpoint `https://git.example.com/login/oauth/access_token`
- **THEN** its row shows `forgejo-app`, "OAuth" and `git.example.com`

#### Scenario: Not connected
- **WHEN** a board member opens the credentials list and `forgejo-app` is an `oauth` reference without OAuth client
- **THEN** its row shows `forgejo-app`, "OAuth" and "not connected"

#### Scenario: No OAuth kind in the form
- **WHEN** the credential form is rendered
- **THEN** it offers no kind `oauth`

#### Scenario: Not offered in pickers
- **WHEN** a board member opens the project form and `forgejo-app` is an `oauth` reference
- **THEN** the forge credential picker does not offer `forgejo-app`
