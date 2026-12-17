## ADDED Requirements

### Requirement: Available commands forwarded
The runtime SHALL send an `AvailableCommands` agent message (`name`, `description`, `input_hint` of each command) for every `AvailableCommandsUpdate` the harness sends, and keep the latest list for the run. The list SHALL NOT be a transcript event.

#### Scenario: List after session setup
- **WHEN** the harness sends an `AvailableCommandsUpdate` with `review` and `init` after the session is ready
- **THEN** the runtime sends one `AvailableCommands` message with both commands, and no transcript event

#### Scenario: Updated list
- **WHEN** the harness sends a second update with one command
- **THEN** the runtime sends a second `AvailableCommands` message, and its kept list is the second one

#### Scenario: Harness without commands
- **WHEN** the harness never sends an update
- **THEN** the runtime sends no `AvailableCommands` message

### Requirement: Command prompts
A turn whose first queued prompt starts with `/<name>`, followed by whitespace or the end of the text, where `<name>` is a command of the runtime's current list, SHALL consist of that prompt alone, as one text block with its original text: no author line, no continuation summary, no memory block. Other queued prompts, and the summary and memory block of a first turn, SHALL wait for the next turn. The `UserMessage` and its author SHALL still be emitted at turn start.

#### Scenario: Command as the only message
- **WHEN** the list has `review` and a turn starts with the message `/review main` from "Peter Kurfer"
- **THEN** the harness receives one text block `/review main`, and the transcript shows the user message from Peter Kurfer

#### Scenario: Command followed by a message
- **WHEN** `/review` and then "Peter Kurfer: thanks" are queued
- **THEN** the first turn contains only `/review`, and the second turn contains the second message with its author line

#### Scenario: Command in the first turn of a run
- **WHEN** a run with a continuation summary starts with the message `/init`
- **THEN** the first turn contains only `/init`, and the summary and the memory block are sent with the next turn

#### Scenario: Unknown command
- **WHEN** the message is `/etc/hosts is wrong` and the list has no `etc`
- **THEN** the turn is built as for any message, with the author line

#### Scenario: List not known yet
- **WHEN** the harness has sent no list and the message is `/review`
- **THEN** the turn is built as for any message
