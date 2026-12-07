# ADR-0069: One OAuth callback, state in the board member's session

- **Status:** Accepted (change `forgejo-oauth-app`; amended by [ADR-0071](0071-one-oauth-callback-per-credential-reference.md): one redirect URI per credential reference, `iss` no longer required)
- **Date:** 2026-12-03
- **Related:** [ADR-0011](0011-authentication-authorization-personas.md), [ADR-0066](0066-oauth-grants-encrypted-in-the-database.md), [ADR-0068](0068-forge-credentials-can-mint-short-lived-tokens.md)

## Context

A credential reference of kind `oauth` (ADR-0066) gets its OAuth grant through the authorization code flow: a board member's browser goes to the authorization server and comes back to Dark Factory with a code. Forgejo OAuth applications (change 5 of the secret storage plan) and MCP servers with OAuth (change 6) both need this. Operators register the redirect URI at every authorization server by hand, so the URI is hard to change later. The callback is a GET that anyone can make a board member's browser open, so its `state` must be tied to whoever started the flow.

## Decision

- **One redirect URI for all OAuth clients:** `<publicUrl>/oauth/callback`. The credential being connected is taken from the flow's stored state, never from the URL.
- **The state lives in the board member's server-side session** (key `oauth_connect`), like the login's state: random `state`, PKCE verifier (`S256`, also for confidential clients), credential reference and start time. It is single use and valid for 10 minutes; a new start in the same session replaces it. The callback takes it under the session's row lock (`PgSessionStore::lock`), so two concurrent callbacks cannot both use it.
- **The flow is generic over the OAuth client.** It uses only the client's stored endpoints, scopes, resource and client authentication. Only the account step, which runs before the grant is stored, depends on what the credential serves (for a forge: read the connected account with the new token).

## Consequences

- Operators register one URI per authorization server, and change 6 adds no route.
- The callback works on every replica, because the session store is PostgreSQL.
- Only a signed-in board member can finish a flow, and only the one they started. A forged callback link fails the state check.
- One redirect URI for several authorization servers opens the mix-up attack (RFC 9700 §4.4). The stored state names the expected issuer, and a callback whose RFC 9207 `iss` parameter names another server is refused. A callback without `iss` is accepted only for an issuer that is an operator-configured forge route: the attack needs an attacker-controlled authorization server, and forge routes are trusted configuration. For authorization servers discovered at run time (change 6) a callback without `iss` is refused, unless change 6 gives them distinct redirect URIs.
- Two flows in parallel in one session (two tabs) are not possible; the older one fails with "start again".
- Changing the path later means every operator registers a new URI at every authorization server.

## Alternatives considered

- **One callback per credential (`/credentials/{id}/oauth/callback`):** rejected. Each credential would need its own registered URI, and the URL would carry the credential, which the state already identifies.
- **State in a table keyed by state:** rejected. It must also store and check the board member, and it needs a cleanup; the session already does both.
- **State in a signed cookie:** rejected. It adds a key and a second mechanism next to the session the login already uses.
- **The `oauth2` crate for the flow:** rejected, as in ADR-0066's change (it needs `chrono`); state, PKCE and the authorization URL are a few lines on top of the token endpoint client that change already has.
