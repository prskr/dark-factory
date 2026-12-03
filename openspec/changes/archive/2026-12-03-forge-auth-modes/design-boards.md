# Design boards: forge-auth-modes

- Status: approved (2026-12-02)
- Re-checked (2026-12-02): commits `d3aed173` (retry, rate-limit and CHECK fixes) and `b5a4b127` (tech debt tasks) change no UI; boards unchanged.
- Tokens added: none
- Components added or changed: `entry_button_with_chip()` (`crates/df-web/src/components/table.rs`), the row entry button with a chip 8 px after the name inside the control, so the row cover still covers both; it renders the existing `chip()` of `crates/df-web/src/components/badges.rs` for the kind. The selects reuse the input and chevron of the scheme select.

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Credentials / Credentials · kinds, OAuth rows | `/credentials` | manual seed (not built): `token` references `anthropic-api` and `forgejo-bot`, `github-app` reference `gh-app` (`k8s://gh-app/private-key`, App ID `12345`, installation ID `678`), `oauth` references `docs-mcp`, `forgejo-app` and `linear-mcp`; pointer on the first row. Board of `oauth-grant-storage`; this change adds the IDs to the `gh-app` row; its OAuth rows and subtitle belong to `oauth-grant-storage` | 1350 |
| Config - Credentials / Credentials · new, scheme choice | `/credentials/new` | plugin store serving `bao`, no `generatedPrefix`; "New credential reference" clicked, name `openai-team`; kind "Token" (default). Partial board: dialog only. Updated: field "Kind" added | 1440 |
| Config - Credentials / Credentials · new, invalid secret reference | `/credentials/new` | "New credential reference" clicked, name `openai-team`, kind "Token", path `factory-openai/../api-key`, submitted. Partial board: dialog only. Updated: field "Kind" added | 1440 |
| Config - Credentials / Credentials · edit, removed store | `/credentials/<id>/edit` | plugin store serving `bao`; reference `claude-subscription` (kind "Token") stored as `azkv://vault/a`; its edit button clicked. Partial board: dialog only. Updated: field "Kind" added | 1440 |
| Config - Credentials / Credentials · new, GitHub App | `/credentials/new` | route `github.com` with `apiUrl: https://api.github.com` served by the GitHub plugin; "New credential reference" clicked, name `gh-app`, kind "GitHub App", App ID `12345`, installation ID `678`, private key `gh-app/private-key`. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · edit, GitHub App errors | `/credentials/<id>/edit` | token reference `claude-key` (`k8s://claude/token`) used by model provider `anthropic`; its edit button clicked, kind changed to "GitHub App", App ID `12345`, installation ID empty, submitted. Partial board: dialog only | 1440 |

## Decisions the specs don't carry

- Field order: Name, Kind, then for GitHub App: App ID and Installation ID in one row (two equal columns, 12 px gap), API URL, Private key. For Token: Name, Kind, Secret reference.
- The GitHub App fields are hidden for "Token" (Alpine `x-show`); the server ignores them for a token.
- "Kind" and "API URL" are full-width selects in the input style (`bg-panel`, `border-strong`, radius 10) with the chevron at the right, like the scheme select.
- "API URL" lists the API URLs of the GitHub-plugin routes, `https://api.github.com` first when present.
- "Private key" is the existing secret reference field (scheme prefix or scheme select, `SecretStores::check`) with another label and hint.
- Errors use the existing style: text `color.failed` below the input, input border `color.failed` 2 px. No hint below "Installation ID": the docs page says where to find the ID.
- List row: chip 8 px after the name; the GitHub App row's second line is `<secret reference> · App <app id> / <installation id>` in the same monospace `text-muted` style.
- `/complete-change` adds the two new boards to the mapping in `docs/design-workflow.md` and updates the Data column of the three updated boards.
- No phone board: the credential dialog has none, and the new fields stack like the existing ones.
