//! Rows of the events table and the data the details panel reads from them.

use df_proto::gateway::v1::{FlowEvent, Phase};
use df_proto::time;
use maud::{Markup, html};
use serde_json::json;

use super::allow::{AllowTarget, not_allowlisted};
use super::context::{Context, deny_rule_href};
use super::deny;
use super::details::reason_explanation;
use super::filter::is_blocked;
use super::toast::highlight_href;
use crate::components::labels::display_count;
use crate::components::{HostIconSize, ICON_BUTTON_CLASS, Icon, Tone, host_icon, icon, tone_badge};

const CELL: &str = "px-3 py-3";

/// How a connection ended up, in the words of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Allowed,
    Blocked,
    /// The tunnel is still open; counts as allowed.
    Open,
}

impl Outcome {
    pub(super) fn of(event: &FlowEvent) -> Self {
        if is_blocked(event) {
            Self::Blocked
        } else if event.phase() == Phase::Opened {
            Self::Open
        } else {
            Self::Allowed
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Allowed => "Allowed",
            Self::Blocked => "Blocked",
            Self::Open => "Open",
        }
    }

    const fn tone(self) -> Tone {
        match self {
            Self::Allowed => Tone::Completed,
            Self::Blocked => Tone::Failed,
            Self::Open => Tone::Running,
        }
    }

    /// The pill of the verdict column and of the details panel.
    pub(super) fn pill(self) -> Markup {
        tone_badge(self.tone(), self.label())
    }
}

pub(super) fn time_label(event: &FlowEvent) -> String {
    event
        .time
        .as_ref()
        .and_then(time::from_proto)
        .map_or_else(String::new, |time| time.strftime("%H:%M:%S").to_string())
}

/// The element id of a flow's row: unique per gateway pod and flow. The pod name is hex encoded
/// so that any name makes a valid id.
pub(super) fn row_id(event: &FlowEvent) -> String {
    format!("flow-{}-{}", hex::encode(&event.gateway_pod), event.flow_id)
}

/// The sandbox of an event: the run id, or the source address if the gateway knows no run.
pub(super) fn sandbox_key(event: &FlowEvent) -> &str {
    if event.run_id.is_empty() {
        &event.source_ip
    } else {
        &event.run_id
    }
}

/// `DF-7 #2`; the short run id or the source address if the event carries no run number.
pub(super) fn sandbox_label(event: &FlowEvent) -> String {
    if has_run_number(event) {
        format!("{} #{}", event.task_key, event.run_number)
    } else {
        short_key(event)
    }
}

/// The two lines of a graph node: `#2` over `DF-7`, or the short run id (source address) over
/// the task note.
pub(super) fn sandbox_lines(event: &FlowEvent) -> (String, String) {
    if has_run_number(event) {
        (format!("#{}", event.run_number), event.task_key.clone())
    } else {
        (short_key(event), task_label(event))
    }
}

/// The task key, or a note for connections from an unknown source.
pub(super) fn task_label(event: &FlowEvent) -> String {
    if !event.task_key.is_empty() {
        event.task_key.clone()
    } else if event.run_id.is_empty() {
        "unknown source".to_string()
    } else {
        String::new()
    }
}

/// How long the connection lasted: `12 ms`, `3.4 s`, `2:05`. Empty while it is open.
pub(super) fn duration_label(event: &FlowEvent) -> String {
    let Some(duration) = event
        .duration
        .as_ref()
        .filter(|_| event.phase() == Phase::Closed)
    else {
        return String::new();
    };
    // gRPC values are not trusted to be sane: clamp instead of overflowing or showing a minus.
    let millis = duration
        .seconds
        .saturating_mul(1000)
        .saturating_add(i64::from(duration.nanos) / 1_000_000)
        .max(0);
    match millis {
        ..1000 => format!("{millis} ms"),
        1000..60_000 => format!("{:.1} s", display_count(millis) / 1000.0),
        _ => format!("{}:{:02}", millis / 60_000, millis / 1000 % 60),
    }
}

/// `512 B`, `1.5 KB`, `3.2 MB`.
pub(super) fn bytes_label(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = display_count(bytes);
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KB * KB {
        format!("{:.1} KB", value / KB)
    } else if value < KB * KB * KB {
        format!("{:.1} MB", value / (KB * KB))
    } else {
        format!("{:.1} GB", value / (KB * KB * KB))
    }
}

