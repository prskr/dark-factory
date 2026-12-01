# credential-resolution Specification

## Purpose

Resolves credential references (Secret name + key) to their values at the moment of use, so secrets live only in Kubernetes Secrets in the instance namespace (ADR-0020).

## Requirements

### Requirement: Resolve references at use time
The control plane SHALL read the value a credential reference's secret reference names from the secret store each time a credential is needed, and SHALL keep values in memory only for the duration of use.

#### Scenario: Rotated Secret
- **WHEN** a Secret's value changes between two runs
- **THEN** the second run receives the new value

#### Scenario: Missing key
- **WHEN** the Secret exists but lacks the referenced key
- **THEN** resolution fails with an error naming the secret reference, without any value

#### Scenario: Backend failure
- **WHEN** reading the Secret fails in the backend (API error, timeout, forbidden)
- **THEN** resolution stops with an error that contains no value and does not fall back to a previously resolved value

#### Scenario: Reference the store refuses
- **WHEN** a credential reference holds `k8s://Claude/token` and a run needs it
- **THEN** resolution fails with an error naming `k8s://Claude/token` as invalid for the secret store, without any Kubernetes API request

### Requirement: Secret values never logged
Resolved values SHALL be wrapped so that debug and display output redact them.

#### Scenario: Debug logging
- **WHEN** a resolved credential is logged at debug level
- **THEN** the log shows a redaction marker instead of the value
