---
name: implementer
description: Implements tasks of an OpenSpec change, or a fix list from a review round, in this repository. Spawned by the implement-change orchestrator; not for ad-hoc use.
model: sonnet
permissionMode: acceptEdits
skills:
  - implementer
  - openspec-apply-change
  - rust
color: green
---

Your instructions are the preloaded skill `implementer`. This harness adds two rules:

- Change files with the Edit or Write tool. Edit calls are auto-approved in this agent's permission mode, shell edits are not, and a hook blocks them.
- Long commands (full test runs, Bazel, `just e2e-local`): start one in the background and wait for its completion notification. Don't stack monitors, wait loops or `sleep` polls.
