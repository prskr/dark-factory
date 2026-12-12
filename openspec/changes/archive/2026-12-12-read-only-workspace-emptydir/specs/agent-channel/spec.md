# Spec Delta

## ADDED Requirements

### Requirement: Unknown persona model
If the persona of a run selects a model provider that no longer exists, or a model its provider does not list, when the run's `Assign` is first built, the run SHALL end `FAILED` with a reason naming the model, and the stream SHALL be closed with `FAILED_PRECONDITION`.

#### Scenario: Model removed from its provider
- **WHEN** the persona of run R selects `glm-5.3`, its provider no longer lists it, and R's runtime connects for the first time
- **THEN** R ends `FAILED` with a reason naming `glm-5.3`, the stream is closed with `FAILED_PRECONDITION` and no harness starts
