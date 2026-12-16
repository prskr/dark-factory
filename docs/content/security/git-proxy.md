---
title: Git proxy
weight: 1
---

Sandboxes clone, fetch and push only through the gateway's Git smart-HTTP proxy. The proxy holds the
forge credential, restricts what a run may push, checks every pushed commit and records every push.

```mermaid
flowchart LR
  R["Runtime / git<br/>(sandbox)"] -- "https://gateway:8443/git/DF-12.git<br/>no credential" --> P["Git proxy"]
  P -- "source IP → run → task" --> P
  P -- "checks, push record" --> CP["Control plane"]
  P -- "forge credential" --> F["Forge"]
```

## Endpoint and caller

The proxy serves `https://<gateway>:8443/git/<TASK-KEY>.git` with a certificate from the instance
CA (fetch with protocol v2 and partial clone, and push). It identifies the run by the source pod IP;
an unknown source, or a path naming another task than the run's, gets `403`. Until the gateway has
its first policy snapshot it answers `503`, which the runtime retries.

## Credential injection

The proxy forwards to the project's repository URL with the project's forge credential. It drops
any `Authorization` header from the client, and never returns the credential to the client or
writes it to a log. The runtime's Git configuration has no credential helper, so nothing in the
sandbox could hold a credential either.

For a forge credential of the kind **Forgejo OAuth application** the password is the current OAuth
access token with the instance's Git user name (`agent.gitUsername`; Forgejo accepts any user name
with an access token). It is sent only to the Forgejo route whose API URL is the credential's
Forgejo; for any other route, and while the credential [needs
authorization](../integrations/forges/forgejo-oauth.md#authorization-needed), the policy snapshot has no
credential for the route and the control plane logs a warning that names the credential. See
[Connect Forgejo with an OAuth application](../integrations/forges/forgejo-oauth.md).

For a forge credential of the kind **GitHub App** the credential is a minted installation token
with the user name `x-access-token` instead of `agent.gitUsername`. Each policy snapshot carries a
token that is valid for at least 9 more minutes, or no credential when none can be obtained
(the control plane logs the credential's name). A GitHub App credential is only sent for
repositories whose route is served by the GitHub plugin with the credential's API URL; a project
on another forge gets a Git route without credential, also when it shares the reference with a
GitHub project ([Connect GitHub with a GitHub App](../integrations/forges/github-app.md)).

`http://` repositories get no route unless the instance setting `network.allowPlainHttp` is on; the
sandbox always talks HTTPS to the gateway.

## Allowed ref updates

A push is forwarded only if every ref update is:

| Ref | Allowed update |
| --- | --- |
| `refs/heads/<branch of the task>` (`factory/task/<KEY>`, or the existing branch the task works on) | create or fast-forward; under the project's `with-lease` [rewrite policy](../using/existing-branches.md#rebase-with-lease) also any other update, never a delete |
| `refs/heads/factory/wip/<KEY>` | create, update or delete (the WIP snapshot) |

Anything else (another branch, a tag, a force-push under the `never` policy, another task's
branch, the key's own `factory/task/<KEY>` while the task works on an existing branch) rejects the
whole push before the forge is contacted. Git prints the reason, prefixed with `df:`.

The sandbox of a task with a
[read-only workspace](../architecture/agent-runs.md#read-only-workspaces) (a
[chat](../using/chats.md) or a [read-only subtask](../using/delegation.md#read-only-subtasks)) may
not push at all: every ref update of such a run is rejected with `df:read-only`, whatever the ref.
The property of the task decides, not its key, and such a run has neither a task branch nor a WIP
branch. Fetching works as for a task. The guarantee covers the workspace of that task: a read-only
subtask can create tasks, and those are ordinary tasks that push their own branches.

Under `with-lease` the proxy does not check ancestry: it forwards the update with the old value
the client sent, and the forge rejects it if the branch moved since (`--force-with-lease`). The
runtime only sends such an update expecting the commit it last pushed or fetched itself. An agent
that runs `git push --force` by hand can still overwrite commits of others; every push is recorded
with the old and the new commit. Projects that cannot accept that use the policy `never`.

Which existing branch a task may hold is decided when the task is created, not by the proxy: an
agent's `create_task` only names branches that match the project's
[agent branches](../using/existing-branches.md#agent-branches); a board member may pick any branch
except the base branch and `factory/` branches in the composer.

## Push checks

Before forwarding, the proxy checks the commits a push adds (commits already on the forge are not
checked again):

| Check | Finding | Configurable per project |
| --- | --- | --- |
| Secret scan | `df:secret-scan`: rule, path, line and a masked preview; the secret itself is never stored or logged | mode `approval` (default) or `reject` |
| Commit identity | `df:identity`: author and committer email must be the commit email of the run's persona | no, always enforced |
| Commit signature | `df:signature`: every commit must carry an SSH signature of the run's persona's current signing key; the finding says "missing signature", "signed by another key" or "invalid signature" and names the commit. Not checked on the WIP branch (see [Verify persona commits on the forge](../using/verify-persona-commits.md)) | no, always enforced; always `reject`, no exception request |
| Hidden paths | `df:hidden-path`: a change to a path below a hidden glob (see [Hide files from agents](../using/hidden-paths.md)); also on the WIP branch | globs (default none); always `reject`, no exception request |
| Protected paths | `df:protected-path`: a change below a protected glob | globs (default `.dark-factory/**`, the CI workflow directories and `CODEOWNERS`) and mode. `.dark-factory/**` is the first default glob and protected like the others: a project can change its mode or remove it, and a push that changes the repository configuration or the image build files is held for approval (mode `approval`) or rejected (mode `reject`). |
| Blob size | `df:blob-too-large`: a file larger than the limit | limit (default 5 MiB) and mode |
| Linear history | `df:merge-commit` | on or off (default off) |
| Commit limit | `df:push-too-large`: more than 10,000 commits | no |
| Push size | `df:push-too-large` (HTTP 413): a push body above the maximum (default 256 MiB) | instance setting |

Pushes to the WIP branch get only the secret scan, the size limit and the hidden path check, always rejecting. The proxy exempts a push from the signature check only by its target ref, never by what the commits contain; commits that are only on the WIP branch are checked when the task branch is pushed.

**Signatures.** The runtime makes git sign every commit of the workspace through the control plane,
so the agent never holds a key and commit IDs stay as they are. The gateway checks the signatures
with the persona's public key from its snapshot (`GitRoute.signing_public_key`); it never gets a
private key. After a [key rotation](../using/verify-persona-commits.md#rotate-the-key) the
commits that were signed with the old key and are not pushed yet are rejected with "signed by
another key". The message to the agent says how to sign them again. For about a minute after a
rotation a gateway may still hold the old key: a push signed with the new key then fails with
"signed by another key" and passes once the gateway has the new snapshot.

**Approval mode.** A task-branch push rejected only by approval-mode findings raises a
`push-check-exception` request in the inbox, listing the findings. Approving it creates exceptions
for exactly these findings, and the agent's next push passes them; findings in `reject` mode stay
rejected. The agent gets a message with the masked findings either way. Board members change the
modes on the project's **Security** tab.

**Feedback messages.** A rejected push queues one message for the agent, unless an earlier one still
waits for delivery or the task already got three since its last accepted push. A message that was
discarded (the task was cancelled or marked done) no longer waits, so the next rejected push after
a resume queues a new one.

## Push records

Git traffic is not part of the **Network traffic** graph or the egress log, which show only
connections through the [egress proxy](egress-gateway.md); the push records below are its trace.

Every push attempt is stored with the control plane before the client gets an answer: run, task,
ref updates with old and new SHA, verdict, reasons, bytes and duration. A push is recorded as
`forwarding` before anything reaches the forge. If the record cannot be stored within 5 seconds, the
push is rejected (`df:audit-unavailable`).

## Upstream failures

| Proxy answer | Meaning |
| --- | --- |
| `503` | The forge is unreachable or timed out, or the gateway has no snapshot yet; the runtime retries |
| `502` | The forge rejected the credential (401, 403) or answered with another error; not retried |

Reference: [Git hardening in the runtime](https://github.com/prskr/dark-factory/blob/main/design/agent-run.md#7-git-hardening).
