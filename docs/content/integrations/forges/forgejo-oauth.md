---
title: Connect Forgejo with an OAuth application
weight: 5
---

A project can act on Forgejo with an **OAuth grant** of the bot account instead of a personal access
token. A board member connects the credential once in the web UI. Dark Factory then holds a
short-lived **access token** (one hour in Forgejo's defaults) and a refresh token, encrypted in the
database ([OAuth grants](../../operations/oauth-grants.md)), and refreshes the access token itself.
Nothing is copied by hand, the token is limited to the scopes below, and the bot account's owner
can revoke the application in Forgejo at any time.

The plugin host and the [Git proxy](../../security/git-proxy.md) get their tokens from the same
source, so both use the same access token of a credential.

## Requirements

- Forgejo 15 or later (checked against 15.0.11).
- The `apiUrl` of the Forgejo route in the instance configuration ([Plugin
  configuration](configuration.md)) must be a URL that **board members' browsers reach**. The
  browser opens Forgejo's consent page there, and Forgejo's `ROOT_URL` should be the same URL. A
  cluster-internal address such as `http://forgejo-http.forgejo.svc:3000` only works when the
  browsers of your board members resolve it too.
- `INVALIDATE_REFRESH_TOKENS` in Forgejo's `[oauth2]` section left on (the default): Forgejo then
  accepts each refresh token once, and Dark Factory stores the new one after every refresh.
- `publicUrl` in the instance configuration: the redirect URI is
  `<publicUrl>/oauth/callback/<credential-id>`, one per credential reference.
- A bot account that is **not a Forgejo administrator**. Forgejo limits the token to the
  requested scopes, but an administrator's token could still act with the rights of an administrator.
- For `http://` URLs, `network.allowPlainHttp`.

## Create the application in Forgejo

1. Open **Settings → Credentials → New credential reference** with the kind **Forgejo OAuth
   application** and keep the form open: it shows the **Redirect URI** of the new credential reference,
   `<publicUrl>/oauth/callback/<credential-id>`. Every credential reference has its own URI; the ID
   is chosen when the form opens and the reference is stored with it.
2. In another tab, log in to Forgejo as the **bot account**. **Settings → Applications → Manage
   OAuth2 applications → Create**, with the **Redirect URI** from the form. To change the URI of an
   existing application, edit the redirect URI in Forgejo's application settings page (the client ID and
   the secret stay; a change through the API issues a new secret).
3. Keep **Confidential client** on (the default) and copy the **client ID** and the **client secret**,
   or turn it off for a public client: Dark Factory then relies on PKCE alone.
4. For a confidential client, store the client secret in a Secret in the instance namespace:

   ```bash
   kubectl -n dark-factory create secret generic forgejo-oauth --from-literal=secret=<client secret>
   ```

## Create the credential and connect it

1. Fill in the form from above and save it:

   | Field | Value |
   | --- | --- |
   | Name | a name for the credential |
   | Forgejo | the API URL of the Forgejo route (the select offers the routes served by the Forgejo plugin) |
   | Client ID | the client ID of the application |
   | Client secret (optional) | the secret reference, for example `k8s://forgejo-oauth/secret`; empty for a public client |

   The form shows the redirect URI and the requested scopes `read:user write:repository
   write:issue`. Dark Factory derives the authorization endpoint
   `<Forgejo>/login/oauth/authorize` and the token endpoint `<Forgejo>/login/oauth/access_token`.
2. The credential's page opens with the state **Not connected**. Log in to Forgejo as the bot
   account in the same browser (if Forgejo is also the login provider of Dark Factory, log out of
   Forgejo first and log in as the bot), then press **Connect**, review the consent page and
   authorize.
3. Forgejo sends the browser back to Dark Factory. Dark Factory exchanges the code, reads the
   account the token acts as (`GET /api/v1/user`) and stores the grant. The page shows
   **Connected as `<bot>`** and until when the access token is valid. If the account cannot be read,
   nothing is stored and the page says so with the HTTP status; check that the application grants
   `read:user`.
4. In the project's **Forge credential** list, choose the credential. A project offers it only when
   the Forgejo route that serves its repository has the credential's URL.

The state of the connection also shows in the credentials list. The audit log records every
connect and disconnect with the board member, the credential and the account, never a token.

```mermaid
sequenceDiagram
  participant B as Board member
  participant D as Dark Factory
  participant F as Forgejo
  B->>D: Connect (credential page)
  D-->>B: redirect to /login/oauth/authorize (state, PKCE challenge)
  B->>F: log in as the bot, authorize
  F-->>B: redirect to publicUrl/oauth/callback/credential-id?code&state
  B->>D: callback (same browser session)
  D->>F: token request (code, PKCE verifier)
  D->>F: GET /api/v1/user with the new token
  D->>D: store the grant with the account
  D-->>B: credential page: Connected as bot
```

## Authorization needed

When Forgejo rejects the refresh token (for example the bot revoked the application, or the grant was
already used), when the data key of the grant was discarded at start-up, or when the access token
expired without a refresh token (more than a minute ago), Dark Factory deletes the grant and marks
the credential **Authorization needed** with the reason ("the refresh token was rejected", "the data
key was discarded", "the token expired"). Until a person acts:

- forge calls of its projects fail with a configuration error that names the credential and says it
  needs authorization (not retried);
- the Git proxy has no credential for the route, so a fetch fails with Forgejo's authentication error;
- every page shows a board alert to board members, with a link to the credential.

**Connect again** on the credential's page ends the state. **Disconnect** ends it too, without
connecting again, and also removes a working grant; it asks for confirmation first.

## Revoke the token in Forgejo

Disconnecting only makes Dark Factory forget the token: Forgejo has no token revocation endpoint. To
revoke it, the bot account removes the application under **Settings → Applications** in Forgejo.

## Scopes

Dark Factory requests `read:user write:repository write:issue`: the account lookup, contents, pull
requests, branches, statuses and Actions, issues and comments. Forgejo 15.0.11 enforces the
requested scopes: a call that needs another scope (for example notifications) is refused.

## Troubleshooting

| Page says | Cause |
| --- | --- |
| This authorization was not started here or was already used | the callback was opened twice, in another browser session, or after logging out; start again from the credential |
| The authorization took too long | more than 10 minutes between **Connect** and the answer |
| The authorization state does not match | the link was not started by this session |
| The answer came from another authorization server / did not identify itself | the callback names another authorization server than the credential's Forgejo |
| This answer belongs to another credential reference. Start it again. | Forgejo sent its answer to the redirect URI of another credential reference than the one the connect started for (for example, the application registers another reference's URI); register the URI shown on this reference's page, then connect again |
| The credential changed during the authorization | the credential was edited or disconnected between the start and the answer |
| The authorization server refused the code (HTTP 400, `invalid_grant`) | the code was used or expired, or the redirect URI of the application differs from `<publicUrl>/oauth/callback/<credential-id>` (the one the credential's page shows) |
| The authorization endpoint uses plain HTTP | the Forgejo URL is `http://`; set `network.allowPlainHttp` |
| No Forgejo route has this URL any more | the route's `apiUrl` changed; edit the credential and choose the new URL (this deletes the grant) |

Changing the Forgejo instance or the client ID of a credential deletes its grant; changing only the
client secret reference keeps it. The kind of a credential cannot change to or from OAuth.
