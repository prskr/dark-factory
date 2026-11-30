## MODIFIED Requirements

### Requirement: Forge of a project
The UI SHALL show for each project the forge integration that serves it, by icon and name, and a generic Git icon when none serves it. The serving integration SHALL be the loaded plugin that the routing table assigns to the host of the project's repository URL (`forge-routing`), and only for projects with a forge credential or on a route with `authScheme: entra`.

#### Scenario: Project served by the forgejo integration
- **WHEN** the routing table sends `git.example.org` to `forgejo` and project `DF` on `https://git.example.org/peter/dark-factory.git` has a forge credential
- **THEN** the row of `DF` shows the Forgejo icon with the name "Forgejo"

#### Scenario: Two forges side by side
- **WHEN** `github` claims `github.com`, `forgejo` is the default plugin, and projects `DF` on `https://git.example.org/peter/dark-factory.git` and `WEB` on `https://github.com/acme/web.git` both have forge credentials
- **THEN** the row of `DF` shows the Forgejo icon and the row of `WEB` shows the GitHub icon

#### Scenario: Project without forge credential
- **WHEN** the routing table sends the host of project `WEB` to `forgejo` and `WEB` has no forge credential
- **THEN** the row of `WEB` shows the generic Git icon

#### Scenario: No forge integration
- **WHEN** no loaded plugin serves the host of a project's repository URL
- **THEN** the project shows the generic Git icon

#### Scenario: Azure DevOps project
- **WHEN** `azure-devops` claims `dev.azure.com` with `authScheme: entra` and project `AZ` on `https://dev.azure.com/acme/Platform/_git/api` has no forge credential
- **THEN** the row of `AZ` shows the Azure DevOps icon with the name "Azure DevOps"

## ADDED Requirements

### Requirement: No forge credential on Entra routes
For a project whose repository host is served by a route with `authScheme: entra`, the project form SHALL hide the forge credential field and say that the plugin's Entra identity is used; a stored forge credential SHALL be ignored for forge and Git calls.

#### Scenario: Form of an Azure DevOps project
- **WHEN** a board member enters repository `https://dev.azure.com/acme/Platform/_git/api` and `dev.azure.com` is served by an `entra` route
- **THEN** the form shows no forge credential field and a hint naming the plugin's Entra identity, and saving needs no credential
