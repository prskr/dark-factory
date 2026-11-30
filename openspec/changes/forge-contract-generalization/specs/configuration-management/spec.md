## ADDED Requirements

### Requirement: Repository URL without user info
Saving a project SHALL remove user info from its repository URL and store the URL without it. Existing projects SHALL be converted the same way when the change is deployed.

#### Scenario: Clone URL with user name
- **WHEN** a board member saves repository `https://acme@dev.azure.com/acme/Platform/_git/api`
- **THEN** the project is stored with `https://dev.azure.com/acme/Platform/_git/api`

#### Scenario: Clone URL with a password
- **WHEN** a board member saves `https://bot:secret@git.example.org/peter/x.git`
- **THEN** the project is stored with `https://git.example.org/peter/x.git` and the password is neither stored nor logged
