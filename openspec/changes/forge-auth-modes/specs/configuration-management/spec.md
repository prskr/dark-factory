# Spec Delta

## ADDED Requirements

### Requirement: Credential kind in the credential form
The credential form SHALL offer the kinds "Token" (the default) and "GitHub App". For "GitHub App" it SHALL require an App ID and an installation ID, each a positive integer, and an API URL chosen from the API URLs of the configured forge routes served by the GitHub plugin, and SHALL label the secret reference "Private key".

#### Scenario: Create a GitHub App reference
- **WHEN** a board member saves `gh-app` with "GitHub App", App ID `12345`, installation ID `678`, API URL `https://api.github.com` and `k8s://gh-app/private-key`
- **THEN** the reference is stored with these values, and the list row of `gh-app` shows the chip "GitHub App" after the name and `k8s://gh-app/private-key · App 12345 / 678` on its second line

#### Scenario: Missing installation ID
- **WHEN** a board member saves a reference with "GitHub App" and an empty installation ID
- **THEN** the form shows an error at the installation ID field and nothing is stored

#### Scenario: API URL of no configured route
- **WHEN** a GitHub App reference is submitted with API URL `https://evil.example.com`, which no configured forge route has
- **THEN** the form shows an error at the API URL field and nothing is stored

#### Scenario: API URL of a Forgejo route
- **WHEN** a GitHub App reference is submitted with API URL `https://codeberg.org`, the API URL of a route served by the Forgejo plugin
- **THEN** the select did not offer it, the form shows an error at the API URL field and nothing is stored

#### Scenario: GitHub App fields ignored for a token
- **WHEN** a board member saves a reference with "Token"
- **THEN** no App ID, installation ID or API URL is stored

### Requirement: Credential kind in the credentials list
Each row of the credentials list SHALL show the reference's kind as a neutral chip after its name ("Token" or "GitHub App") and, on its second line, the secret reference in monospace; a GitHub App row SHALL add its App ID and installation ID there. Rows SHALL stay ordered by name.

#### Scenario: Token row
- **WHEN** a board member opens the credentials list and `claude` is a token reference to `k8s://claude/token`
- **THEN** its row shows the chip "Token" after `claude` and `k8s://claude/token` on its second line

#### Scenario: GitHub App row
- **WHEN** the list holds `gh-app` with App ID `12345`, installation ID `678` and `k8s://gh-app/private-key`
- **THEN** its second line reads `k8s://gh-app/private-key · App 12345 / 678`

### Requirement: Credential kind changes are audited
Creating or changing a credential reference SHALL be audited with its kind and, for "GitHub App", the App ID, the installation ID and the API URL, never with a secret value.

#### Scenario: Audit of a GitHub App reference
- **WHEN** a board member creates `gh-app` as a GitHub App reference
- **THEN** the audit entry holds kind `github-app`, `12345`, `678`, `https://api.github.com` and the secret reference, and no value

### Requirement: Credential kinds per consumer
A project's forge credential SHALL accept the kinds `token` and `github-app`. Model providers and MCP servers SHALL accept only `token`. Each credential picker SHALL offer only the kinds its consumer accepts, saving a consumer with another kind SHALL fail at the field, and a reference SHALL NOT change to a kind that one of its current consumers does not accept, also when both saves happen at once.

#### Scenario: Picker of a model provider
- **WHEN** a board member opens the model provider form and `gh-app` has kind `github-app`
- **THEN** the credential picker does not offer `gh-app`

#### Scenario: Forged form submission
- **WHEN** a model provider form is submitted with the id of `gh-app`
- **THEN** the form shows an error at the credential field and nothing is stored

#### Scenario: Forge credential picker
- **WHEN** a board member opens the project form
- **THEN** the forge credential picker offers the `token` references and `gh-app`

#### Scenario: Kind change of a used reference
- **WHEN** `claude-key` is the credential of a model provider and a board member changes it to "GitHub App"
- **THEN** the form shows an error naming the model provider and nothing is stored

#### Scenario: Kind change and assignment at once
- **WHEN** one save assigns `claude-key` to a model provider while another save changes `claude-key` to "GitHub App"
- **THEN** exactly one of the two saves succeeds, and `claude-key` is never a `github-app` reference used by a model provider