/// Link to the rules page with the rules of the matched pattern highlighted; `None` if no rule
/// matched.
pub(super) fn rule_href(event: &FlowEvent) -> Option<String> {
    (!event.matched_rule.is_empty())
        .then(|| highlight_href(&format!("{}:{}", event.matched_rule, event.port)))
}

/// The deny rule pattern that silences the event: a blocked `not-allowlisted` event whose host a
/// deny rule matches.
fn deny_rule<'a>(event: &FlowEvent, context: &'a Context) -> Option<&'a str> {
    not_allowlisted(event)
        .then(|| context.deny_rule_for(&event.host))
        .flatten()
}

/// The event as the details panel shows it. Everything is text, formatted here; the two pieces of
/// markup (`icon`, `pill`) are built from fixed tables, never from the event's strings.
fn flow_json(event: &FlowEvent, target: &str, context: &Context) -> String {
    let outcome = Outcome::of(event);
    let status = if event.http_status != 0 {
        event.http_status.to_string()
    } else {
        outcome.label().to_string()
    };
    let closed = event.phase() == Phase::Closed;
    let deny_rule = deny_rule(event, context);
    json!({
        "destination": target,
        "icon": host_icon(&event.host, HostIconSize::Panel, &context.projects).into_string(),
        "pill": outcome.pill().into_string(),
        "time": time_label(event),
        "sandbox": sandbox_label(event),
        "task": task_label(event),
        "method": event.method,
        "status": status,
        "duration": duration_label(event),
        "bytes_out": if closed { bytes_label(event.bytes_out) } else { String::new() },
        "bytes_in": if closed { bytes_label(event.bytes_in) } else { String::new() },
        "sni": event.sni,
        "source_ip": event.source_ip,
        "gateway_pod": event.gateway_pod,
        "reason": event.reason,
        "explanation": reason_explanation(&event.reason).unwrap_or(""),
        "rule": deny_rule.unwrap_or(&event.matched_rule),
        "rule_href": deny_rule.map(deny_rule_href).or_else(|| rule_href(event)),
    })
    .to_string()
}

