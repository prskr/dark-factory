# Design boards: secret-store-opaque-ref

- Status: approved (2026-12-01)
- Tokens added: none
- Components added or changed: none (the prefix segment follows the MCP server "Value" prefix split)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Credentials / Credentials · two-line rows, secret reference (1350) | `/credentials` | `just serve-local` + `just seed-demo`; pointer on the first row | 1350 |
| Config - Credentials / Credentials · new, invalid secret reference | `/credentials/new` | "New credential reference" clicked, name `openai-team`, path `factory-openai/../api-key`, submitted. Partial board: dialog only | 1440 |

They replace the boards "Credentials · two-line rows (1350)" and "Credentials · new, validation error", which showed the removed fields "Secret name" and "Key".

## Decisions the specs don't carry

- List row: line 1 the name (link), line 2 the full secret reference as one monospace string (`font-mono`, muted), no `/` separator element.
- Form field "Secret reference": one input group in the style of the MCP server "Value" split. Left a fixed segment `k8s://` (monospace, `bg-sunk`, `text-muted`, not focusable, not a form control), a 1 px `border-strong` divider, then the text input `secret_ref`. The segment is wide enough for `k8s://` in JetBrains Mono (about 76 px with padding 12/10). The error border wraps the whole group.
- Error text below the group, hint below the error (existing `text_field` order).
- Empty state of the list: "A credential reference names a secret in a secret store that holds a token, for private repositories or a harness login. The value itself is never entered here." (replaces "names a Kubernetes Secret key"). No board: the text changes, the layout does not.
- Model provider and MCP server pages and pickers: no new boards. The text `<name> (<secret>/<key>)` becomes `<name> (<secret reference>)` in the same slot (specs `model-providers`, `mcp-servers`).
