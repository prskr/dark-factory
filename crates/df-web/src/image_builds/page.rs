//! The build page `/projects/{key}/builds/{number}` (`specs/image-builds`, "Build logs"): the
//! state, the details of the build and its log, which the stream appends to while the build runs.

use axum::Extension;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use df_core::ImageBuildState;
use df_db::image_builds::{ImageBuild, LogPosition, get_build_by_number, list_log};
use jiff::Timestamp;
use maud::{Markup, html};

use super::list::meta;
use super::log::LogRenderer;
use crate::WebState;
use crate::auth::CurrentUser;
use crate::components::{Icon, Tone, build_badge, icon, short_time, tone_badge};
use crate::htmx::Region;
use crate::layout::{Nav, Shell, layout};
use crate::responses::{internal_error, not_found};

/// Chunks the page renders at most; a log holds at most 10 MiB in chunks of 64 KiB.
const PAGE_CHUNKS: i64 = 400;

/// Hex digits kept at the start and at the end of a long value.
const HEAD: usize = 12;
const TAIL: usize = 4;

/// `value` as the details show it: the first 12 and last 4 characters around an ellipsis, the whole
/// value in the element's `title`.
fn long_value(value: &str) -> Markup {
    html! { span title=(value) { (shortened(value)) } }
}

/// The digest `sha256:<hex>` with the first 12 and last 4 hex digits.
fn digest_value(digest: &str) -> Markup {
    match digest.split_once(':') {
        Some((algorithm, hex)) => {
            html! { span title=(digest) { (algorithm) ":" (shortened(hex)) } }
        }
        None => long_value(digest),
    }
}

/// The image `<repository>:<context hash>-<number>` with the hash shortened.
fn image_value(image: &str) -> Markup {
    let shortened_tag = image.rsplit_once(':').and_then(|(repository, tag)| {
        let (hash, number) = tag.rsplit_once('-')?;
        Some(format!("{repository}:{}-{number}", shortened(hash)))
    });
    html! { span title=(image) { (shortened_tag.as_deref().unwrap_or(image)) } }
}

/// The first 12 and last 4 characters around an ellipsis; a value that short stays whole.
fn shortened(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() > HEAD + TAIL + 1 {
        let head: String = chars.iter().take(HEAD).collect();
        let tail: String = chars.iter().skip(chars.len() - TAIL).collect();
        format!("{head}…{tail}")
    } else {
        value.to_owned()
    }
}

/// The title row: "Build #<n>". State and "Cancel" are in the details.
fn header(build: &ImageBuild) -> Markup {
    html! {
        h1 class="mb-5 text-2xl font-semibold" { "Build #" (build.number) }
    }
}

fn cancel_button_on_page(key: &str, number: i64) -> Markup {
    // On this page the answer is the details, not the list; they name the build, so "Cancel" is
    // the verb alone.
    html! {
        button type="button" hx-post={"/projects/" (key) "/builds/" (number) "/cancel"}
            hx-target=(Region::BuildDetails.selector()) hx-swap="outerHTML"
            class=(crate::components::action_class(crate::components::ButtonKind::Secondary)) {
            (crate::components::icon_label(Icon::Close, "Cancel"))
        }
    }
}

/// A label and its value: side by side below 1280 px, the label above the value in the column.
fn row(label: &str, value: Markup) -> Markup {
    html! {
        div class="flex flex-col gap-1 py-2 sm:flex-row sm:gap-0 xl:flex-col xl:gap-1 xl:py-0" {
            dt class="w-30 shrink-0 text-sm text-muted" { (label) }
            dd class="min-w-0 break-words text-sm" { (value) }
        }
    }
}

/// The state with its badge, and "Cancel" while the build is not over.
fn state_row(build: &ImageBuild) -> Markup {
    html! {
        div class="flex items-center justify-between gap-3" {
            div class="flex flex-col items-start gap-1" {
                span class="text-sm text-muted" { "State" }
                (build_badge(build.state))
            }
            @if !build.state.is_terminal() {
                (cancel_button_on_page(&build.project_key, build.number))
            }
        }
    }
}

fn placeholder(text: &str) -> Markup {
    html! { span class="text-muted" { (text) } }
}

