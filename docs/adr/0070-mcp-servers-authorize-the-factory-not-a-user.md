# ADR-0070: MCP servers authorize the factory, not a user

- **Status:** Proposed (change `mcp-oauth-servers`)
- **Date:** 2026-12-04
- **Related:** [ADR-0010](0010-credentials-in-the-sandbox.md), [ADR-0032](0032-upstream-mcp-through-gateway-with-tool-catalog.md), [ADR-0066](0066-oauth-grants-encrypted-in-the-database.md), [ADR-0069](0069-one-oauth-callback-state-in-the-session.md)

## Context

Many hosted MCP servers accept only OAuth access tokens. The MCP authorization specification (2025-11-25) describes an MCP client that acts "on behalf of resource owners" through the authorization code flow with PKCE, but does not say whose identity a client in a server-side product uses. Dark Factory's MCP gateway sends one credential per server for the whole instance (`iter4-mcp-gateway`, Q5). A run has no human user: it acts for a task, a persona and a project, and often starts from a webhook or a routine. Agents must never hold credentials (ADR-0010). OAuth grants belong to a credential reference (ADR-0066), and board members connect them through one callback (ADR-0069).

## Decision

- An MCP server that needs OAuth uses a credential reference of kind `oauth` whose OAuth client was issued for the server's URL. That reference has **one OAuth grant**, held for the instance (subject `instance`). A board member connects it once by signing in, or Dark Factory obtains it with client credentials without anyone signing in; every run of every project that enables the server uses that grant.
- The control plane stores and refreshes the grant; the gateway injects the access token. Agents and sandboxes never see it.
- No step-up authorization at run time: a missing scope is fixed by a board member who connects again with more scopes.

## Consequences

- The upstream sees every project's calls as the account that connected; its audit log cannot tell projects apart. Connect with a dedicated service account where the server allows it.
- A lost grant stops the server's tools for every project until a board member connects again; runs get a clear message and board members see the board alert.
- Per-project or per-persona grants remain possible later as other subjects of the same OAuth client.

## Alternatives considered

- **A grant per user**, picked by the user who started the run: runs from webhooks, routines and delegation have no such user, and a run would fail because one person has not connected. Rejected.
- **OAuth in the harness inside the sandbox**: the token would be in the sandbox, against ADR-0010. Rejected.
- **A grant owned by the MCP server instead of a credential reference**: a second owner model next to ADR-0066 and a second connect route next to ADR-0069. Rejected.
- **A grant per project**: more connections to manage for the same upstream account in most setups; kept for later.
