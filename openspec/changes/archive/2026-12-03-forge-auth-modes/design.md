# Design: credential kinds and GitHub App authentication

## Context

See proposal.md, "Why". Current state on `main`, with changes 1 (`secret-store-opaque-ref`) and 2 (`secret-store-plugins`) implemented and archived:

- A project has an optional forge credential (`projects.forge_credential_id` → `credential_refs`). `CredentialRef { id, name, secret_ref }` (`df_core::seams`); `credential_refs.secret_ref` came with migration `20261201000001_credential_secret_ref.sql`. `credential_refs` is shared by projects, model providers and MCP servers.
- Secret stores (ADR-0067): `df_core::SecretStores` routes a reference by scheme to the Kubernetes store or a secret store plugin. It hands out two views: `credentials` (through the read cache, `secretStore.cacheTtlSeconds`, default 30 s) for operator-provided credentials, and `direct` (never cached) for generated secrets. `SecretStores::check` is the static check of a reference by its store. `dark-factory serve` passes `secrets.credentials` to the forge client and the policy service (`crates/dark-factory/src/main.rs`).
- The credential form (`crates/df-web/src/config_pages/credentials.rs`) has a scheme choice when more than one store is served, and checks the reference with the grammar and `SecretStores::check`.
- Two places read the token behind a forge credential, both through the `credentials` view (`SecretStore::get`):
  - the plugin host: `PluginForgeClient::credential` (`crates/df-plugins/src/forge.rs`) reads it once per call, and `HttpPolicy` (`policy.rs`) sets `Authorization: <authScheme> <token>` on requests to the route's API host;
  - the gateway's policy snapshot: `forge_credentials` (`crates/df-gateway-control/src/snapshot.rs`) puts `ForgeCredential { username: agent.gitUsername, password: token }` per credential into every snapshot. Snapshots are rebuilt on database notifications and at least every 60 s (`policy_service::REFRESH`).
- The control plane is `dark-factory serve`; `df-plugins` and `df-gateway-control` run in the same process. Several replicas may run.
- The route of a project (`df_core::routing::RoutingTable::resolve`) gives the plugin, the API base URL (`apiUrl`, for github.com `https://api.github.com`, for GitHub Enterprise Server `https://<host>/api/v3`) and the auth scheme.
- The GitHub plugin finds its own account with GraphQL `viewer { login }` (`plugins/github/src/api/feedback.rs`); author roles and the webhook filter (`df-orchestrator/src/webhooks.rs`, `wakes`) compare logins with it. Mentions are parsed as `@[A-Za-z0-9-]+` (`plugins/github/src/webhook.rs`).
- Change 3 of the secret storage plan (`openspec/changes/oauth-grant-storage`, proposed on `main`) builds on this change: it adds the credential kind `oauth`, makes `credential_refs.secret_ref` nullable for that kind only, replaces `credential_refs_kind` keeping all of its conditions, adds `UNIQUE (id, kind)`, adds the error variant `NotConnected`, and implements `CredentialTokens` for `oauth` in `df-orchestrator` with the `credentials` view and this change's `is_fresh`. Its design D1, D6 and D8 use the names of this design. This change is implemented first.
- The backlog lives in Kaneo (`product/iterations/roadmap.md` is gone). Follow-ups below are named by title; their Kaneo keys are added when the tasks are created.

GitHub behavior this design relies on. Checked on 2026-11-30 against GitHub's documentation, where it states the behavior. Items the documentation does not state were checked with a test App on 2026-12-02 (task 1.1).

