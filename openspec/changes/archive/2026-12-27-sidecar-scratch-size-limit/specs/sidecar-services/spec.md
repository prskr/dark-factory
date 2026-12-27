# Spec Delta

## ADDED Requirements

### Requirement: Sidecar scratch size limit
A sidecar with a scratch path MAY have a scratch size limit, a Kubernetes quantity above zero. It SHALL limit the scratch directory only. Without it, the scratch directory SHALL have no size limit. A scratch size limit without a scratch path SHALL be refused.

#### Scenario: Scratch directory with a size limit
- **WHEN** an admin saves sidecar `postgres` with scratch path `/var/lib/scratch` and scratch size limit `2Gi`
- **THEN** it is stored, and the sidecar's page shows both values again

#### Scenario: Size limit without a scratch path
- **WHEN** an admin saves sidecar `playwright` with scratch size limit `512Mi` and no scratch path
- **THEN** the form shows the validation error "Set a scratch path, or leave this empty." at the scratch size limit and nothing is stored

#### Scenario: Invalid size limit
- **WHEN** an admin saves a sidecar with a scratch path and scratch size limit `0` or `lots`
- **THEN** the form shows the validation error "Use a Kubernetes quantity above zero such as 1Gi." at the scratch size limit and nothing is stored

## MODIFIED Requirements

### Requirement: Sidecar definition
Users with the `admin` role SHALL create, edit, reorder and delete up to 5 sidecars per project, each with name, image, command and args, ports, env, resources, start probe (`tcp`, `http` or `none`), start timeout, scratch path and size limit, purpose (at most 500 characters), MCP endpoint, shared directory (default off) and repository files. Every change SHALL be audited. Board members without `admin` and agents SHALL have no way to create or change sidecars.

#### Scenario: Playwright sidecar
- **WHEN** an admin adds sidecar `playwright` to project `DF` with image `mcr.microsoft.com/playwright/mcp@sha256:…`, port 8931, MCP endpoint on 8931 with path `/mcp`, requests `500m`/`1Gi`, limits `2`/`2Gi` and shared directory on
- **THEN** the sidecar is stored, listed on the Sidecars tab of `DF`, and an audit entry names the change

#### Scenario: Image without digest
- **WHEN** an admin enters image `postgres:17` without a digest
- **THEN** the form shows the hint "Pin a digest (postgres:17@sha256:…) so every run uses the same image." and saving succeeds

#### Scenario: Sixth sidecar
- **WHEN** project `DF` has 5 sidecars and an admin adds another
- **THEN** the form shows a validation error and nothing is stored

#### Scenario: Board member without admin
- **WHEN** a user with only `board-member` posts a new sidecar for project `DF`
- **THEN** the request is refused with `403` and nothing is stored

### Requirement: Sidecar resources
A sidecar MAY set CPU and memory requests and limits and an ephemeral storage request, but no ephemeral storage limit; each missing value SHALL come from `sandbox.sidecarDefaultResources`, and the form SHALL show the instance defaults as placeholders of empty resource fields. A CPU or memory request SHALL be at most its limit.

#### Scenario: Sidecar without resources
- **WHEN** an admin saves sidecar `postgres` without requests and limits and the chart defaults apply
- **THEN** it is stored, and its container in later pods has requests `100m`/`128Mi` and limits `1`/`1Gi`

#### Scenario: Own memory limit
- **WHEN** sidecar `playwright` sets only a memory limit of `2Gi`
- **THEN** its container gets the memory limit `2Gi` and the other values from `sandbox.sidecarDefaultResources`

#### Scenario: Request above limit
- **WHEN** an admin saves a sidecar with memory request `4Gi` and limit `2Gi`
- **THEN** the form shows the validation error "The request is above the limit of 2Gi." at the memory request

#### Scenario: Ephemeral storage request above the scratch size limit
- **WHEN** an admin saves sidecar `postgres` with ephemeral storage request `3Gi`, a scratch path and scratch size limit `2Gi`
- **THEN** it is stored, because the request also covers the writable layer and the logs
