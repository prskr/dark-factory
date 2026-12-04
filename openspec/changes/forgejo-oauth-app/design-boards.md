# Design boards: forgejo-oauth-app

- Status: approved (2026-12-03)
- Tokens added: `color.danger-soft` in `light` (`#FEE2E2`) and `dark` (`#450A0A`), the PenPot twin of the existing CSS token `danger-soft`
- Components added or changed: none (the board alert is drawn on the boards; in code it is new in `crates/df-web/src/layout.rs`)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Credentials / Credentials · new, Forgejo OAuth application | `/credentials/new` | route `git.example.org` served by the Forgejo plugin (API URL `https://git.example.org`), `publicUrl` `https://df.example.org`; "New credential reference" clicked, name `forgejo-app`, kind "Forgejo OAuth application", client ID `0b1c4f9e-7a2d-4c1e-9f3a-5d6e7b8c9a01`, client secret `k8s://forgejo-oauth/secret`. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · edit, Forgejo OAuth errors | `/credentials/<id>/edit` | `forgejo-app` used by project `web` on `git.example.org`; Forgejo changed to `https://codeberg.org`, client ID emptied, saved. Partial board: dialog only | 1440 |
| Config - Credentials / Credential · OAuth, connected | `/credentials/<id>` | `forgejo-app` connected as `df-bot`, access token valid until 14:32 | 1350 |
| Config - Credentials / Credential · OAuth, not connected | `/credentials/<id>` | `forgejo-app` just created. Partial board: main column only | 1350 |
| Config - Credentials / Credential · OAuth, authorization needed | `/credentials/<id>` | `forgejo-app` needs authorization since 3 Dec, 09:12 (`refresh-rejected`); board alert shown. Partial board: main column only | 1350 |
| Config - Credentials / Credential · disconnect confirmation | `/credentials/<id>` | "Disconnect" activated on the connected `forgejo-app`. Partial board: dialog only | 1350 |
| Config - Credentials / Credentials · kinds, OAuth rows | `/credentials` | as in `docs/design-workflow.md`; `forgejo-app` is the Forgejo OAuth application on `git.example.org`, connected as `df-bot` (changed by this change) | 1350 |
| Config - Credentials / Credentials · OAuth states | `/credentials` | rows of "Credentials · kinds, OAuth rows" plus `forgejo-app` connected as `df-bot`, `forgejo-old` needs authorization, `forgejo-new` not connected; board alert for `forgejo-old`. Partial board: main column only | 1350 |
| Config - Credentials / OAuth · callback error | `/oauth/callback?code=x&state=forged` | a callback whose `state` the session did not start | 1440 |
| Tasks - Toasts and focus / Phone · board alert | `/tasks` | three credentials need authorization; task list of "Phone · error toast" | 390 |

## Decisions the specs don't carry

- The hint "Board members' browsers must reach this Forgejo URL." sits directly under the Forgejo select (not at the end of the form).
- Redirect URI field: like the project's webhook URL field: `bg-sunk` input with `border-strong`, value in mono 13 px filling the width, a 28 px icon-only copy button (Lucide `copy`, `text-muted`) at the right end of the input.
- Scopes: label "Scopes", the scopes as one mono 13 px line `read:user write:repository write:issue`, then the hint "Forgejo limits the token to these scopes." in the hint style (12 px, `text-faint`). The board still shows the older hint about `ENABLE_ADDITIONAL_GRANT_SCOPES` (dropped 2026-12-03 after the Forgejo 15.0.11 check, design F3); the spec text wins.
- "Client secret (optional)" is the field label; the field is the existing secret reference input with scheme prefix.
- Detail page: page header with the name (24/600), the kind chip "OAuth" after it, subtitle "Forgejo OAuth application", secondary "Edit" at the right (opens the existing modal). Below, two white cards (`bg-panel`, `border`, radius 12, padding 20/24): "Connection" first, then "Settings".
- Connection card: heading, one state line with an 8 px dot, then the buttons. Dot and text per state: connected `status-completed-fg` dot, "Connected as `df-bot`" (login mono), then "· token valid until 14:32" in `text-muted`; not connected `text-faint` dot, "Not connected"; authorization needed `failed` dot and the whole sentence in `text-failed`. Buttons: not connected: primary "Connect"; connected: secondary "Connect again" and secondary "Disconnect"; authorization needed: primary "Connect again" and secondary "Disconnect".
- Settings card: key/value rows (key 160 px, 13 px `text-muted`; value 13 px mono): Forgejo, Client ID, Client secret (the reference), Redirect URI with the copy button, Scopes.
- Board alert: first element of the main content, above the page header, full content width, 44 px high: `bg-danger-soft`, radius 8 (`rounded-lg`), padding left 16 / right 8, gap 10; Lucide `circle-alert` 16 px in `text-failed`; message 14 px `text-failed` filling the row (credential name in mono); link "Connect again" 14/600 `text-failed` underlined, padded to a 44 px hit area, at the right end. With several credentials the message is "3 credentials need authorization." and the link "Review" goes to `/credentials`. On phones the banner keeps 16 px side margins and 12 px top margin above the page header, padding left 12 / right 4; the message wraps if needed, the row stays at least 44 px high.
- Credentials list: the name never truncates; the kind chip follows it with the existing gap.
- Credentials list: the second line of an `oauth` row on a Forgejo route is `<issuer host> · <state>` in the existing detail style; "Authorization needed" is a status chip in the failed tone (`status-failed-bg` / `status-failed-fg`, the badge style) after `<issuer host> ·`, the other states are plain text.
- Code to reuse in `crates/df-web`: Redirect URI copy button is `copy_button` from `src/project_webhook.rs` (shown only with a secure clipboard; on plain HTTP the button is hidden and the URI stays selectable as text); board alert follows the notice style of `src/config_pages/providers.rs` (`rounded-lg bg-danger-soft text-failed`, `role="alert"`) with `Icon::CircleAlert` from `src/components/icons.rs`; the "Authorization needed" chip is the `Tone::Failed` badge (`src/components/badges.rs`); "Disconnect" is `ButtonKind::Secondary` on the page and `ButtonKind::Danger` in the dialog; the callback error page reuses the not-found error page.
- Callback error page: the existing error page (status chip, title, text, one button): chip "400" (or "409" for the changed-credential case), title "Authorization failed", the D3 text, ink button "Back to credentials" to `/credentials`; no "Log out".
- Disconnect confirmation: the standard dialog: title "Disconnect forgejo-app?", body "Dark Factory forgets the token. Projects that use forgejo-app cannot reach Forgejo until someone connects it again.", then the revoke hint of design D4 in `text-muted`; footer secondary "Cancel" and danger "Disconnect".