- G1: App JWT: RS256; `iat` 60 s in the past against clock drift; `exp` "no more than 10 minutes into the future"; `iss` the client ID or the App ID (GitHub recommends the client ID; the App ID stays accepted). The JWT goes in `Authorization: Bearer`. Source: [Generating a JWT for a GitHub App](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-json-web-token-jwt-for-a-github-app).
- G2: the downloaded private key is a PEM file in "PKCS#1 RSAPrivateKey format"; an App can have up to 25 keys, so a key can be rotated without downtime. Source: [Managing private keys for GitHub Apps](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps).
- G3: `POST /app/installations/{installation_id}/access_tokens` with the JWT answers `201` with `token` and `expires_at` (both required), and the token expires after one hour. Other statuses: `401`, `403`, `404`, `422`. Optional body: `repositories`, `repository_ids` and `permissions`. Sources: [REST API: Apps](https://docs.github.com/en/rest/apps/apps), [Authenticating as a GitHub App installation](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/authenticating-as-a-github-app-installation).
- G4: "In most cases, you can use `Authorization: Bearer` or `Authorization: token`" for a token. For Git over HTTPS the installation token is the password, with user `x-access-token`, and the App needs the Contents permission. Source: the installation page above. Checked with a test App on 2026-12-02: `Authorization: token <installation token>` and `Bearer` both answer `200` on the REST API, and `git ls-remote https://x-access-token:<token>@github.com/<repo>.git` works.
- G5: `GET /app` with the JWT returns `slug` (the field is optional in the schema; D5 treats a missing slug as a mint error). The documentation does not state how the bot is named. Checked with a test App on 2026-12-02: REST has `login: "<slug>[bot]"`, `type: "Bot"` (comment author, `GET /users/<slug>[bot]`); GraphQL authors of issues and comments have `__typename: "Bot"`, `login: "<slug>"`; `user(login: "<slug>")` is not found. GraphQL `viewer` with an installation token returns `__typename: "User"` and `login: "<slug>[bot]"` (the REST form), and REST `GET /user` is refused (`Resource not accessible by integration`). D6 and D7 do not depend on `viewer`: the host sets `bot-login`, and the author match uses the `Bot` type. Also reported by [triage-factory#1202](https://github.com/sky-ai-eng/triage-factory/pull/1202) and [DiffSentry#163](https://github.com/mk7luke/DiffSentry/pull/163).
- G6: "You cannot use the same name as an existing GitHub account, unless it is your own user or organization name." Source: [Registering a GitHub App](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app). A user account can still take a bare slug that is free or becomes free later. Developer reports warn about this, so D7 checks `__typename: "Bot"` and does not match by name alone.
- G7: to start workflows, "you can use a GitHub App installation access token or a personal access token instead of `GITHUB_TOKEN`"; pull request workflows then also start without the approval step. Source: [Triggering a workflow](https://docs.github.com/en/actions/using-workflows/triggering-a-workflow).

## Goals / Non-Goals

**Goals:**

- One seam through which every credential's token is obtained, so the plugin host and the Git proxy never use different tokens for one credential, and changes 3, 5 and 6 add kinds and consumers without a second path.
- The credential kind `github-app` end to end: plugin calls, Git fetch and push, bot detection, webhooks.
- No GitHub App token outside process memory.

**Non-Goals:**

- The credential kind `oauth`: change 3 of the secret storage plan (`oauth-grant-storage`) adds the kind, its storage and its `CredentialTokens` implementation; changes 5 (Forgejo OAuth applications) and 6 (MCP OAuth) add the flows and allow it in the pickers. Backlog row "OAuth grant credentials for forges".
- A credential kind for workload identities (a token the platform supplies, no secret).
- An App-level webhook. Repository webhooks keep working with an App.
- Creating the App from a manifest: DF-181.
- Finding the installation ID from the repository: DF-182.
- Restricting a minted token to the project's repository (`repositories` in the mint request): rejected for now. The installation's repository selection on GitHub already limits it, and one cached token per credential keeps the cache simple. Revisit with the backlog row above.
- Sharing GitHub App tokens between replicas: rejected (ADR-0068).
- A separate crate for the token implementations: rejected for now. `df-plugins` already has the HTTP and `ring` dependencies, and the binary wires the seam; move it when a third implementation outside `df-orchestrator` appears.

## Decisions

### D1: The credential kind is part of the credential reference

```rust
// df_core::seams
pub struct CredentialRef {
    pub id: CredentialRefId,
    pub name: String,
    pub kind: CredentialKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum CredentialKind {
    /// A fixed token; `secret_ref` names it.
    Token { secret_ref: SecretRef },
    /// A GitHub App installation; `secret_ref` names the App's private key (PEM).
    GitHubApp { secret_ref: SecretRef, app_id: u64, installation_id: u64, api_url: ApiUrl },
    // Change 3 adds `OAuth`, which has no secret reference.
}
```

- `secret_ref` moves from `CredentialRef` into the kinds that have one (handover of change 3). Callers that need a fixed token match on `Token`.
- `ApiUrl`: a newtype for the GitHub API base URL, built with the normalization the routing table already applies to a route's `apiUrl` (`routing::normalize_api_url`, made public for this: lower-case host, default port and trailing `/` removed, `https` unless plain HTTP is allowed). The credential's URL and the route's URL are then compared as exact strings. No new dependency in `df-core` (it already uses `url`).
- Serialized flat with the tag `kind` (`"kind": "github-app", "secret_ref": "k8s://gh-app/private-key", "app_id": 12345, "installation_id": 678, "api_url": "https://api.github.com"`); the audit entries use this shape.
- Why on the credential reference and not in `plugins.<name>.settings`: the installation ID differs per GitHub organization, so two projects on one forge can need two installations. Projects already choose their credential, and the Git proxy already looks credentials up per project. ADR-0068.
- Why the API URL is on the credential and not taken from the project's route: an App is registered on exactly one GitHub instance, so where its tokens are minted is a property of the App. The seam then needs no forge-specific argument (D2). D4 checks that the credential's API URL equals the route's API URL wherever a token is used.

Migration `<timestamp>_credential_kind.sql` (after the one of `secret-store-opaque-ref`):

```sql
ALTER TABLE credential_refs
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'token',
    ADD COLUMN github_app_id BIGINT,
    ADD COLUMN github_installation_id BIGINT,
    ADD COLUMN github_api_url TEXT;
ALTER TABLE credential_refs
    ADD CONSTRAINT credential_refs_kind CHECK (
        (kind = 'token'
            AND github_app_id IS NULL AND github_installation_id IS NULL AND github_api_url IS NULL)
        OR (kind = 'github-app'
            -- IS NOT NULL first: a comparison with NULL is NULL, and a CHECK accepts NULL.
            AND github_app_id IS NOT NULL AND github_installation_id IS NOT NULL
            AND github_api_url IS NOT NULL
            AND github_app_id > 0 AND github_installation_id > 0
            AND github_api_url ~ '^https?://' AND octet_length(github_api_url) <= 2048));
```

- Change 3 drops `credential_refs_kind` by this name, adds `oauth` to it, makes `secret_ref` nullable for `oauth` only and adds `UNIQUE (id, kind)`. The names `kind`, `github_app_id`, `github_installation_id`, `github_api_url` and `credential_refs_kind` are fixed for that. Its replacement must keep every condition above: for `token` and `oauth` all three GitHub columns `NULL`; for `github-app` both IDs `> 0` and the URL condition; `secret_ref` `NULL` exactly for `oauth`.
- The default stays, so the previous image can still insert references after a rollback (Migration Plan). `df-db` always writes the kind and maps the columns to `CredentialKind`; a row that does not map is `DbError::InvalidData` naming the id. Every query that builds a `CredentialRef` (`catalog.rs`, `projects.rs`, `egress.rs`, `mcp_servers.rs`, `model_providers.rs`) selects the columns; `.sqlx/` is regenerated.

### D2: The `CredentialTokens` seam

Several crates consume it (`df-plugins`, `df-gateway-control`; later the MCP side of change 6), so it lives in `df_core::seams` (architecture rule 6):

```rust
/// The token a credential acts with right now.
#[derive(Debug, Clone)]
pub struct CredentialToken {
    pub value: SecretString,
    /// When the token stops working; `None` for a fixed token.
    pub expires_at: Option<jiff::Timestamp>,
    /// The Git user name this token needs (`x-access-token` for a GitHub App);
    /// `None`: the instance's `agent.gitUsername`.
    pub git_username: Option<&'static str>,
    /// The login of the account the token acts as, when the kind knows it
    /// (`<slug>[bot]` for a GitHub App); `None` for a fixed token.
    pub bot_login: Option<String>,
}

#[async_trait]
pub trait CredentialTokens: Send + Sync {
    /// The token of `credential`, valid for at least the renewal margin (D3).
    async fn token(&self, credential: &CredentialRef) -> Result<CredentialToken, CredentialTokenError>;
    /// The upstream rejected `rejected`. The next `token` call returns a new token, unless another
    /// caller already replaced `rejected`; then it returns that one.
    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString);
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum CredentialTokenError {
    #[error("credential `{credential}`: {source}")]
    Secret { credential: String, source: SecretError },
    #[error("credential `{credential}`: {reason}")]
    Invalid { credential: String, reason: String },
    /// `retry`: why a later attempt may succeed; `None` for a failure that needs a person.
    #[error("credential `{credential}`: obtaining a token failed: {reason}")]
    Mint { credential: String, reason: String, retry: Option<MintRetry> },
}

/// A mint failure that may pass on its own, and how long to wait before the next attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintRetry {
    /// The forge limits the requests: `429`, or a `403` that is a rate limit (D5).
    RateLimited { retry_after_seconds: Option<u32> },
    /// `5xx`, a timeout or a connection error.
    Unavailable { retry_after_seconds: Option<u32> },
}
```

- `reason` is a fixed text from our code, plus the HTTP status where there is one (`"HTTP 404: the App is not installed for installation 678"`). It never contains the key, the JWT or the response body (forge input).
- `reject` returns nothing; the caller calls `token` again. Change 3 refreshes an `oauth` token only if the database row still holds the rejected token, so several replicas that see the same `401` refresh once. The GitHub App cache does the same comparison in memory (D3). Change 3 adds its own error variant for an `oauth` credential that is not connected yet.
- `retry_after_seconds` is the wait before a new mint is possible: the forge's hint, or the rest of the pause after a failed mint (D3). Change 3 sets it the same way for a refresh, or `None`.
- Callers map `CredentialTokenError` to their own errors. Plugin host: a `Mint` error with a `retry_after_seconds` becomes `IntegrationError::RateLimited` with that hint, so `with_retries` waits exactly until a new mint is allowed (its cap is 30 s); `RateLimited` without a hint becomes `IntegrationError::RateLimited` without one (1 s), and `Unavailable` without a hint becomes `IntegrationError::Transport`. A failed mint of `HostCredentialTokens` always names the pause (the forge's wait, else 5 s, then the rest of it), so a real outage reaches the host as `RateLimited` with that wait; the `Transport` arm serves other implementations of the seam. Everything else becomes `IntegrationError::Config`. So `with_retries` and the outbox jobs (for example `issue.create` in `df-orchestrator/src/issues.rs`, which re-queues only `RateLimited` and `Transport`) retry a GitHub outage instead of failing for good. In the snapshot, the credential is left out with a warning, as for a secret store error today.

### D3: Implementations, the renewal margin and the GitHub App cache

`df_plugins::auth::HostCredentialTokens` implements `CredentialTokens` for `Token` and `GitHubApp`. It holds the `credentials` view of `SecretStores` (the same `Arc<dyn SecretStore>` the forge client gets today), an HTTP client, whether plain HTTP is allowed (`network.allowPlainHttp`), a clock and the GitHub App cache. Change 3 implements it for `OAuth` in `df-orchestrator` (`OAuthGrants`). `dark-factory serve` combines the implementations by kind into one `Arc<dyn CredentialTokens>` (`CredentialTokensByKind`, a small `match` in the binary) and passes the same `Arc` to the `ForgeRouter` and the policy service. Until change 3, the combination has the one implementation.

- `Token`: `secrets.get(secret_ref)` at each call through the `credentials` view, so the read cache of ADR-0067 applies as today (`credential-resolution` unchanged); no further cache here. The GitHub App private key is read through the same view; with one mint per 50 minutes the cache makes no difference there.
- `GitHubApp`: cache lookup, else `GitHubAppMinter::mint` (D5).
- **Renewal margin**, the same rule for every kind with an expiry (change 3 uses it for `oauth`): `margin = min(10 minutes, lifetime / 2)`, where `lifetime = expires_at - obtained_at`. A cached token is returned while `expires_at - now > margin`. The rule is a pure function in `df-core` (`renewal_margin(obtained_at, expires_at)`, `is_fresh(obtained_at, expires_at, now)`, the argument order change 3's design uses), so change 3 uses the same code. For a GitHub App token (one hour) the margin is 10 minutes; with snapshots at most 60 s apart, the gateway holds a token valid for at least 9 more minutes whenever mints succeed.
- Cache: one lock per credential, `std::sync::Mutex<HashMap<CredentialRefId, Arc<tokio::sync::Mutex<Slot>>>>`. The outer map is locked only to find or insert a slot; the slot's lock is held during a mint, so parallel calls for one credential wait for one mint (spec "One GitHub App mint at a time"), and a slow mint of one credential never delays another. `Slot` holds the last `Cached` (the kind it was minted for, the token, the bot login, `obtained_at`, `expires_at`) and the last failure with its time.
- An entry whose kind differs from the credential's current kind (changed IDs, URL or key reference) is dropped, so editing a reference never reuses a token of the old installation. Slots of deleted credentials stay until the process restarts; they hold at most one expired token each, which is accepted.
- **Failed mint**: after a failure, the credential pauses: for the forge's `retry-after` (or the time until `x-ratelimit-reset`), else for 5 s. During the pause `token` returns the same error without a new request, with `retry_after_seconds` set to the rest of the pause (spec "Pause after a failed mint"). A GitHub outage then costs one mint request per credential per 5 s, not one per caller, and a plugin call's `with_retries` waits out the pause and tries again, so a forge that recovers within the call's retries still serves it. A pause longer than the 30 s cap of `with_retries` makes the call fail as rate limited at once, and the outbox job or the agent retries later.
- **Renewal failure**: when a mint for renewal fails and the cached token is still valid for more than 2 minutes, `token` returns the cached token and logs a warning (spec "Valid token kept when renewal fails"). The Git proxy keeps working through a short GitHub outage; the next snapshot or call tries again after the pause.
- A private key change takes effect at the next mint (≤ 50 minutes) or after a `reject`.
- `reject(credential, rejected)`: removes the cached token only if it equals `rejected`, compared in constant time (the same comparison as change 3). Several calls that saw the same `401` cause one mint.
- No other in-memory cache: fixed tokens are read at each use, and `oauth` tokens are cached in their encrypted database rows (change 3).

### D4: The API URL of a token must be the route's

A token, and the App's JWT, only go to a GitHub API the operator routed to the GitHub plugin. The App's JWT works for every installation of the App, so sending it to any other host (even one the operator configured for Forgejo) would let that host's operator mint tokens for all of them.

- **GitHub route**: a route whose plugin is the GitHub plugin (`ForgeKind::from_plugin(&resolved.plugin) == ForgeKind::GitHub`).
- Plugin host: before a call, a `GitHubApp` credential needs a GitHub route whose API URL equals the credential's `api_url` (exact string, both normalized as in D1). Otherwise the call fails as `IntegrationError::Config` naming the credential and both URLs, and no token is minted.
- Gateway snapshot: the check runs **per Git route**, because one credential can serve several projects and `forge_credentials` is keyed by credential id. `snapshot::build` gets the `RoutingTable` next to `GitSettings`; `git_route` resolves each run's `repo_url` and, on a mismatch, sets that route's `credential_ref` to empty with a warning. The map entry stays for the routes that pass, and the credential is not even asked for a token when no route passes. So a credential used by a GitHub project and, by mistake, a Forgejo project never reaches the Forgejo host, and the GitHub project keeps its Git access.
- Credential form: the API URL is a select of the API URLs of the configured GitHub routes (distinct values), with `https://api.github.com` first when present. A submitted value that is not in the list fails at the field.
- The minter checks the GitHub route condition again before any request (an instance configuration change can remove a route after the credential was saved).

### D5: The GitHub App minter

`GitHubAppMinter::mint(credential)`:

1. Refuse an API URL that is not the API URL of a GitHub route (D4), and an `http://` API URL unless plain HTTP is allowed (`Invalid`, no request).
2. Read the key: `secrets.get(secret_ref)`. Parse PEM PKCS#1 (`RSA PRIVATE KEY`, G2) or PKCS#8 (`PRIVATE KEY`) with `rustls::pki_types` and load it with `ring::signature::RsaKeyPair` (`from_der` / `from_pkcs8`). Failure: `Invalid` naming the secret reference, without the parser's text.
3. JWT: header `{"alg":"RS256","typ":"JWT"}`, claims `{"iat": now - 60, "exp": now + 540, "iss": "<app_id>"}` (G1: 9 minutes leaves a margin under the 10-minute limit), base64url without padding, signed with `RSA_PKCS1_SHA256`. Built by hand (about 30 lines with tests): no JWT crate for one fixed token shape.
4. Slug: `GET {api_url}/app` → `slug` (G5), at each mint; the bot login `<slug>[bot]` is stored with the token in the cache entry. One extra request per mint (about one per 50 minutes) is simpler than a second map. A missing slug, or one that is not `[a-z0-9-]+`, is `Mint` ("unexpected App slug"), so it never reaches logs or plugins unchecked.
5. `POST {api_url}/app/installations/{installation_id}/access_tokens`, headers `Authorization: Bearer <jwt>`, `Accept: application/vnd.github+json`, `User-Agent: dark-factory`. `201` → `{token, expires_at}` (G3). `expires_at` is parsed with `jiff`; a missing or past value is `Mint`.
6. Status mapping, applied to both requests: a **rate limit** is `429`, or a `403` with a `retry-after` header, with `x-ratelimit-remaining: 0`, or with a body `message` that mentions a secondary rate limit (the same rules as the GitHub plugin's spec "Rate limits", G-doc [Rate limits for the REST API](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api)): "GitHub limits the requests" with `MintRetry::RateLimited`, `retry_after_seconds` from `retry-after`, else from `x-ratelimit-reset`, else 60. The body is only inspected, never copied into the error. Other statuses: `401` "the App ID or the private key was rejected"; `403` "the App may not create tokens for this installation"; `404` "the App is not installed for installation <id>"; `422` "GitHub rejected the request"; anything else "unexpected HTTP status": all with `retry: None`. `5xx`, a timeout or a connection error: "GitHub is unavailable" with `MintRetry::Unavailable`. No retries inside the mint: D2 maps the retry hint so that `with_retries` and the outbox jobs retry, and the snapshot is rebuilt within 60 s.

HTTP client: `reqwest` (workspace, `rustls-tls`), 10 s timeout per request, no redirects. `dark-factory` already uses it for lifecycle event deliveries.

### D6: Plugin host

- `RepoTarget` keeps the `CredentialRef`; `PluginForgeClient` gets `Arc<dyn CredentialTokens>` instead of reading the secret store. `call` checks D4 once, then runs `with_retries` over one attempt that gets the token (`tokens.token`, cached, so a repeat costs nothing) and runs the plugin. A transient mint failure is then retried like a transient plugin failure, with the wait D2 gives it.
- The host decides on the retry itself, from the HTTP status, not from the plugin's error: the GitHub plugin maps `401`, `403` and GraphQL `FORBIDDEN` all to `unauthorized` (`plugins/github/src/error.rs`), but only a `401` means a bad token. `State::send_request` sets a flag (`Arc<AtomicBool>` in `State`, read after the call) when a request that carried the credential got HTTP `401`. When the call fails as `IntegrationError::Unauthorized`, the flag is set and the token has an expiry (not a fixed token): `tokens.reject(credential, &token.value)`, `tokens.token(...)` again, and one more `with_retries`. A `403` (missing App permission) fails at once and keeps the valid token. The second failure is returned as is.
- `instance_spec` drops a configured `bot-login` and sets the one from `CredentialToken::bot_login`, like `base-url` (spec "Bot login setting"). The webhook instance (`handle_webhook`) has no project and gets no `bot-login`; it does not need it.
- `HttpPolicy` is unchanged: it still gets one `SecretString` and the route's auth scheme. Both schemes work with an installation token (G4), so `authScheme` needs no new value.

### D7: GitHub plugin and webhook filter

- `Settings` reads the optional `bot-login`. `whoami` returns it when set; otherwise the GraphQL `viewer` as today.
- `list_feedback`: `Roles.bot` is `bot-login` when set, else the `viewer` field that `FEEDBACK_QUERY` already reads, so the call stays one request for both kinds and the existing `viewer`-based behavior is unchanged. Author nodes add `__typename`. `Roles::role` gets the author's actor type: an author is `bot` if its login equals the bot login, or if the bot login ends with `[bot]`, the author is a `Bot` and its login equals the bot login without `[bot]` (G5, G6). Comparisons stay case-insensitive.
- `author-role` (by login, from webhook payloads) gets REST logins (`<slug>[bot]`), which equal the bot login; no type is needed.
- `df_core::webhooks::WebhookEvent::addresses(bot)`: a mention matches `bot`, or `bot` without a trailing `[bot]`. The mention parser stops at `[`, so `@dark-factory-acme[bot]` yields `dark-factory-acme` and matches as well. The bot-authored check in `wakes` compares the event author (REST login) with `whoami` as today.

### D8: Web UI

- Credential form (`crates/df-web/src/config_pages/credentials.rs`): a select "Kind" ("Token", "GitHub App"); for GitHub App the fields "App ID", "Installation ID" (numbers) and "API URL" (select, D4), shown only for GitHub App (Alpine `x-show`; the form works without it because the server checks the kind). The field "Secret reference" keeps its scheme choice and its checks (grammar, `SecretStores::check`); for GitHub App its label changes to "Private key" with the hint "Secret reference to the App's private key (PEM)". The handler ignores the GitHub App fields for a token (spec "GitHub App fields ignored for a token"). The boards are listed in `design-boards.md`.
- Credentials list, as on the board approved for change 3 ("Config - Credentials / Credentials · kinds, OAuth rows"): the kind is a neutral `chip()` (`crates/df-web/src/components/badges.rs`) in the name line, 8 px after the name, labelled "Token" or "GitHub App" (change 3 adds "OAuth"). The second line holds the secret reference in monospace `text-muted`; for a GitHub App it also holds the IDs: `k8s://gh-app/private-key · App 12345 / 678`. Rows stay ordered by name. The list subtitle does not change here; change 3 changes it.
- Pickers by consumer: the project's forge credential accepts `token` and `github-app`; model providers and MCP servers accept `token` only. Change 3 adds `oauth` to no picker; changes 5 and 6 add it where it applies. Each picker filters its options, and each save handler checks the kind of the chosen id (spec "Forged form submission"). The credential save handler refuses a kind change that a current user of the reference does not accept (the same lookup the MCP server form uses today for "is the forge credential of project …"). The check and the write run in one transaction that locks the `credential_refs` row (`SELECT … FOR UPDATE`, a `df-db` function), and the consumer saves (project, model provider, MCP server) read the kind with the same lock, so a kind change and a new assignment cannot both pass.
- `inference_routes::credentials` and `mcp_servers::credentials` in the snapshot skip a reference that is not `Token` with a warning, as a second line of defense: a private key must never reach an upstream as a bearer token.

### D9: Docs

New page `docs/content/integrations/forges/github-app.md`: why an App, create it (no webhook needed on the App; permissions: Contents read and write, Pull requests read and write, Issues read and write, Checks read, Commit statuses read, Actions read, Metadata read, and Workflows read and write, because GitHub refuses a push from an App that changes `.github/workflows/*` without it; checked with a test App on 2026-12-02: an App with Contents write but without Workflows gets `403` when it writes a file under `.github/workflows/`; the test App's own list was Actions read, Contents write, Issues write, Metadata read, Pull requests write, Commit statuses read, and the calls of this change (repository, pull requests, issues, comments, Git fetch) worked with it; Checks read and Workflows write stay as GitHub documents them), install it on the organization, find the installation ID (from the installation's settings URL), store the private key (`kubectl create secret generic gh-app --from-file=private-key=<file>.pem`), create the credential reference, choose it as the project's forge credential, how the bot appears (`<slug>[bot]`, mention `@<slug>`), what changes for commit signatures (D10), troubleshooting (mint errors from D5, the API URL check from D4). Links from `docs/content/integrations/forges/_index.md` ("Connect a repository") and `docs/content/security/git-proxy.md` (credential injection).

### D10: Persona commits and verified badges

Commits keep their persona identity and signature (ADR-0062, ADR-0063). GitHub shows a commit signature as verified only when the key and email belong to a user account; an App's bot has neither, so commits pushed through an App show as unverified unless the operator registers the persona keys and emails on some user account. The page in D9 says so. No code change.

## Risks / Trade-offs

- [GitHub behaves differently from G1–G7] → task 1.1 checks the items the documentation does not state with a real App before any code depends on them; a difference updates this design first.
- [Every replica mints its own tokens] → at most one mint per replica and credential per 50 minutes; GitHub's limits on installation tokens are far above that (checked with a test App on 2026-12-02: a minted token has a core REST limit of 5000 requests per hour, and mint answered `201` without a rate-limit problem).
- [A key change takes up to 50 minutes] → documented; a `401` (revoked key) triggers a new mint at once in the plugin host. The gateway gets the new token with the next snapshot after a plugin call or renewal.
- [A token revoked on GitHub stays in the gateway until renewal] → Git operations fail with the upstream's `401` for at most 50 minutes, or until the next plugin call rejects it. Accepted; revocation is rare and Git errors are reported to the agent (`git-proxy` "Upstream failures are reported").
- [GitHub is slow or down] → one lock per credential, so other credentials and Forgejo projects are not delayed; a mint takes at most 2 × 10 s (`GET /app`, `POST`); after a failure the credential pauses for the forge's wait or 5 s; a still-valid token is kept while renewal fails (D3). A snapshot build waits at most 20 s per due GitHub App credential, at most once per pause.
- [The private key is in control plane memory during a mint] → it is read, used and dropped per mint; `ring`'s key pair is not kept in the cache.
- [A `github-app` reference chosen for a Forgejo project] → D4 fails the plugin call before any mint and leaves only that project's Git route without a credential.
- [Rollback after GitHub App references exist] → the previous Git proxy would send the private key to GitHub, the key's own issuer, as a password (the previous plugin host cannot send it: its line breaks are not a valid header value). Limited impact; the upgrade notes say to delete these references first (Migration Plan).
- [A route's API URL changes in the instance configuration] → existing `github-app` references with the old URL fail D4 with an error naming both URLs; a board member edits the reference.

## Migration Plan

1. `migrate` adds the columns; every existing reference becomes `token`. Nothing else changes for running instances.
2. Rollback: `df-db` names columns in every query, and `kind` has a default, so the previous image keeps reading and writing token references. It reads a `github-app` reference as a fixed token and would send the private key to the forge as a token. The upgrade notes (`docs/content/operations/upgrades.md`) say: before a rollback, switch projects to a token credential and delete every `github-app` reference.

## Open Questions

None that change specs, approach or tasks. For the board, on the pull request: D1 puts the GitHub App settings on the credential reference, not into plugin settings (the board's wording was "settings"); D8 allows `github-app` only as a project's forge credential.
