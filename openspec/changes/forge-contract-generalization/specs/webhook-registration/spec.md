# Spec Delta

## Purpose

Lets Dark Factory create and maintain its webhook subscriptions in a forge that supports it, so operators don't have to set them up by hand and the webhook secret never reaches the plugin.

## ADDED Requirements

### Requirement: Registration for forges that offer it
The control plane SHALL register webhook subscriptions only for projects whose forge plugin exports `webhook-registration`. It SHALL pass the project's repository and the URL `<publicUrl>/webhooks/<plugin>`, and the plugin SHALL create missing subscriptions, update differing ones and leave others alone. Projects on other forges SHALL get no registration.

#### Scenario: Forge with registration
- **WHEN** project `AZ` is served by a plugin exporting `webhook-registration` and the instance has `publicUrl: https://factory.example.org`
- **THEN** the plugin's `ensure-subscriptions` is called with `AZ`'s repository and `https://factory.example.org/webhooks/<plugin>`

#### Scenario: Forge without registration
- **WHEN** project `DF` is served by `forgejo`, which doesn't export `webhook-registration`
- **THEN** no registration runs for `DF`

#### Scenario: Repeated registration
- **WHEN** the registration for `AZ` runs twice without any change in the forge
- **THEN** the second run creates and changes no subscription

### Requirement: Registration triggers
The control plane SHALL register a project's webhooks when the project is created, when its repository URL changes and, for every project of a plugin exporting `webhook-registration`, once at startup. A registration SHALL run as an outbox job: it is retried on `rate-limited` and `transport` errors, and it gives up on all other errors and records them.

#### Scenario: Project created
- **WHEN** a board member creates project `AZ` on a forge with registration
- **THEN** a registration job for `AZ` is queued in the same transaction

#### Scenario: Startup after a secret rotation
- **WHEN** the webhook secret of the plugin was regenerated and the control plane starts
- **THEN** the registration for every project of that plugin runs and the subscriptions carry the new secret

#### Scenario: Name change only
- **WHEN** a board member changes only the name of project `AZ`
- **THEN** no registration job is queued

### Requirement: Registration needs a public URL
Without `publicUrl` the control plane SHALL NOT call the plugin and SHALL record the registration as failed with a message naming `publicUrl`.

#### Scenario: Instance without publicUrl
- **WHEN** the registration for `AZ` runs on an instance without `publicUrl`
- **THEN** the plugin is not called and the registration status names `publicUrl`

### Requirement: Registration status in the project settings
For a project whose forge plugin exports `webhook-registration`, the "Incoming webhook" group SHALL show the last registration result: "registered" with its time, "pending", or "failed" with its time and the plugin's error message. The group SHALL not show the masked secret or its copy buttons for that project, because Dark Factory enters the secret into the forge itself.

#### Scenario: Registered
- **WHEN** the registration for `AZ` succeeded at 10:00
- **THEN** the group shows "registered" and 10:00, and no secret field

#### Scenario: Missing permission
- **WHEN** the registration for `AZ` failed with `unauthorized` "missing permission Edit subscriptions"
- **THEN** the group shows "failed", the time and that message

### Requirement: Secret never in plugin memory
The plugin SHALL refer to the webhook secret only with the placeholder `{{webhook-secret}}`. The host SHALL replace it (see `plugin-host`, "Webhook secret in request bodies"), and nothing the plugin returns SHALL contain the secret.

#### Scenario: Registration report
- **WHEN** a registration succeeds
- **THEN** the stored status and the log events of the call do not contain the secret