/// The details: the failure notice, the state with "Cancel", and the rows Commit, Context hash,
/// Image, Digest and Started. A value the build has not got says why: not yet while it runs, not
/// at all once it is over. From 1280 px a column fixed at the right edge (the stylesheet keeps the
/// page content clear of it), so it stays in view while the log scrolls; above the log below that.
pub(super) fn details(build: &ImageBuild, now: Timestamp) -> Markup {
    let over = build.state.is_terminal();
    let missing = |over_text: &'static str, active_text: &'static str| {
        placeholder(if over { over_text } else { active_text })
    };
    html! {
        aside id=(Region::BuildDetails.id()) aria-labelledby="build-details-heading"
            class="build-details" {
            div class="hidden h-16 shrink-0 items-center border-b border-border px-5 xl:flex" {
                h2 id="build-details-heading" class="text-base font-semibold" { "Details" }
            }
            div class="build-details-body" {
                @if let Some(reason) = build.failure_reason.as_deref().filter(|_| build.state == ImageBuildState::Failed) {
                    div role="alert" class="flex items-start gap-2 rounded-xl bg-danger-soft px-4 py-3 text-sm" {
                        span class="mt-0.5 text-failed" { (icon(Icon::CircleAlert)) }
                        p { span class="font-semibold" { "Failed: " } (reason) }
                    }
                }
                (state_row(build))
                dl {
                    (row("Commit", match (&build.commit_sha, &build.base_branch) {
                        (Some(sha), Some(branch)) => html! { span class="font-mono" title=(sha) { (sha.get(..7).unwrap_or(sha)) " on " (branch) } },
                        _ => missing("Not read", "Not read yet"),
                    }))
                    (row("Context hash", match &build.context_hash {
                        Some(hash) => html! { span class="font-mono" { (long_value(hash)) } },
                        None => missing("Not computed", "Not computed yet"),
                    }))
                    (row("Image", {
                        let name = match &build.image_ref {
                            Some(image) if build.state == ImageBuildState::Succeeded => {
                                html! { span class="font-mono" { (image_value(image)) } }
                            }
                            Some(image) if !over => {
                                html! { span class="font-mono" { (image_value(image)) } }
                            }
                            _ => missing("Not built", "Not built yet"),
                        };
                        // Build retention (design D8): the note goes on its own line below the
                        // image name, whatever the registry answered.
                        html! {
                            (name)
                            @if let Some(deleted) = build.image_deleted_at {
                                span class="block text-sm text-muted" { "Deleted on " (short_time(deleted)) }
                            } @else if let Some(error) = build.image_delete_error.as_deref() {
                                span class="block text-sm text-muted" { "Not deleted: " (error) }
                            }
                        }
                    }))
                    (row("Digest", match &build.digest {
                        Some(digest) => html! { span class="font-mono" { (digest_value(digest)) } },
                        None => missing("Not pushed", "Not pushed yet"),
                    }))
                    (row("Started", html! {
                        @let started = meta(build, now).replacen("Started ", "", 1);
                        @if build.state == ImageBuildState::Running {
                            (started.replacen(" · ", " · running for ", 1))
                        } @else {
                            (started)
                        }
                    }))
                }
            }
        }
    }
}

/// The text of an empty log.
fn empty_log(build: &ImageBuild) -> &'static str {
    match build.state {
        ImageBuildState::Failed if build.started_at.is_some() && build.image_ref.is_none() => {
            "No output: the build failed before its pod started."
        }
        ImageBuildState::Queued | ImageBuildState::Preparing | ImageBuildState::Running => {
            "No output yet."
        }
        _ => "No output.",
    }
}

