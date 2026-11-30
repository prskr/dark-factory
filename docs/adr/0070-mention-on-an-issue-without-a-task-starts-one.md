# ADR-0070: A mention on an issue without a task starts one

- **Status:** Proposed (change `jira-issue-tracker`)
- **Date:** 2026-11-30
- **Related:** amends [ADR-0051](0051-webhook-wake-rules.md); [ADR-0015](0015-webhook-filtering-and-routing.md), [ADR-0069](0069-issue-tracker-separate-from-the-forge.md)

## Context

ADR-0051 drops a mention on an issue that has no active task. With Jira as issue tracker (ADR-0069) a mention is the only way to hand work to Dark Factory from the tracker: there is no label trigger and no reaction to status or assignee changes. A mention names one account, not a persona, and starting a task spends compute.

## Decision

- A mention on an issue whose linked tasks are all final, or that has none, starts a new task linked to that issue, for every issue tracker (forges included).
- The persona comes from a project setting, persona for tasks from mentions, unset by default. Unset: the mention is dropped as before. Choosing a persona by handle in the comment is not part of this.
- The author must pass the project's `webhook_wake` setting. For Jira, a member is a user with *Edit Issues* in the linked Jira project; Jira Service Management customers are never members.
- The first message is fixed text from the system principal naming the author, the issue key and its link. It carries no issue or comment text: the agent reads them with `read_issue` and answers with `comment_on_issue`.
- A mention on an issue with non-final linked tasks wakes them, unchanged.

## Consequences

- Projects opt in by choosing a persona; existing projects behave as before.
- An outsider can start compute only on a project set to `anyone` that has chosen a persona.
- The Jira service account needs *Administer Projects* on each linked Jira project to look up an author's permission; a refused lookup counts as not a member.
- Issue text stays out of the model context except through a tool whose result is marked untrusted (ADR-0015).

## Alternatives considered

- **Label on the issue as trigger:** a second trigger next to mentions; rejected.
- **Persona by handle in the comment text:** needs comment text in the plugin's normalized event; stays a follow-up (backlog, proposed at archive of `jira-issue-tracker`).
- **Jira group as member definition:** lower bot privilege, but one more project setting.
- **Comment text in the first message:** saves a tool call, but puts untrusted text into the prompt.
