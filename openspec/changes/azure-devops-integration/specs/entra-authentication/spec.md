# Spec Delta

## Purpose

Gets access tokens from Microsoft Entra ID through workload identity federation for plugin routes with auth scheme `entra`, so Azure DevOps is reached through a service principal without a long-lived secret (ADR-0068).

## ADDED Requirements

### Requirement: Entra configuration of a plugin entry
A plugin entry with `authScheme: entra` SHALL have `entra.tenantId` and `entra.clientId`. A missing key, or `entra` with another scheme, SHALL stop `serve` at startup with an error naming the plugin and the key.

#### Scenario: Missing client id
- **WHEN** `plugins.azure-devops` has `authScheme: entra` and `entra.tenantId` but no `entra.clientId`
- **THEN** `serve` exits at startup naming `plugins.azure-devops.entra.clientId`

#### Scenario: Entra without the scheme
- **WHEN** `plugins.github` sets `entra` and `authScheme: bearer`
- **THEN** `serve` exits at startup naming `plugins.github` and `authScheme`

### Requirement: Token by workload identity federation
The control plane SHALL read the projected service-account token from its file at each token request and exchange it at `https://login.microsoftonline.com/<tenantId>/oauth2/v2.0/token` as a client assertion for scope `499b84ac-1321-427f-aa17-267ca6975798/.default`.

#### Scenario: Token exchange
- **WHEN** the plugin needs a token and the projected token file holds `eyJ…`
- **THEN** the token endpoint receives grant type `client_credentials`, the client id, `client_assertion_type` `urn:ietf:params:oauth:client-assertion-type:jwt-bearer`, `client_assertion` `eyJ…` and the Azure DevOps scope

#### Scenario: Rotated service-account token
- **WHEN** the kubelet replaced the projected token since the last request
- **THEN** the next exchange sends the new token

#### Scenario: Token file missing
- **WHEN** the projected token file does not exist
- **THEN** the call fails as `config` naming the file and the Helm value that mounts it

### Requirement: Token cache and renewal
The control plane SHALL cache one token per plugin entry and SHALL request a new one when less than 10 minutes of its lifetime remain. Concurrent calls SHALL share one token request.

#### Scenario: Cached token
- **WHEN** two plugin calls run 5 minutes apart and the token is valid for 60 minutes
- **THEN** the token endpoint is called once

#### Scenario: Renewal
- **WHEN** a call needs a token that expires in 8 minutes
- **THEN** a new token is requested before the call

### Requirement: Token failures
A failed token request SHALL fail the plugin call as `unauthorized` with Entra's error code and description, never with the assertion, and SHALL be retried at the next call. An unreachable token endpoint SHALL fail as `transport`.

#### Scenario: Federated credential missing in Entra
- **WHEN** Entra answers `AADSTS70021`
- **THEN** the call fails as `unauthorized` with message naming `AADSTS70021`, and the log contains neither the assertion nor a token

### Requirement: Tokens never logged
Tokens and assertions SHALL be redacted in debug and display output.

#### Scenario: Debug log of a call
- **WHEN** a plugin call with an Entra token is logged at debug level
- **THEN** the log shows a redaction marker instead of the token
