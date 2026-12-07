# ADR-0071: One OAuth callback per credential reference

- **Status:** Proposed (change `mcp-oauth-server-form`)
- **Date:** 2026-12-07
- **Related:** [ADR-0069](0069-one-oauth-callback-state-in-the-session.md) (amended), [ADR-0070](0070-mcp-servers-authorize-the-factory-not-a-user.md)

## Context

ADR-0069 gave every OAuth client one redirect URI, `<publicUrl>/oauth/callback`. One URI for several authorization servers opens the mix-up attack (RFC 9700 §4.4): a malicious MCP server's authorization server sends the board member on to an honest one and receives the honest server's code and the PKCE verifier at its own token endpoint. ADR-0069 therefore required RFC 9207 `iss` from every authorization server found at run time. MCP servers in use do not all send it: Kaneo's MCP authorization server offers discovery, dynamic client registration and PKCE `S256`, but no `iss`, and was refused.

## Decision

- **Every OAuth client gets its own redirect URI:** `<publicUrl>/oauth/callback/<credential-id>`, Forgejo OAuth applications included. The route `/oauth/callback` is removed.
- **The callback accepts only the connect started for the credential in its path.** A present `iss` must still equal the stored issuer; a missing `iss` is accepted for every client.
- **The credential ID is known before the first save**, so the form shows the URI to register and dynamic client registration can send it.
- The state stays in the board member's session as ADR-0069 decided.

## Consequences

- Authorization servers without RFC 9207 work, and the mix-up attack fails: the honest server sends its code to the redirect URI of its own credential, where the session's connect for the malicious credential does not match.
- The special case "a missing `iss` is fine for a configured forge route" goes away.
- Operators register one URI per credential instead of one per instance. Existing Forgejo OAuth applications must register the new URI (breaking).
- The URL names the credential, which the state also names; the two must agree.

## Alternatives considered

- **Keep one callback and require `iss`:** rejected; it refuses servers such as Kaneo's.
- **A switch that trusts an authorization server without `iss`:** rejected; it removes the mix-up defense for exactly the servers that need another one, and it would be on for most small servers.
- **The credential name in the path:** rejected; credential names are free text and can change, which would break the registered URI.
