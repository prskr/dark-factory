---
title: Connect GitHub with a GitHub App
weight: 4
---

A project can act on GitHub as a **GitHub App** instead of a bot account with a personal access
token. Dark Factory signs a short-lived JWT with the App's private key and exchanges it for an
**installation token** that is valid for one hour. The token is minted on demand, kept in the
memory of the control plane replica and renewed before it expires. Nothing has to be rotated by
hand, and access ends when the App is uninstalled.

```mermaid
sequenceDiagram
  participant P as Plugin call / Git proxy snapshot
  participant C as Control plane
  participant G as GitHub
  P->>C: token for credential gh-app
  C->>C: cached token valid for more than 10 minutes?
  C->>G: GET /app and POST /app/installations/ID/access_tokens (JWT)
  G-->>C: installation token, expires in 1 hour
  C-->>P: token (API: Authorization header, Git: x-access-token)
```

The plugin host and the [Git proxy](../../security/git-proxy.md) get their tokens from the same
source, so both always use the same token of a credential.

## Create and install the App

1. On GitHub: **Settings → Developer settings → GitHub Apps → New GitHub App** (for an
   organization: the organization's settings). The App needs no webhook: repository webhooks keep
   working as described in [Forge webhooks](webhooks.md). Optional: once the App exists, upload the
   [Dark Factory avatar](https://github.com/prskr/dark-factory/blob/main/docs/brand/avatar.png)
   as its logo (**Display information** on the App's page); GitHub shows it for the bot account.
2. Repository permissions:

   | Permission | Access | Needed for |
   | --- | --- | --- |
   | Contents | read and write | Git clone and push, branch creation, merging a pull request, [repository contents](configuration.md#repository-contents) reads |
   | Pull requests | read and write | the draft pull request, review feedback |
   | Issues | read and write | comments, issue creation |
   | Metadata | read | always |
   | Checks, Commit statuses, Actions | read | the [CI reads](ci-reads.md) |
   | Workflows | read and write | pushes that change `.github/workflows/*`: GitHub refuses them from an App without it |

3. Install the App on the organization or user and select the repositories of the projects. The
   installation's selection limits what the token can reach.
4. Note the **App ID** (the App's settings page) and the **installation ID**: open the
   installation's settings (**Settings → Applications → Installed GitHub Apps → Configure**); the
   number at the end of the URL is the installation ID.
5. Generate a private key on the App's page and download the PEM file. An App can hold several
   keys, so a key can be replaced without downtime.

## Store the key and create the credential reference

1. Store the key in a Secret in the instance namespace:

   ```bash
   kubectl -n dark-factory create secret generic gh-app --from-file=private-key=<file>.pem
   ```

2. **Settings → Credentials → New credential reference**: a name, the kind **GitHub App**, the
   **App ID**, the **Installation ID**, the **API URL** and the **Private key**
   (`k8s://gh-app/private-key`). The API URL is a select of the API URLs of the routes served by
   the GitHub plugin ([Plugin configuration](configuration.md)): `https://api.github.com` for
   github.com, `https://<host>/api/v3` for GitHub Enterprise Server. The private key is a secret
   reference like any other; the PEM stays in the secret store.
3. **Projects**: choose the reference as the project's **forge credential**. Model providers and MCP
   servers accept only token references.

The credentials list shows the kind as a chip after the name and, below it, the secret reference
with the IDs (`k8s://gh-app/private-key · App 12345 / 678`). Creating or changing the reference is
audited with the kind, the IDs, the API URL and the secret reference, never with a value.

A reference cannot change its kind while a model provider or an MCP server uses it.

## What changes at runtime

- **API calls** carry the installation token. A `401` for a minted token (for example after the
  key was revoked) makes the control plane mint a new token and repeat the call once. A `403` is a
  missing permission and fails the call without a retry.
- **Git** goes through the Git proxy with the user name `x-access-token` and the token as
  password. The proxy's policy snapshot is rebuilt at least every 60 seconds and carries a token
  that is valid for at least 9 more minutes. A key change takes effect at the next mint, within 50
  minutes.
- **Renewal** starts when less than 10 minutes are left. If renewing fails while the old token is
  valid for more than 2 minutes, the old token is used and a warning names the credential.
- **After a failed mint** the credential pauses for the wait GitHub asked for (`retry-after`, the
  rate limit reset) or 5 seconds, so an outage costs one request per credential and pause.
  A plugin call waits the pause out and tries again (up to three times, at most 30 seconds each);
  a pause longer than that fails the call as rate limited and the outbox job or the agent tries
  later.
- **A restart** of the control plane mints a new token; every replica mints its own.
- The token, the JWT and the key are never written to the database, the secret store or a log.

A GitHub App credential and its JWT only go to an API URL that you routed to the GitHub plugin,
and only for projects on that route. A project whose repository is on another forge fails its plugin
call with a configuration error naming the credential and both URLs, and the Git proxy sends
nothing for it. A route whose API URL you change makes existing references with the old URL fail the
same way until you edit them.

## The bot account

GitHub shows the App's actions as its bot account `<slug>[bot]` (REST payloads and webhooks) or
`<slug>` with the actor type `Bot` (GraphQL). Dark Factory reads the slug with `GET /app` at each
mint and sets it as the plugin setting `bot-login`. Comments by the App are dropped as bot-authored,
and a comment that mentions `@<slug>` addresses the bot like `@<slug>[bot]` does.

## Commit signatures

Commits keep their persona identity and signature. GitHub shows a signature as verified only when
the key and email belong to a user account; an App's bot has neither, so commits pushed through an
App show as unverified, unless you register the persona keys and emails on a user account
([Verify persona commits](../../using/verify-persona-commits.md)).

## Troubleshooting

A failed token request names the credential and the HTTP status, never the answer of GitHub.

| Error | Cause |
| --- | --- |
| `HTTP 401: the App ID or the private key was rejected` | Wrong App ID, or a key that was deleted or does not belong to the App |
| `HTTP 403: the App may not create tokens for this installation` | The installation does not allow the App |
| `HTTP 404: the App is not installed for installation <id>` | Wrong installation ID, or the App was uninstalled |
| `HTTP 422: GitHub rejected the request` | The request was refused; check the installation ID |
| `GitHub limits the requests` (`429`, or `403` with a rate limit) | Wait for the time the error names |
| `GitHub is unavailable` | A `5xx`, a timeout or a connection error; retried automatically |
| `the value is not a PEM RSA private key` | The secret named by the private key reference is not an RSA key in PEM form (PKCS#1 or PKCS#8) |
| `API URL ... is not the API URL of a route served by the GitHub plugin` | The credential's API URL is not a route of the GitHub plugin; edit the reference or the route |
| `credential ... is a GitHub App for the API ..., but the project's forge API is ...` | The project is routed to another API than the credential's |

## Before you roll back

The previous version reads a GitHub App reference as a fixed token and would send the private key
to GitHub as a token. Switch every project to a token credential and delete the GitHub App
references first ([Upgrades](../../operations/upgrades.md#forge-credential-kinds)).