fn byte_label(bytes: i64) -> String {
    const KIB: f64 = 1024.0;
    #[expect(clippy::cast_precision_loss, reason = "display only")]
    let value = bytes as f64;
    if value >= KIB * KIB {
        format!("{:.1} MiB", value / (KIB * KIB))
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// "Live" while the build is not over; the stream removes it.
fn live_badge() -> Markup {
    html! { span id=(Region::BuildLive.id()) { (tone_badge(Tone::Completed, "Live")) } }
}

/// A switch like the "Highlighting" switch of the Markdown fields; `state` is the component's
/// boolean it shows, `toggle` the expression that flips it.
fn log_switch(label: &str, id: Option<&str>, state: &str, toggle: &str) -> Markup {
    html! {
        button type="button" id=[id] role="switch" aria-checked="false" ":aria-checked"=(state)
            "x-on:click"=(toggle)
            class="inline-flex min-h-8 items-center gap-2 text-meta font-medium text-muted" {
            (label)
            span aria-hidden="true" class="relative inline-block h-4 w-7 rounded-full" ":class"={(state) " ? 'bg-accent-strong' : 'bg-muted'"} {
                span class="absolute top-0.5 size-3 rounded-full bg-panel" ":class"={(state) " ? 'left-3.5' : 'left-0.5'"} {}
            }
        }
    }
}

/// The log box with the lines of `chunks` (already rendered into `lines`), and the switches
/// "Wrap lines" and, while the build runs, "Follow" (`scripts/buildLog.ts`). The stream removes
/// "Follow" with the end of the build. Once build retention deleted the log (design D8), the box
/// shows only when, without the lines, the dropped-output note or the "Wrap lines" switch.
fn log_section(build: &ImageBuild, lines: &Markup, any_output: bool) -> Markup {
    let running = !build.state.is_terminal();
    let config = serde_json::json!({ "follow": running }).to_string();
    html! {
        section aria-labelledby="build-log-heading" x-data={"buildLog(" (config) ")"} class="space-y-3 rounded-xl border border-border bg-panel p-4 md:p-6" {
            div class="flex flex-wrap items-center justify-between gap-2" {
                div class="flex items-center gap-2" {
                    h2 id="build-log-heading" class="text-lead font-semibold" { "Log" }
                    @if running { (live_badge()) }
                }
                div class="flex items-center gap-4" {
                    @if build.log_deleted_at.is_none() {
                        (log_switch("Wrap lines", None, "wrap", "wrap = !wrap"))
                    }
                    @if running {
                        (log_switch("Follow", Some(Region::BuildFollow.id()), "follow", "toggleFollow()"))
                    }
                }
            }
            div id=(Region::BuildLog.id()) x-ref="log" ":data-wrap"="wrap" class="overflow-x-auto rounded-lg bg-sunk p-3 font-mono text-xs leading-5" {
                @if let Some(deleted) = build.log_deleted_at {
                    p class="font-sans text-muted" { "Log deleted on " (short_time(deleted)) "." }
                } @else {
                    @if build.log_dropped_bytes > 0 {
                        p class="font-sans text-xs text-muted italic" { "Earlier output dropped: " (byte_label(build.log_dropped_bytes)) ". The log keeps the last 10 MiB." }
                    }
                    (lines)
                    @if !any_output {
                        p id=(Region::BuildLogEmpty.id()) class="font-sans text-muted" { (empty_log(build)) }
                    }
                }
            }
        }
    }
}

/// `GET /projects/{key}/builds/{number}`.
pub(super) async fn show(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
    Path((key, number)): Path<(String, i64)>,
) -> Response {
    let build = match get_build_by_number(&state.pool, &key, number).await {
        Ok(Some(build)) => build,
        Ok(None) => return not_found("The build"),
        Err(e) => return internal_error(&e),
    };
    let chunks = match list_log(&state.pool, build.id, 0, PAGE_CHUNKS).await {
        Ok(chunks) => chunks,
        Err(e) => return internal_error(&e),
    };
    let mut renderer = LogRenderer::after(LogPosition {
        lines: 0,
        last_container: None,
    });
    let lines = html! { @for chunk in &chunks { (renderer.render(chunk)) } };
    let last = chunks.last().map_or(0, |chunk| chunk.id);
    let body = html! {
        // Full width: from 1280 px the log takes the space between the settings sidebar and the
        // details column.
        div id="build-page" {
            a href={"/projects/" (key)} class="mb-3 inline-flex min-h-11 items-center gap-1 text-sm text-muted hover:text-text lg:min-h-9" {
                (icon(Icon::ChevronLeft)) "Project settings"
            }
            (header(&build))
            (details(&build, Timestamp::now()))
            (log_section(&build, &lines, !chunks.is_empty()))
            @if !build.state.is_terminal() {
                div id=(Region::BuildStream.id()) hx-sse:connect={"/projects/" (key) "/builds/" (number) "/events?after=" (last)} hx-swap="none" {}
            }
        }
    };
    layout(
        &format!("Build #{number} of {key}"),
        Nav::ProjectSettings,
        &Shell::new(&user, &state).await,
        body,
    )
    .into_response()
}
