# Design boards: webhook-receiver

- Status: approved (2026-12-23); checked again after the tech-debt tasks 1.8, 1.9, 2.8, 4.4 were added (same day): they change no UI
- Tokens added: none
- Components added or changed: none (the settings sidebar on the receiver boards is a detached `Settings nav` copy with the extra entry, because the entry exists only when `webhookReceiver` is configured)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Webhook receiver / Projects · settings page, integrations, receiver URL | `/projects/<key>?tab=integrations` | `just serve-local`, login as `admin@example.com`; project `DF` served by `github`, opted in, `webhookReceiver.publicUrl: https://hooks.example.org`; two subscriptions as in "Projects · settings page, integrations" | 1440 |
| Config - Webhook receiver / Incoming webhook · receiver URL | `/projects/<key>?tab=integrations` | project served by `github`, opted in, `webhookReceiver.publicUrl: https://hooks.example.org`. Partial board: "Incoming webhook" group only | 1440 |
| Config - Webhook receiver / Incoming webhook · receiver URL missing | `/projects/<key>?tab=integrations` | as above without `webhookReceiver.publicUrl`. Partial board: group only | 1440 |
| Config - Webhook receiver / Incoming webhook · Basic credential | `/projects/<key>?tab=integrations` | project served by a `static-credential` plugin with format `basic` (`test-probe` with `probe-signature-scheme: static-basic`; the board shows `azure-devops` as an example), opted in. Partial board: group only | 1440 |
| Config - Webhook receiver / Webhook receiver · connected | `/webhook-receiver` | `webhookReceiver` set (`id: df-edge-1`), stream open, last status: 3 events (18 KiB), oldest 41 s, 0 dropped, 0 rejected, `retention.maxAge` 7 days; routes `github` (`hmac-sha256`) and a `basic` static-credential plugin | 1350 |
| Config - Webhook receiver / Webhook receiver · not connected | `/webhook-receiver` | as above, no stream; last status from `webhook_receiver_status` (214 events, oldest 26 h). Partial board: main column only | 1350 |
| Config - Webhook receiver / Webhook receiver · retention warning | `/webhook-receiver` | as connected, receiver reports `retention.maxAge` 14 days, `webhookReceiver.retention` 7 days. Partial board: main column only | 1350 |
| Config - Webhook receiver / Phone · webhook receiver | `/webhook-receiver` | as connected | 390 |

## Decisions the specs don't carry

- The admin page is a settings section: route `/webhook-receiver`, last entry of the settings sidebar (after "Egress rules"), label "Webhook receiver", Lucide `webhook` icon. Entry and route exist only when `webhookReceiver` is configured.
- Page header: title "Webhook receiver", subtitle "Receiver <id> · <address host:port>", secondary button "Download config bundle" with a leading 14 px Lucide `download` icon on the right (on the phone: full-width in the footer).
- Sections are the bordered panels of the credential page ("Credential · OAuth, connected"): "Connection", "Spool", "Routes", key column 160 px, value next to it; on the phone the key stands above the value.
- Connection line: status dot plus bold state, then muted "· last seen <time>". Dot `color.status.completed.fg` for "Connected", `color.status.limited.fg` for "Not connected".
- Spool rows: "Events in spool" (`3 (18 KiB)`), "Oldest event" (`41 s`), "Dropped", "Rejected", "Retention" (`7 days or 1 GiB; delivery records are kept 7 days`).
- Routes: intro "Plugins with webhookReceiver: true. A static credential binds nothing to the payload, so the control plane trusts the receiver's check." (muted), then one row per plugin: key plugin name, value "<scheme>: <trust>".
- Retention warning: notice `rounded-lg bg-status-limited-bg px-4 py-3 text-sm text-status-limited-fg` (as in `config_pages/agent_runs.rs`), directly below the page header. It also shows while not connected, from the last stored status.
- Incoming webhook group for a Basic credential: field "User" (plain value, copy button only) above field "Password" (masked, show and copy buttons), both replacing "Secret". The receiver URL needs no extra hint when set.
