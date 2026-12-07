---
title: MCP servers
linkTitle: MCP servers
weight: 6
---

An **MCP server** is a third-party tool server that agents reach through the
[gateway's MCP endpoint](../security/mcp-endpoint.md): documentation search, an internal wiki, a
design tool. You register it once for the whole instance, with the one credential Dark Factory uses
for it, and enable it per project. Agents never hold the credential: the gateway adds it on the way
out. Registering and enabling need the role `admin`.

Dark Factory forwards every tool of an enabled server, with the description the upstream sends now,
and the credential's scope is the real permission. Read the
[security page](../security/mcp-endpoint.md#what-this-does-not-protect) first: write tools bypass
the Git proxy's push checks and the factory's approvals.

## Register a server

**Settings → MCP servers → New MCP server**. Every change is audited (`mcp_server.create`,
`mcp_server.update`, `mcp_server.delete`).

| Field | Meaning |
| --- | --- |
| Name | 1 to 20 lowercase letters, digits and single hyphens, starting with a letter and ending with a letter or digit; unique. Agents see the tools as `<name>__<tool>`, so the name cannot change after creation. |
| URL | The server's MCP Streamable HTTP endpoint, `https` (`http` only with `network.allowPlainHttp`), without user information or fragment. Path and query parameters are kept. **The URL is not secret**: it is stored and shown. A token belongs into the credential reference. |
| Authentication | **Token** (default) or **OAuth** ([below](#servers-with-oauth)). |
| Credential reference | Only with **Token**: the [token credential reference](setup.md#credential-references) that names the secret with the server's token. The picker shows only token references, as `<name> (<secret reference>)`, for example `context7-key (k8s://context7/key)`, never a value. It must not be a project's forge credential or a model provider's credential, and a project or provider cannot take one an MCP server uses. A credential reference that a server uses cannot be [deleted](setup.md#delete-a-credential-reference). |
| Credential scheme | Only with **Token**: `Bearer` (`Authorization: Bearer <value>`), `Header` (a header name and an optional prefix, `<name>: <prefix><value>`) or `Query parameter` (`?<name>=<value>` after the URL's own parameters, URL-encoded). The form previews what is sent. Hop-by-hop headers, `Host`, `Content-Length`, `Content-Type`, `Accept`, `Mcp-Session-Id` and `Mcp-Protocol-Version` are refused as header names, and so is a query parameter name the URL already contains (compared after percent-decoding). |
| Private network | Off by default. On for servers on an internal address you chose on purpose: it skips the check that refuses private, link-local and loopback addresses, for the gateway and for the control plane's OAuth requests (discovery, registration, tokens). Use it only for names in DNS you control; it also allows `localhost` and the gateway's own ports. See [the destination check](../security/mcp-endpoint.md#private-network-and-the-destination-check). |

An edit reaches the gateways within about a second and ends their open sessions with the server, so
the next call uses the new URL, credential and switch.

### Example: Context7

Context7 documents `Authorization: Bearer <key>` (keys start with `ctx7sk`) and also accepts a
`CONTEXT7_API_KEY` header. It works without a key at lower rate limits; an invalid key does not
fail the request, it returns a tool result with `isError: true`.

1. Create a [credential reference](setup.md#credential-references) `context7-key` with the secret
   reference of the Secret key that holds the API key, for example `k8s://context7/key`.
2. Register `context7` with URL `https://mcp.context7.com/mcp`, credential reference `context7-key`
   and scheme **Bearer**.
3. Enable it for a project (below). The tools `context7__resolve-library-id` and
   `context7__query-docs` appear in the project's next run.

### Example: a server that takes the token as a query parameter

PenPot's MCP server takes its MCP key as the query parameter `userToken`. Register `penpot` with URL
`https://<penpot-domain>/mcp/stream`, credential reference for the MCP key, scheme **Query
parameter** and name `userToken`. The gateway sends every request to
`https://<penpot-domain>/mcp/stream?userToken=<value>`. The upstream and proxies in front of it may
log full URLs, so use a header scheme where the server supports one.

### Example: an internal server

Register `wiki` with URL `https://mcp.wiki.corp.internal/mcp`, a credential reference and the scheme
the server expects, and switch **Private network** on. Without the switch the gateway refuses a
name that resolves to a private address.

## Servers with OAuth

Many hosted MCP servers (Linear, Sentry, Notion) take no fixed token but an OAuth access token.
Dark Factory supports the flow of the MCP authorization specification (2025-11-25): it finds the
server's authorization server, registers itself there where the server allows it, and a board
member signs in once. The control plane keeps the tokens encrypted and refreshes them; agents and
sandboxes never see them, and the gateway adds the current token to each call like a fixed token.

An admin creates the server in one place: **New MCP server**, **Authentication → OAuth**. The
server **owns** its credential reference `<server name>-oauth` (kind OAuth, shown on the
[Credentials](setup.md#credential-references) page as "MCP server OAuth"): saving creates it
together with the server, changing the server changes it, and deleting the server deletes it with
its OAuth client and token. A credential reference of that name must not exist yet; the form
refuses the name otherwise. Switching the server to **Token** deletes the reference too.

Saving contacts the MCP server and its authorization server, so both must be reachable from the
control plane. With **OAuth** the form shows these fields instead of the credential reference and the
scheme (the scheme is always `Bearer`):

| Field | Meaning |
| --- | --- |
| URL | The server's MCP endpoint. Saving sends it an unauthenticated `initialize`, reads the `401` challenge and the protected resource metadata (RFC 9728), then the authorization server's metadata (RFC 8414 or OpenID Connect discovery). The metadata's `resource` must match the URL (compared without query and fragment, with lowercase scheme and host, default port and one trailing `/` removed); it is stored and sent as the server wrote it. |
| Client | **Register Dark Factory automatically** (default): Dark Factory registers a public client (RFC 7591, name "Dark Factory", the redirect URI below) at the authorization server's registration endpoint; a client secret in the answer is stored encrypted and never shown. **Use a registered client**: the authorization server, the client ID, its authentication (`none`, HTTP Basic or form post) and, for a secret, the secret reference. **Client credentials (no sign-in)**: see below. |
| Authorization server | Required whenever a client secret goes with the credential. Dark Factory discovers the metadata from the URL you type, requires its `issuer` to equal it exactly, and requires the URL to appear exactly as written in the MCP server's `authorization_servers`. This keeps the secret away from an authorization server that only the MCP server named. |
| Scopes (optional) | Space-separated. Empty: the `scope` of the server's `401` challenge, else the protected resource's `scopes_supported`, else none. |
| Redirect URI | `<publicUrl>/oauth/callback/<credential-id>`, read-only, with a copy button: one URI per credential reference. Register it when you register a client yourself. |

The one **Private network** switch of the server decides the gateway's requests and the control
plane's OAuth requests alike (probe, metadata, registration, token requests). Turning it off stops
the next token refresh from reaching a private address.

Requirements of the authorization server for a sign-in client: authorization and token endpoints and
`S256` in `code_challenge_methods_supported`. RFC 9207 (`iss` in the answer) is optional: a
callback with `iss` must name the stored issuer, one without is accepted. The mix-up attack is
defeated by the redirect URI of each credential reference, see
[the security page](../security/mcp-endpoint.md#oauth-tokens-and-the-control-planes-requests).
Servers that send no `iss`, such as Kaneo's MCP server, work.

The new server shows **Not connected** and **Connect** in the server list and in its form (below
**Authentication**). **Connect** sends you to the authorization server and back to the MCP servers
list (the credential reference's own page returns to itself). The grant belongs to the factory, not to a person or a project: every run of every
project that enables the server acts as the account that connected. The upstream cannot show it
afterwards, so **connect as a dedicated service account** where the server allows it. The
credential's page has **Disconnect**, which deletes the token; revoke it at the authorization
server too (Dark Factory does not call RFC 7009).

Saving the server with another canonical URL, another client choice or other scopes runs discovery
again, replaces the OAuth client and deletes the token; changing only the secret reference,
**Private network** or the URL's query parameters keeps it. A save without an OAuth client
(for example after an upgrade) discovers and registers again.

The server list and the server form show the credential's state after its name:

| State | Meaning | Action |
| --- | --- | --- |
| Connected | A token exists | none in the list; "Open credential" in the form |
| Not connected | Nobody has connected the credential yet | **Connect** |
| Authorization needed | The token was lost (refresh token rejected, token expired without refresh token, data key discarded, or the client credentials were refused). The board alert names the credential too. | **Connect again**, or **Open credential** for client credentials |

While a credential needs authorization, calls to the server fail with `not-authorized`: agents are
told that a board member must connect the credential again, and the gateway does not contact the
upstream.

### Client credentials for machine clients

Choose **Client credentials (no sign-in)** where the authorization server issues tokens to a
machine client (RFC 6749 §4.4, MCP extension "OAuth Client Credentials"). The typical case is an MCP
gateway in front of internal servers that validates tokens from your identity provider (for
example Keycloak): no person signs in. Fields: authorization server, client ID, client
authentication (HTTP Basic or form post, both with a secret reference) and optional scopes.

- Saving requests a token (`grant_type=client_credentials`, `resource`, the scopes) and stores
  nothing if the request fails; the form shows the OAuth error code. A successful save shows
  **Connected** at once. There is no **Connect** and no **Disconnect**.
- The metadata's `grant_types_supported`, when present, must list `client_credentials`;
  `token_endpoint_auth_methods_supported`, when present, must list your method.
- Tokens are requested again when they near their expiry, once across replicas. The authorization
  server refusing the client (`invalid_client`, `unauthorized_client`, `invalid_scope`,
  `invalid_target` or `unsupported_grant_type`) marks the credential **Authorization needed**
  and stops further requests until an admin opens the MCP server (the credential's page has
  **Edit MCP server**) and **saves it again**, which requests a new token (for example after a
  rotated secret).

### What the control plane requests

Requests for an MCP server OAuth credential use `https` (`http` only with `network.allowPlainHttp`),
ignore proxy settings, follow no redirects, give up after 10 seconds and read at most 64 KiB. Unless
**Private network** is on, they refuse a host that is, or resolves to any, address that is not
public or lies in `gateway.blockedCidrs`. See
[the security page](../security/mcp-endpoint.md#oauth-tokens-and-the-control-planes-requests).

## Enable a server for a project

On the project's settings page, the tab **MCP servers** (after **Integrations**, admins only) lists
every registered server with a checkbox. **Save MCP servers** saves the tab on its own (the project's
**Save project** is not used); the change is audited as `project.mcp_servers_update`. Nothing is
enabled by default. Runs of the project, chats included, get every tool of the enabled servers.

Changes apply to running runs at once: a server disabled during a run is rejected on the next call
and missing from the next tool list; a server enabled during a run is callable at once, but the
harness sees its tools only when it lists again, which most harnesses do once per session. A run
that started without any enabled server has no MCP relay and gets one from its next run. Enabling a
server for a project gives that project's agents everything the credential reaches. A server that is
enabled for a project cannot be deleted; the list says for which projects.

## Call records

The run view shows a section **Tool calls (MCP)** in each run card that has records: the tool
(`<server>__<tool>`), an outcome badge, the time, the duration and the request and response sizes.
Arguments and results are not stored; the transcript has the harness's view of the call.

| Outcome | Meaning |
| --- | --- |
| `ok` | The upstream returned a result |
| `tool-error` | The upstream returned `isError: true` or a JSON-RPC error |
| `rejected` | The server is not enabled for the run, or the run already had 8 calls in progress |
| `upstream-error` | The upstream could not be reached, refused the credential (`401`), answered with an error status or something that is not MCP, redirected, or its address was refused |
| `timeout` | The upstream did not answer in time |
| `too-large` | The result exceeded 4 MiB (or a tool list exceeded its limits) |
| `cancelled` | The client gave up the call |
| `not-authorized` | The server's OAuth credential has no usable grant and a board member must connect it; the gateway did not contact the upstream |

A server missing from a run's tool list shows as a record `<server> · tools/list` with the reason as
outcome (`upstream-error`, `timeout`, `too-large`, `not-authorized`), so you can see why an agent lacks
tools. An agent whose call hits a server in that state is told: "MCP server `<name>` needs a board
member to connect its credential again".
