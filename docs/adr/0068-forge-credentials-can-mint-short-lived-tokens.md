# ADR-0068: Forge credentials can mint short-lived tokens

- **Status:** Proposed (change `forge-auth-modes`)
- **Date:** 2026-11-30
- **Related:** [ADR-0002](0002-wasi-plugins-wasmtime-component-model.md), [ADR-0020](0020-configuration-in-database.md), [ADR-0062](0062-persona-identity.md), [ADR-0063](0063-generated-per-persona-signing-keys.md), [ADR-0065](0065-secret-references-are-opaque-strings.md)

## Context

A project's forge credential was always a fixed token: a personal access token of a bot account in the secret store. The plugin host sent it in `Authorization`, and the Git proxy got it in every policy snapshot. Such a token belongs to a person-like account and has to be renewed by hand. A GitHub App gets one-hour installation tokens on demand, signed with its private key, and keeps access until it is uninstalled. Forgejo OAuth applications (change 5 of the secret storage plan) also yield expiring access tokens.

Two questions had real alternatives: where the App settings live, and where minted tokens are kept.

## Decision

- **The credential kind belongs to the credential reference.** A credential reference is a fixed token or a GitHub App (App ID, installation ID, GitHub API URL, secret reference to the private key); change 3 adds OAuth (ADR-0066). Projects pick a forge credential as before, so two projects on one forge can use two installations.
- **One seam yields every credential's token.** The plugin host and the Git proxy's snapshot both ask `CredentialTokens` for the token of a credential and never read the secret store for forge tokens themselves. Plugins still never see a credential, and the plugin WIT does not change.
- **One renewal margin for every kind.** A token is handed out only while it is valid for longer than 10 minutes, or half its lifetime if that is shorter.
- **GitHub App tokens stay in process memory.** Each control plane replica mints its own tokens and mints again when the margin is reached or after the forge rejected one. No GitHub App token is written to the database, the secret store or a log.
- **A GitHub App token is only used on its forge.** The credential's API URL must equal the API URL of the project's forge route, and the form offers only the API URLs of configured routes.
- **Each consumer names the kinds it accepts.** Model providers and MCP servers use fixed tokens only, so a private key never serves as a bearer token.

## Consequences

- No person has to renew a GitHub App credential; uninstalling the App ends access.
- Forge actions appear as `<slug>[bot]`. The GitHub plugin and the webhook filter recognize the App's bot in its REST form (`<slug>[bot]`) and its GraphQL form (`<slug>`, actor type `Bot`).
- Commits keep their persona identity and signature (ADR-0062, ADR-0063), but GitHub cannot mark them verified through the App's bot account, which has no keys or emails. An operator who wants verified badges registers persona keys and emails on a user account.
- Several replicas mint several tokens for one credential. GitHub allows this; nothing needs coordination.
- A private key change takes effect at the next mint, at most 50 minutes later, or at once after a rejected token.
- A rollback to an image without credential kinds would treat a GitHub App reference as a fixed token; such references must be removed first.

## Alternatives considered

- **App settings in `plugins.<name>.settings`:** one App and one installation per plugin. Rejected: an installation is per organization, and the Git proxy looks credentials up per project anyway; this needed a second per-project mapping.
- **GitHub App tokens shared through the database or the secret store:** fewer mints. Rejected: it stores a bearer token at rest for a saving of a few requests per hour. Change 3's encrypted storage is for OAuth grants, which must persist because they cannot be minted again.
- **The API URL taken from the project's route instead of the credential:** no extra field. Rejected: the seam would need a forge-specific argument, and an App is registered on exactly one GitHub instance anyway.
- **A JWT/OAuth library for the App JWT:** one fixed token shape signed with `ring`, which is already in the workspace, is shorter than adapting a general library.
