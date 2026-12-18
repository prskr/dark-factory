# Design boards: better-continuation-summary

- Status: approved (2026-12-18)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Continuation summary / Projects · settings page, continuation summary | `/projects/<key>` | `just serve-local`, login as `admin@example.com`; project `DF` with a forge credential; `continuation_summary` `mechanical` (default) | 1440 |
| Config - Continuation summary / Projects · settings page, continuation summary, minion off | `/projects/<key>` | as above; `continuation_summary` `minion` stored, then the factory minion model removed. Partial board: group "Agent runs" only | 1440 |
| Config - Continuation summary / Projects · settings page, continuation summary, minion not configured | `/projects/<key>` | as the first row, no factory minion model set; select opened. Partial board: group "Agent runs" and the option list beside it | 1440 |

## Decisions the specs don't carry

- Group "Agent runs" is a `form_group` after "Forge events" on the General tab; the select is a full-row `select_field_with_hint`, like "Wake tasks on reviews and mentions".
- The "Minion off" notice sits inside the field, below the hint: `rounded-lg bg-status-limited-bg px-4 py-3 text-sm text-status-limited-fg`, title `font-semibold`, body `mt-1`, the markup of `warning()` in `crates/df-web/src/config_pages/mcp_servers.rs`. No icon.
- The notice is rendered by the server from the stored value and the instance's minion model; it does not react to the select before saving.
- Without a minion model: a native `<option disabled>` labelled "Minion — needs a factory minion model", and the sentence "Minion needs a factory minion model under Model providers." appended to the same hint paragraph. The board draws the opened option list beside the field only to show the disabled option; the browser draws the real list.
- A project that stores `minion` while no minion model is set gets the plain, enabled option "Minion" (selected) and the notice instead; never both the disabled option and the notice.
- Phone (390 px): no board; the group stacks like the other General groups.
- The transcript notice `context_compacted` keeps its look; only the summary text changes.
