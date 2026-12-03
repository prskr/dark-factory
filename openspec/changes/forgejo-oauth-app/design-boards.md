# Design boards: forgejo-oauth-app

- Status: to draw (task 1.3), then approval by the board
- Tokens added: none planned (the alert uses the failed tone of the existing chips and error texts)
- Components added or changed: board alert banner (new, in `crates/df-web/src/layout.rs`); the credential dialog gains a read-only field with a copy button

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Credentials / Credentials · new, Forgejo OAuth application | `/credentials/new` | route `git.example.org` served by the Forgejo plugin (API URL `https://git.example.org`), `publicUrl` `https://df.example.org`; "New credential reference" clicked, name `forgejo-app`, kind "Forgejo OAuth application", client ID `0b1c…`, client secret `forgejo-oauth/secret`. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · new, Forgejo OAuth errors | `/credentials/new` | as above, client ID empty, submitted | 1440 |
| Config - Credentials / Credential · OAuth, not connected | `/credentials/<id>` | `forgejo-app` just created | 1350 |
| Config - Credentials / Credential · OAuth, connected | `/credentials/<id>` | `forgejo-app` connected as `df-bot`, token valid until 14:32 | 1350 |
| Config - Credentials / Credential · OAuth, authorization needed | `/credentials/<id>` | `forgejo-app` needs authorization since 3 Dec, 09:12, refresh token rejected; board alert shown | 1350 |
| Config - Credentials / Credential · disconnect confirmation | `/credentials/<id>` | "Disconnect" activated on the connected `forgejo-app` | 1350 |
| Config - Credentials / Credentials · OAuth states | `/credentials` | rows: `forgejo-app` connected as `df-bot`, `forgejo-old` authorization needed, `forgejo-new` not connected, plus the rows of the board "Credentials · kinds, OAuth rows" | 1350 |
| Shell / Board alert · one credential | `/tasks` | `forgejo-app` needs authorization | 1350 |
| Shell / Board alert · phone | `/tasks` | three credentials need authorization | 390 |
| OAuth / Callback error | `/oauth/callback` | state mismatch: "The authorization state does not match. Start it again." with a link back to the credentials | 1350 |
