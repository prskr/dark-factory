# ADR-0075: Project links give runs read-only clones, protected at the Git proxy

- **Status:** Proposed (change `project-links-read-only-repos`)
- **Date:** 2026-12-14
- **Related:** [ADR-0009](0009-agent-managed-workspaces-git-durable.md), [ADR-0010](0010-credentials-in-the-sandbox.md), [ADR-0029](0029-egress-gateway-and-generated-network-policies.md), [ADR-0043](0043-delegation-chain-chats-as-tasks.md), [ADR-0054](0054-filesystem-isolation-in-the-sandbox.md)

## Context

In the "home repo" pattern, agents of one project must read the code of related projects (code, manifests, docs). A run reaches one repository today, through the gateway's Git proxy, which holds the forge credential and enforces which refs a run may update. Two questions: how a project names the other repositories, and what keeps a run from changing them.

## Decision

- A project links to other **projects** of the same instance (table `project_links`, one boolean column per flag; the first flag is `read`). It never names a free repository URL. The linked project brings its repository URL, base branch, forge credential and hidden paths.
- Every run of the linking project gets a clone of each linked repository at `/data/repos/<PROJECT-KEY>`, through its own read-only Git route `/git/<TASK-KEY>/<PROJECT-KEY>.git` with the linked project's credential.
- The protection is at the Git proxy, which rejects every ref update on these routes (`df:read-only`), plus a reset to the base branch at every run start. The clones are writable for the harness under Landlock.

## Consequences

- No new place to configure repository URLs, credentials or hidden paths; a linked project's hidden paths apply to its clone.
- Opening one project's code to another is an explicit, audited decision on the project page.
- A repository that should only be read must exist as a project.
- The agent can fetch and check out any branch of a linked repository; local changes are lost at the next run start and never leave the sandbox.
- The linked project's forge credential is used for fetches in runs of another project.
- Hidden-path content of the linked project can still reach the linking project's agents through the clone's history (DF-64), as it can for the linked project's own agents.
- The runtime, which runs outside Landlock, now works in a directory the agent can write; it must follow no symlink there.
- The sibling flag `delegate` is one more column, not a new concept.

## Alternatives considered

- **Free repository URLs per project:** needs its own credential and hidden-path settings, loses the hidden paths of the owning project, and makes the trust decision implicit. Rejected.
- **A read-only Landlock rule on the clones:** stops `git fetch` and `git checkout` by the agent. The proxy already blocks every way out. Rejected.
- **Clones inside `/data/repo`:** mixes them into the work tree the runtime snapshots and pushes. Rejected.
