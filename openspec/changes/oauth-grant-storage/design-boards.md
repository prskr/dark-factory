# Design boards: oauth-grant-storage

- Status: approved (2026-12-02)
- Tokens added: none
- Components added or changed: none (the kind uses the existing `chip()` of `crates/df-web/src/components/badges.rs`)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Credentials / Credentials · kinds, OAuth rows | `/credentials` | manual seed (not built): `token` references `anthropic-api` and `forgejo-bot`, `github-app` reference `gh-app` (`k8s://gh-app/private-key`), `oauth` references `docs-mcp` (resource `https://mcp.example.com/mcp`), `forgejo-app` (no resource, token endpoint on `git.example.com`) and `linear-mcp` (no OAuth client); pointer on the first row | 1350 |

## Decisions the specs don't carry

- The board replaces "Credentials · two-line rows, secret reference (1350)", which was deleted from PenPot; `/complete-change` replaces that row of the mapping in `docs/design-workflow.md` with the row above.
- Kind chip: `chip(label)` (`bg-sunk`, `text-xs text-muted`, rounded-full) in the name line, 8 px after the name, vertically centred. Labels: "Token", "GitHub App", "OAuth". Every row has one, so change 4 (`forge-auth-modes`) uses the same chip for its kinds.
- Second line: secret reference, resource URL and token endpoint host in the existing monospace `text-muted` style; "not connected" in sans-serif italic `text-faint`.
- Order stays by name; OAuth rows mix with the others.
- No phone board: the credentials list has none and needs no new layout.
