# Spec Delta

## ADDED Requirements

### Requirement: Cancel tool in a chat run
A chat run SHALL also be offered `cancel_subtask`, in addition to the tools of requirement "Tools of a chat run"; its calls SHALL NOT get the tool error that other tools outside that list get.

#### Scenario: Cancel from a chat
- **WHEN** a run of `DF-12-CHAT` connects and its agent calls `cancel_subtask` for `DF-40`, which the chat created
- **THEN** `Assign.tools` contains `cancel_subtask` and `DF-40` is `cancelled`