/// A row of the events table. In a narrow panel (container query, `@[680px]` is the wide
/// variant) the verdict column is hidden and the verdict shows as the edge of the row.
pub(super) fn row(event: &FlowEvent, context: &Context) -> Markup {
    if event.gap {
        return html! {
            tr class="border-t border-border" {
                td colspan="5" class="px-5 py-2 text-center text-sm text-faint" {
                    "Events are missing: the page could not keep up."
                }
            }
        };
    }
    let outcome = Outcome::of(event);
    let id = (event.flow_id != 0).then(|| row_id(event));
    let time = time_label(event);
    let target = format!("{}:{}", event.host, event.port);
    let (edge, tint) = match outcome {
        Outcome::Blocked => (
            "border-l-4 border-dashed border-failed",
            " bg-danger-soft/40 @[680px]:bg-transparent",
        ),
        Outcome::Allowed | Outcome::Open => {
            ("border-l-4 border-solid border-status-completed-fg", "")
        }
    };
    let rule = rule_href(event).filter(|_| outcome != Outcome::Blocked);
    let denied = deny_rule(event, context);
    // A denied host offers neither allow nor deny; the other `not-allowlisted` rows offer both.
    let allow = AllowTarget::of_event(event).filter(|_| denied.is_none());
    let deny_host = (not_allowlisted(event) && denied.is_none()).then_some(event.host.as_str());
    html! {
        tr id=[id.as_deref()] class={"border-t border-border" (tint)} data-flow=(flow_json(event, &target, context)) data-outcome=(outcome.label().to_ascii_lowercase()) {
            td class={"font-mono text-meta text-muted " (CELL) " " (edge) " @[680px]:border-l-0"} { (time) }
            td class=(CELL) {
                span class="font-mono text-meta" { (sandbox_label(event)) }
                @if !has_run_number(event) {
                    " " span class="text-xs text-faint" { (task_label(event)) }
                }
            }
            td class=(CELL) {
                span class="flex items-center gap-2" {
                    (host_icon(&event.host, HostIconSize::Table, &context.projects))
                    span class="min-w-0 truncate font-mono text-meta" { (target) }
                    span class="sr-only @[680px]:hidden" { (outcome.label()) }
                }
            }
            td class={"hidden @[680px]:table-cell " (CELL)} {
                (outcome.pill())
                @if !event.reason.is_empty() { " " span class="text-xs text-faint" { (event.reason) } }
            }
            td class="py-2 pr-4 pl-3 text-right" {
                // Wide panel: inline actions.
                div class="hidden items-center justify-end gap-1 @[680px]:flex" data-slot="row-actions" {
                    (details_button(&target, &time, "inline-flex h-9 items-center rounded-lg px-3 text-sm text-muted hover:bg-sunk hover:text-text", html! { "Details" }))
                    @if let Some(allow) = &allow {
                        (allow.button("inline-flex h-9 items-center gap-1 rounded-lg px-3 text-sm font-medium text-accent-strong hover:bg-sunk [&_svg]:size-4", html! { (icon(Icon::Plus)) "Allow" }))
                    }
                    @if let Some(host) = deny_host {
                        (deny::button(host, "inline-flex h-9 items-center rounded-lg px-3 text-sm font-medium text-muted hover:bg-sunk hover:text-text", html! { "Deny always" }))
                    }
                    @if let Some(pattern) = denied {
                        a href=(deny_rule_href(pattern)) aria-label={"Deny rule " (pattern)} class="inline-flex h-9 items-center rounded-lg px-3 text-sm text-accent-strong hover:bg-sunk" { "Deny rule" }
                    }
                    @if let Some(href) = &rule {
                        a href=(href) class="inline-flex h-9 items-center rounded-lg px-3 text-sm text-accent-strong hover:bg-sunk" { "Rule" }
                    }
                }
                // Narrow panel: one menu.
                div class="relative @[680px]:hidden" x-data="{ menu: false }" "x-on:keydown.escape"="menu = false" "x-on:click.outside"="menu = false" {
                    button type="button" aria-haspopup="true" ":aria-expanded"="menu" "x-on:click"="menu = !menu"
                        aria-label={"Actions for " (target) " at " (time)}
                        class=(ICON_BUTTON_CLASS) {
                        (icon(Icon::Ellipsis))
                    }
                    div x-show="menu" x-cloak class="absolute right-0 z-20 mt-1 w-44 rounded-xl border border-border bg-panel p-1 text-left shadow-lg" data-slot="row-menu" {
                        (details_button(&target, &time, "flex min-h-10 w-full items-center rounded-lg px-3 text-sm hover:bg-sunk", html! { "Request details" }))
                        @if let Some(allow) = &allow {
                            (allow.button("flex min-h-10 w-full items-center gap-2 rounded-lg px-3 text-sm hover:bg-sunk [&_svg]:size-4", html! { (icon(Icon::Plus)) "Allow…" }))
                        }
                        @if let Some(host) = deny_host {
                            (deny::button(host, "flex min-h-10 w-full items-center rounded-lg px-3 text-sm hover:bg-sunk", html! { "Deny always" }))
                        }
                        @if let Some(pattern) = denied {
                            a href=(deny_rule_href(pattern)) aria-label={"Deny rule " (pattern)} class="flex min-h-10 items-center rounded-lg px-3 text-sm hover:bg-sunk" { "Deny rule" }
                        }
                        @if let Some(href) = &rule {
                            a href=(href) class="flex min-h-10 items-center rounded-lg px-3 text-sm hover:bg-sunk" { "Rule" }
                        }
                    }
                }
            }
        }
    }
}

fn details_button(target: &str, time: &str, class: &str, label: Markup) -> Markup {
    html! {
        button type="button" "x-on:click"="openDetails($el)" aria-label={"Request details for " (target) " at " (time)} class=(class) { (label) }
    }
}

/// Whether the event names its sandbox by task key and run number (`DF-7 #2`). Without a number
/// (an older gateway) or a task key the sandbox is named by [`short_key`].
fn has_run_number(event: &FlowEvent) -> bool {
    event.run_number != 0 && !event.task_key.is_empty()
}

