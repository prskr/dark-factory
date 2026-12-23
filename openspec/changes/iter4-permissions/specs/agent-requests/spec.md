# Spec Delta

## ADDED Requirements

### Requirement: Decisions with instance-wide effect
A decision that changes the configuration of the whole instance SHALL need the permission for that configuration in addition to `approval:decide`. For `network-access` this SHALL be `egress:manage` for an approval with scope instance and for "Deny always"; approvals with scope task or project, denials and answers SHALL need only `approval:decide`. A refused decision SHALL leave the request pending.

#### Scenario: Project scope by a board member
- **WHEN** a user with only `board-member` approves the request of `DF-7` for `pypi.org:443` with scope project
- **THEN** the request is `approved` and the rule for project `DF` exists

#### Scenario: Instance scope by a board member
- **WHEN** a user with only `board-member` posts an approval of that request with scope instance
- **THEN** the response is 403 naming `egress:manage`, the request stays pending and no rule is created

#### Scenario: Instance scope by an admin who is a board member
- **WHEN** a user with `board-member` and `admin` approves that request with scope instance
- **THEN** the request is `approved` and the instance rule exists

#### Scenario: Admin without board member
- **WHEN** a user with only `admin` posts an approval of that request
- **THEN** the response is 403 naming `approval:decide` and the request stays pending

#### Scenario: Deny always by a board member
- **WHEN** a user with only `board-member` posts "Deny always" for that request
- **THEN** the response is 403 naming `egress:manage`, the request stays pending and no deny rule exists

## MODIFIED Requirements

### Requirement: Decisions
Deciding SHALL require a human with `approval:decide`, or, for a question addressed to a parent task, the agent of that task. A human SHALL be able to answer any pending question, including one addressed to a parent task. An answer SHALL carry a structured answer that fits the question ("Answer validation"). An approval SHALL carry one of the scopes the type offers. A denial MAY carry a comment.

#### Scenario: Answer by suggested answer
- **WHEN** a board member chooses the option "17" of a pending question that was migrated from the suggested answers "16" and "17", and answers
- **THEN** the question is `answered` with the id of the option labelled "17" and the deciding user

#### Scenario: Answer by option
- **WHEN** a board member chooses the option `pg17` of a single-choice question and answers
- **THEN** the question is `answered` with the selected option id `pg17` and the deciding user

#### Scenario: Text answer
- **WHEN** a board member answers a text question with "Use the **old** endpoint"
- **THEN** the question is `answered` with that text and the deciding user

#### Scenario: Human answers a question addressed to the parent
- **WHEN** a board member answers a pending question of `DF-21` addressed to `DF-20`
- **THEN** the question is `answered` by the board member and a later answer from the agent of `DF-20` fails with "already answered"

#### Scenario: Controller answers
- **WHEN** a user with only `controller` posts an answer to a pending question
- **THEN** the response is 403 naming `approval:decide` and the question stays pending
