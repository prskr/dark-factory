# Proposal: credential kinds and GitHub App authentication

## Why

A project's forge credential is always a fixed token today: a long-lived personal access token of a bot account, read from the secret store and sent as it is by the plugin host (`crates/df-plugins`) and by the gateway's Git proxy. Such a token belongs to a person-like account, does not expire unless someone sets an expiry, and has to be renewed by hand. A GitHub App avoids all three: Dark Factory mints a one-hour installation token on demand, and access lasts until the App is uninstalled. This is change 4 of 6 of the secret storage plan. It builds on change 1 (`secret-store-opaque-ref`, ADR-0065) and lays the ground for change 3 (`oauth-grant-storage`), which adds the credential kind `oauth` on top of it.

## What Changes

- **BREAKING** A credential reference gets a **credential kind**: `token` (today's behavior; the secret reference names the token) or `github-app` (the secret reference names the App's private key; the reference also holds the App ID, the installation ID and the GitHub API URL). A migration adds the columns; every existing reference becomes `token`. `CredentialRef` in `df-core` moves `secret_ref` into the kinds, so every user of it changes.
- New seam `CredentialTokens` in `df_core::seams`: the token a credential acts with right now, valid for at least the renewal margin, with its expiry, and `reject` for a token the upstream refused. The plugin host and the gateway's policy snapshot get their forge tokens only through it. A fixed token is read from the secret store at each use, as today. Change 3 implements the seam for `oauth`.
- **GitHub App**: the control plane signs a JWT (RS256, valid at most 10 minutes) with the private key and calls `POST <api URL>/app/installations/<id>/access_tokens`. It keeps the installation token **in memory only**, per control plane replica, and mints a new one when less than the renewal margin is left (10 minutes, or half the lifetime if shorter), or after a forge request of a plugin call got HTTP `401` (one retry of that call). No GitHub App token is written to the database or the secret store. A failed mint pauses that credential for the wait GitHub asks for, or 5 s, and a plugin call waits out the pause and retries; a still-valid token is kept while renewal fails; a rate limit (`429`, or a `403` GitHub marks as one), a `5xx` or a timeout fails the call as retryable, so callers retry instead of giving up.
- A `github-app` credential and its JWT go only to an API URL that the operator routed to the GitHub plugin, and only for projects on that route. The form offers only those API URLs, and the gateway snapshot checks each project's Git route separately.
- The Git proxy sends a minted GitHub token with user name `x-access-token`; the policy snapshot (refreshed at least every 60 s) carries a token that is valid for at least 9 more minutes whenever minting works. No protobuf change: `ForgeCredential` already has `username` and `password`.
- The plugin WIT does not change. The host still sets the `Authorization` header. For a GitHub App it also gives the plugin the non-secret setting `bot-login` (`<app-slug>[bot]`, read with `GET /app` at each mint), because the account behind the token is the App's bot.
- GitHub plugin: `whoami` returns `bot-login` when the host sets it. Author roles treat the App's bot as `bot` in REST form (`<slug>[bot]`) and in GraphQL form (`<slug>`, actor type `Bot`).
- Webhook filters: a comment that mentions `@<slug>` or `@<slug>[bot]` addresses the App's bot.
- Credential form: a "Kind" choice, with "App ID", "Installation ID" and "API URL" for GitHub App. Model providers and MCP servers accept only `token` references; a project's forge credential accepts `token` and `github-app`.
- Docs: a new page "Connect GitHub with a GitHub App" (create the App, its permissions, install it, store the key, create the credential reference).
- Tech debt in files this change touches: TD-25 (structured log fields in `supervise_listeners`), TD-26 (one stop-wait helper in `df-core` where a dropped sender means stop, replacing `stop_requested` in `df-agent-channel` and `stopped` in `dark-factory`; `Scheduler::start_runs` inlined), TD-118 (`df-web` tests use `df-db`'s `set_status_for_test` through a new `df-db` `test-util` feature) and TD-21 (`terminationGracePeriodSeconds: 40` on the control-plane Deployment). Each entry file is deleted.

## Capabilities

### New Capabilities

- `credential-tokens`: credential kinds, how a credential yields its token, the renewal margin, the GitHub App token mint and its in-memory cache, and the bot account of an App.

### Modified Capabilities

- `plugin-host`: the injected credential comes from the credential's kind; a `401` with an expiring token gets a new one and retries once; the host sets `bot-login` for a GitHub App.
- `git-proxy`: the forge credential may be a minted token with its own Git user name.
- `github-integration`: bot login and author roles of a GitHub App's bot.
- `forge-webhooks`: a mention of the App's slug addresses the bot.
- `configuration-management`: credential kind in the credential form; which kinds each consumer accepts.

## Out of scope

- The credential kind `oauth`: change 3 of the secret storage plan (`oauth-grant-storage`) adds the kind and its storage; changes 5 (Forgejo OAuth applications) and 6 (MCP OAuth) add the flows and allow it in the pickers. Backlog row "OAuth grant credentials for forges".
- A credential kind for workload identities.
- An App-level webhook (one webhook for all installations, configured on the App) instead of repository webhooks.
- Creating the App from a manifest through the UI: DF-181.
- Finding the installation ID automatically from the repository (`GET /repos/{owner}/{repo}/installation`): DF-182.
- One GitHub App per persona: rejected (ADR-0062 keeps one forge account).
- Sharing GitHub App tokens between replicas (database or secret store): rejected; they stay in memory (ADR-0068).
- TD-8 (provider teardown blocks the scheduler loop), TD-9 (session teardown awaited inline), TD-17 (tool-call timeouts and drain budgets), TD-49 (flow reasons as string literals) and TD-106 (webhook helpers copied between the forge plugins): unrelated refactors, each its own change.
- TD-68 (keep-alive tests of `df-agent-channel` wait on real deadlines; this change only touches that file's stop helper and its test helper), TD-115 (a failed webhook delivery is lost until redelivered; `dark-factory/src/forge.rs` is touched only for the token wiring), TD-116 (`tasks.rs` and `task_events.rs` depend on each other; `task_events.rs` only gets the `test-util` helper) and TD-127 (the GitHub plugin's default `extraHosts`; `policy.rs` only gets the 401 flag): the files are touched, the entries are unrelated and stay open.

## Impact

- **Code**: `df-core` (`seams.rs`: `CredentialKind`, `CredentialRef`, `CredentialTokens`; `webhooks.rs`: mention match), `df-db` (migration, `catalog.rs`, `projects.rs`, `egress.rs`, `mcp_servers.rs`, `model_providers.rs`, `audit.rs`, `.sqlx/`), `df-plugins` (new module `auth` with the token implementation and the GitHub App mint; `forge.rs`, `router.rs`, `policy.rs`), `df-gateway-control` (`snapshot.rs`, `inference_routes.rs`, `mcp_servers.rs`), `df-web` (credential form and lists, pickers), `dark-factory` (wiring, combination by kind), `plugins/github` (`whoami`, author roles, settings), `df-e2e` seed, `df-agent-channel` (`session.rs`), `df-orchestrator` (`scheduler.rs`), Helm chart (control-plane Deployment); `df-db` gets a `test-util` feature, listed in `docs/architecture.md`.
- **Dependencies**: `df-plugins` gets `reqwest` (workspace), `rustls` (PEM parsing, workspace), `base64`, `serde`, `serde_json` and `jiff` (workspace). No new workspace dependency. `docs/architecture.md` lists `CredentialTokens` under the `df-core` seams.
- **APIs**: `CredentialRef` and the new `CredentialTokens` seam. No protobuf or WIT change. New host-set plugin setting `bot-login`.
- **Depends on**: changes `secret-store-opaque-ref` (`SecretRef`, `CredentialRef.secret_ref`) and `secret-store-plugins` (`SecretStores` with the cached `credentials` view, the scheme choice in the credential form), both on `main`. Change `oauth-grant-storage` builds on this change and uses the names of design D1–D3.
- **Domain model**: adds the glossary terms **Forge credential**, **Credential kind**, **Fixed token**, **Minted token** and **Renewal margin**, and widens **Credential reference** from "a named secret reference" to a named credential whose kind says what it holds (`product/GLOSSARY.md`, section "Secrets"). Adds ADR-0068 "Forge credentials can mint short-lived tokens". ADR-0062 stays; its consequence on verified commit badges is noted in ADR-0068.