/// First 8 characters of the run id, or the source address of an unknown source.
fn short_key(event: &FlowEvent) -> String {
    sandbox_key(event).chars().take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use df_proto::gateway::v1::Verdict;
    use df_proto::pbjson_types::{Duration, Timestamp};

    /// The row without project hosts.
    fn row(event: &FlowEvent) -> Markup {
        super::row(event, &Context::default())
    }

    fn event(verdict: Verdict, phase: Phase) -> FlowEvent {
        FlowEvent {
            time: Some(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            }),
            run_id: "a4c2e7f01234".into(),
            task_key: "DF-7".into(),
            host: "203.0.113.42".into(),
            port: 22,
            method: "CONNECT".into(),
            verdict: verdict.into(),
            phase: phase.into(),
            gateway_pod: "gw-0".into(),
            flow_id: 3,
            ..Default::default()
        }
    }

    #[test]
    fn the_narrow_row_menu_trigger_is_the_icon_button() {
        let html = row(&event(Verdict::Allowed, Phase::Closed)).into_string();
        let trigger = crate::testkit::tag_around(&html, "aria-label=\"Actions for ");
        assert!(trigger.contains(ICON_BUTTON_CLASS), "{trigger}");
    }

    #[test]
    fn a_not_allowlisted_denial_of_a_run_offers_allow_in_the_slot_and_the_menu() {
        // Scenario "Action on the table row": the dialog of DF-7's row offers task, project and
        // instance scope (the dialog's options are tested in `allow`).
        let mut denied = event(Verdict::Denied, Phase::Closed);
        denied.host = "files.pythonhosted.org".into();
        denied.port = 443;
        denied.project_key = "DF".into();
        denied.reason = "not-allowlisted".into();
        let html = row(&denied).into_string();
        let dialog = "hx-get=\"/egress/log/allow?host=files.pythonhosted.org&amp;port=443&amp;task=DF-7&amp;project=DF\"";
        let slot = &html[html.find("data-slot=\"row-actions\"").unwrap()
            ..html.find("data-slot=\"row-menu\"").unwrap()];
        assert!(
            slot.contains(dialog) && slot.contains("Allow</button>"),
            "{slot}"
        );
        let menu = &html[html.find("data-slot=\"row-menu\"").unwrap()..];
        assert!(
            menu.contains(dialog) && menu.contains("Allow…</button>"),
            "{menu}"
        );
        assert!(menu.find("Request details").unwrap() < menu.find("Allow…").unwrap());
    }

    #[test]
    fn rows_denied_for_other_reasons_offer_only_the_details() {
        let mut ip = event(Verdict::Denied, Phase::Closed);
        ip.reason = "ip-literal".into();
        let mut unknown = event(Verdict::Denied, Phase::Closed);
        unknown.reason = "not-allowlisted".into();
        unknown.run_id.clear();
        for event in [ip, unknown] {
            let html = row(&event).into_string();
            assert!(!html.contains("/egress/log/allow"), "{html}");
        }
    }

    #[test]
    fn outcomes_follow_verdict_and_phase() {
        assert_eq!(
            Outcome::of(&event(Verdict::Denied, Phase::Closed)),
            Outcome::Blocked
        );
        assert_eq!(
            Outcome::of(&event(Verdict::Allowed, Phase::Opened)),
            Outcome::Open
        );
        assert_eq!(
            Outcome::of(&event(Verdict::Allowed, Phase::Closed)),
            Outcome::Allowed
        );
        // A denied event is blocked whatever its phase says.
        assert_eq!(
            Outcome::of(&event(Verdict::Denied, Phase::Opened)),
            Outcome::Blocked
        );
    }

    #[test]
    fn a_row_names_the_sandbox_by_task_key_and_run_number() {
        let mut numbered = event(Verdict::Denied, Phase::Closed);
        numbered.run_number = 2;
        let html = row(&numbered).into_string();
        assert!(html.contains(">DF-7 #2<"), "{html}");
        assert!(!html.contains("a4c2e7f0"), "{html}");
        assert!(
            html.contains("\"sandbox\":\"DF-7 #2\"")
                || html.contains("&quot;sandbox&quot;:&quot;DF-7 #2&quot;"),
            "{html}"
        );
    }

    #[test]
    fn a_blocked_row_shows_sandbox_task_destination_and_pill() {
        let html = row(&event(Verdict::Denied, Phase::Closed)).into_string();
        assert!(
            html.contains(">a4c2e7f0<") && html.contains(">DF-7<"),
            "{html}"
        );
        assert!(
            html.contains(">203.0.113.42:22<") && html.contains(">Blocked<"),
            "{html}"
        );
        assert!(html.contains("border-dashed border-failed"), "{html}");
        // The whole row is tinted, in the narrow variant only.
        assert!(
            html.contains("border-border bg-danger-soft/40 @[680px]:bg-transparent\" data-flow"),
            "{html}"
        );
        let first_cell = &html[html.find("<td").unwrap()..];
        assert!(!first_cell[..first_cell.find("</td>").unwrap()].contains("bg-danger-soft"));
        assert!(
            !html.contains(">Rule<"),
            "blocked rows offer only the details: {html}"
        );
        assert!(html.contains("data-outcome=\"blocked\""));
    }

    #[test]
    fn an_allowed_row_links_to_its_rule_and_an_open_one_says_open() {
        let mut allowed = event(Verdict::Allowed, Phase::Closed);
        allowed.matched_rule = "*.crates.io".into();
        allowed.port = 443;
        let html = row(&allowed).into_string();
        assert!(
            html.contains("href=\"/egress/allowlist?highlight=*.crates.io%3A443\""),
            "{html}"
        );
        assert!(html.contains(">Allowed<") && html.contains("border-status-completed-fg"));

        let no_rule = row(&event(Verdict::Allowed, Phase::Closed)).into_string();
        assert!(!no_rule.contains(">Rule<"));
        let open = row(&event(Verdict::Allowed, Phase::Opened)).into_string();
        assert!(
            open.contains(">Open<") && !open.contains(">Allowed<"),
            "{open}"
        );
    }

    #[test]
    fn both_table_variants_are_in_the_markup_and_the_menu_button_is_named() {
        let html = row(&event(Verdict::Denied, Phase::Closed)).into_string();
        // Wide: verdict column and inline actions appear from 680 px.
        assert!(html.contains("hidden @[680px]:table-cell"), "{html}");
        assert!(html.contains("hidden items-center justify-end gap-1 @[680px]:flex"));
        // Narrow: row edge and menu, both gone from 680 px.
        assert!(html.contains("@[680px]:border-l-0") && html.contains("relative @[680px]:hidden"));
        assert!(
            html.contains("sr-only @[680px]:hidden"),
            "verdict for assistive technology"
        );
        assert!(
            html.contains("aria-label=\"Actions for 203.0.113.42:22 at 22:13:20\""),
            "{html}"
        );
        assert!(html.contains("aria-label=\"Request details for 203.0.113.42:22 at 22:13:20\""));
    }

    #[test]
    fn the_row_carries_the_event_as_escaped_json_for_the_panel() {
        let mut closed = event(Verdict::Allowed, Phase::Closed);
        closed.host = "api.anthropic.com".into();
        closed.port = 443;
        closed.sni = "api.anthropic.com".into();
        closed.matched_rule = "api.anthropic.com".into();
        closed.bytes_out = 1536;
        closed.bytes_in = 7;
        closed.duration = Some(Duration {
            seconds: 2,
            nanos: 500_000_000,
        });
        let html = row(&closed).into_string();
        let start = html.find("data-flow=\"").unwrap() + "data-flow=\"".len();
        let attr = &html[start..start + html[start..].find('"').unwrap()];
        assert!(
            !attr.contains('<') && !attr.contains('"'),
            "escaped: {attr}"
        );
        let unescaped = attr
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
        let json: serde_json::Value = serde_json::from_str(&unescaped).unwrap();
        assert_eq!(json["method"], "CONNECT");
        assert_eq!(json["destination"], "api.anthropic.com:443");
        assert_eq!(json["bytes_out"], "1.5 KB");
        assert_eq!(json["bytes_in"], "7 B");
        assert_eq!(json["duration"], "2.5 s");
        assert_eq!(json["rule"], "api.anthropic.com");
        assert_eq!(
            json["rule_href"],
            "/egress/allowlist?highlight=api.anthropic.com%3A443"
        );
        assert_eq!(json["status"], "Allowed");
        assert!(json["pill"].as_str().unwrap().contains("Allowed"));
    }

    #[test]
    fn a_denied_event_in_the_panel_data_has_a_reason_and_no_rule() {
        let mut denied = event(Verdict::Denied, Phase::Closed);
        denied.reason = "not-allowlisted".into();
        let json: serde_json::Value =
            serde_json::from_str(&flow_json(&denied, "x:22", &Context::default())).unwrap();
        assert_eq!(json["reason"], "not-allowlisted");
        assert!(
            json["explanation"]
                .as_str()
                .unwrap()
                .contains("No egress rule")
        );
        assert_eq!(json["rule"], "");
        assert!(json["rule_href"].is_null());
        assert_eq!(json["status"], "Blocked");
        // An unknown code is shown as it is, without explanation.
        denied.reason = "from-the-future".into();
        let json: serde_json::Value =
            serde_json::from_str(&flow_json(&denied, "x:22", &Context::default())).unwrap();
        assert_eq!(json["explanation"], "");
    }

    #[test]
    fn http_status_replaces_the_verdict_as_status_and_open_tunnels_have_no_totals() {
        let mut plain = event(Verdict::Allowed, Phase::Closed);
        plain.http_status = 200;
        plain.method = "GET".into();
        let json: serde_json::Value =
            serde_json::from_str(&flow_json(&plain, "x:22", &Context::default())).unwrap();
        assert_eq!(json["status"], "200");
        let mut open = event(Verdict::Allowed, Phase::Opened);
        open.bytes_out = 99;
        let json: serde_json::Value =
            serde_json::from_str(&flow_json(&open, "x:22", &Context::default())).unwrap();
        assert_eq!(json["bytes_out"], "");
        assert_eq!(json["duration"], "");
        assert_eq!(json["status"], "Open");
    }

    #[test]
    fn unknown_sources_show_their_address() {
        let mut unknown = event(Verdict::Denied, Phase::Closed);
        unknown.run_id.clear();
        unknown.task_key.clear();
        unknown.source_ip = "10.1.2.3".into();
        let html = row(&unknown).into_string();
        assert!(
            html.contains(">10.1.2.3<") && html.contains(">unknown source<"),
            "{html}"
        );
    }

    #[test]
    fn a_gap_row_spans_the_table() {
        let html = row(&FlowEvent {
            gap: true,
            ..Default::default()
        })
        .into_string();
        assert!(html.contains("Events are missing") && html.contains("colspan=\"5\""));
    }

    #[test]
    fn the_flow_time_is_shown_as_a_utc_clock_with_seconds() {
        let flow = event(Verdict::Allowed, Phase::Closed);
        assert_eq!(time_label(&flow), "22:13:20");
    }

    #[test]
    fn byte_counts_are_short() {
        assert_eq!(bytes_label(0), "0 B");
        assert_eq!(bytes_label(1023), "1023 B");
        assert_eq!(bytes_label(1024), "1.0 KB");
        assert_eq!(bytes_label(1536), "1.5 KB");
        assert_eq!(bytes_label(5 * 1024 * 1024), "5.0 MB");
        assert!(bytes_label(u64::MAX).ends_with("GB"));
    }

    #[test]
    fn durations_are_short_labels() {
        let mut flow = event(Verdict::Allowed, Phase::Closed);
        flow.duration = Some(Duration {
            seconds: 0,
            nanos: 12_000_000,
        });
        assert_eq!(duration_label(&flow), "12 ms");
        flow.duration = Some(Duration {
            seconds: 3,
            nanos: 400_000_000,
        });
        assert_eq!(duration_label(&flow), "3.4 s");
        flow.duration = Some(Duration {
            seconds: 125,
            nanos: 0,
        });
        assert_eq!(duration_label(&flow), "2:05");
        // An open flow shows no duration, even with one: the gateway sets the elapsed time when
        // the destination connects, and only a closed flow shows it.
        let mut open = event(Verdict::Allowed, Phase::Opened);
        open.duration = Some(Duration {
            seconds: 3,
            nanos: 400_000_000,
        });
        assert_eq!(duration_label(&open), "");
    }
}
