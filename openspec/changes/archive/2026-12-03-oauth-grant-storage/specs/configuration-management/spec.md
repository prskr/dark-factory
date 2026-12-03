# Spec Delta

## ADDED Requirements

### Requirement: OAuth credential references in the list
The credentials list SHALL show a credential reference of kind `oauth` with its name and the kind "OAuth" as a chip next to the name, and below them its OAuth client's full resource URL, or the host of its token endpoint when the client has no resource, both in monospace, or "not connected" in italic when it has no OAuth client. The credential form SHALL NOT offer the kind `oauth`, and no credential picker SHALL offer an `oauth` reference.

#### Scenario: Connected OAuth credential
- **WHEN** a board member opens the credentials list and `docs-mcp` is an `oauth` reference whose client has resource `https://mcp.example.com/mcp`
- **THEN** its row shows `docs-mcp` with the chip "OAuth" next to it and, below them, `https://mcp.example.com/mcp` in monospace, and no token

#### Scenario: Connected without resource
- **WHEN** `forgejo-app` is an `oauth` reference whose client has no resource and token endpoint `https://git.example.com/login/oauth/access_token`
- **THEN** its row shows `forgejo-app` with the chip "OAuth" and, below them, `git.example.com` in monospace

#### Scenario: Not connected
- **WHEN** a board member opens the credentials list and `forgejo-app` is an `oauth` reference without OAuth client
- **THEN** its row shows `forgejo-app` with the chip "OAuth" and, below them, "not connected" in italic, not in monospace

#### Scenario: No OAuth kind in the form
- **WHEN** the credential form is rendered
- **THEN** it offers no kind `oauth`

#### Scenario: Not offered in pickers
- **WHEN** a board member opens the project form and `forgejo-app` is an `oauth` reference
- **THEN** the forge credential picker does not offer `forgejo-app`

### Requirement: OAuth credential references are not edited in the form
An `oauth` credential reference SHALL have no edit form, and saving it with another kind SHALL be refused, because a kind change would drop its OAuth client and grants.

#### Scenario: No edit form
- **WHEN** a board member opens the edit form of an `oauth` reference
- **THEN** the page answers that the credential reference was not found

#### Scenario: Kind change refused
- **WHEN** a board member submits the credential form for an `oauth` reference with the kind `token`
- **THEN** the form shows "This credential reference is connected through OAuth; its kind cannot change." and the reference stays of kind `oauth`

## MODIFIED Requirements

### Requirement: Credential references never hold values
Board members SHALL create and edit credential references consisting of a name and a secret reference. The field "Secret reference" SHALL take the scheme, fixed when only `k8s` is served and chosen from the served schemes otherwise, and the rest. The form SHALL reject a reference that breaks the grammar or fails its store's static check, showing the reason at the field. The UI SHALL never accept or display secret values, and the database SHALL never store the value a secret reference points to.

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
- **THEN** the dialog "Edit credential reference" shows the prefix `k8s://` and `claude/token` in the input of the field "Secret reference", and its submit button reads "Save"

#### Scenario: Reference in the list
- **WHEN** a board member opens the credentials list
- **THEN** the subtitle reads "References to secrets in a secret store, and OAuth connections with encrypted tokens." and each row shows the reference's name with its kind as a chip next to it ("Token") and, below them, its secret reference in monospace (`k8s://claude/token`)

#### Scenario: Kubernetes rule
- **WHEN** a board member saves `Claude/token` or `a/b/c` with the scheme `k8s://`
- **THEN** the form shows the Kubernetes store's reason at the field, keeps the entered text, and nothing is stored

#### Scenario: Scheme choice with a plugin store
- **WHEN** a plugin serves `bao`, no `generatedPrefix` is set, and a board member opens the form for a new reference
- **THEN** the field offers `k8s://` and `bao://` in a select named "Scheme" before the input, with `k8s://` preselected and the hint "k8s: Secret name and key in the instance namespace, for example claude/token. Other schemes: as the secret store plugin describes it.", and choosing `bao://` and entering `secret/forge/github#token` stores `bao://secret/forge/github#token`

#### Scenario: Default store preselected
- **WHEN** `generatedPrefix` is `bao://secret/dark-factory` and a board member opens the form for a new reference
- **THEN** `bao://` is preselected

#### Scenario: Edit keeps the stored scheme
- **WHEN** a plugin serves `bao` and a board member edits a reference stored as `bao://secret/forge#token`
- **THEN** the field shows `bao://` chosen and `secret/forge#token` in its input

#### Scenario: Stored reference of a removed store
- **WHEN** no store serves `azkv` and a board member edits a reference stored as `azkv://vault/a`
- **THEN** the input is empty, the default scheme is shown, and the note "`azkv://vault/a` is not served by any secret store of this instance. Enter a new reference." stands between the input and the hint, both with the fixed `k8s://` prefix and with a scheme choice

#### Scenario: Forged scheme
- **WHEN** a form submission carries the scheme `azkv`, which no store serves, or the rest `k8s://claude/token`
- **THEN** the form shows an error at the secret reference field and nothing is stored
