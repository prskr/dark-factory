## MODIFIED Requirements

### Requirement: Credential injection
The proxy SHALL forward requests to the project's repository URL with the project's forge credential, as `Authorization: Basic` for a user name and password or as `Authorization: Bearer` for a token, SHALL remove any `Authorization` header sent by the client, and SHALL never return the credential to the client or write it to logs.

#### Scenario: Client sends its own credentials
- **WHEN** a client sends `Authorization: Basic …` with other credentials
- **THEN** the upstream request carries only the project's forge credential

#### Scenario: Bearer token toward Azure DevOps
- **WHEN** a run of project `AZ`, served by an `entra` route, fetches from `https://dev.azure.com/acme/Platform/_git/api`
- **THEN** the upstream request carries `Authorization: Bearer <current Entra token>` and no Basic header
