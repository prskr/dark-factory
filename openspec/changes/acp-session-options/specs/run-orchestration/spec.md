## ADDED Requirements

### Requirement: Session config options in Assign
`Assign.harness.acp.config_options` SHALL carry the session option values of the run in the order the runtime sets them: one entry `effort` with the persona's reasoning effort when it is set, otherwise none.

#### Scenario: Persona with effort
- **WHEN** `Assign` is built for a persona with reasoning effort `high`
- **THEN** `config_options` is one entry with id `effort` and value `high`

#### Scenario: Persona without effort
- **WHEN** `Assign` is built for a persona without a reasoning effort
- **THEN** `config_options` is empty
