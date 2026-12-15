//! The build log as the build page shows it (`specs/image-builds`, "Build log view"): escape codes
//! removed, a number per stored line, an unnumbered line that names the container, and the lines
//! that start a Containerfile instruction in semibold. Matching runs per line when rendering, not
//! when storing; maud escapes the text.

use df_db::image_builds::{LogChunk, LogContainer, LogPosition};
use maud::{Markup, html};

/// Instructions whose line starts a build step.
const INSTRUCTIONS: [&str; 12] = [
    "FROM",
    "RUN",
    "COPY",
    "ADD",
    "WORKDIR",
    "ENV",
    "ARG",
    "USER",
    "ENTRYPOINT",
    "CMD",
    "LABEL",
    "EXPOSE",
];

/// Numbers the lines of consecutive chunks and names the container where it changes.
#[derive(Debug, Clone)]
pub(crate) struct LogRenderer {
    next_line: u64,
    container: Option<LogContainer>,
}

impl LogRenderer {
    /// A renderer that continues after the chunks `position` describes.
    pub(crate) fn after(position: LogPosition) -> Self {
        Self {
            next_line: u64::try_from(position.lines).unwrap_or_default() + 1,
            container: position.last_container,
        }
    }

    /// The lines of `chunk`, with a container line first when the chunk's container differs from
    /// the previous chunk's.
    pub(crate) fn render(&mut self, chunk: &LogChunk) -> Markup {
        let heading = (self.container != Some(chunk.container)).then_some(chunk.container);
        self.container = Some(chunk.container);
        let text = chunk.text.strip_suffix('\n').unwrap_or(&chunk.text);
        let lines: Vec<(u64, String)> = text
            .split('\n')
            .map(|line| {
                let number = self.next_line;
                self.next_line += 1;
                (number, clean_line(line))
            })
            .collect();
        html! {
            @if let Some(container) = heading {
                div class="pt-2 font-medium text-muted first:pt-0" data-container=(container.as_str()) { (container.as_str()) }
            }
            // `log-line` (styles/input.css): unwrapped, a line keeps its width and the box scrolls
            // sideways; the "Wrap lines" switch of the log box wraps it.
            @for (number, line) in &lines {
                div class="log-line" {
                    span class="w-8 shrink-0 select-none text-right text-faint" { (number) }
                    span class=(if is_step(line) { "font-semibold" } else { "font-normal" }) { (line) }
                }
            }
        }
    }
}

/// `line` without escape sequences and, for progress output, without what a carriage return
/// overwrote: only the text after the last `\r` stays.
pub(crate) fn clean_line(line: &str) -> String {
    let visible = line.rsplit('\r').next().unwrap_or(line);
    strip_escapes(visible)
}

/// Removes CSI (`ESC [ … final`), OSC (`ESC ] … BEL` or `ESC \`) and two-byte escape sequences.
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                // Parameters and intermediates end at a final byte in `@` to `~`.
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            // Any other escape is `ESC` and one more character.
            _ => {}
        }
    }
    out
}

/// Whether `line` starts a Containerfile instruction (after an optional `INFO[<n>]` prefix) or a
/// `STEP <n>/<m>`.
pub(crate) fn is_step(line: &str) -> bool {
    let rest = line
        .strip_prefix("INFO[")
        .and_then(|after| after.split_once(']'))
        .filter(|(count, _)| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
        .map_or(line, |(_, rest)| rest.trim_start());
    if let Some(step) = rest.strip_prefix("STEP ") {
        return step.split_once('/').is_some_and(|(n, m)| {
            !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
                && m.bytes().next().is_some_and(|b| b.is_ascii_digit())
        });
    }
    INSTRUCTIONS.iter().any(|instruction| {
        rest.strip_prefix(instruction)
            .is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(container: LogContainer, text: &str) -> LogChunk {
        LogChunk {
            id: 1,
            container,
            text: text.to_owned(),
        }
    }

    #[test]
    fn instruction_lines_are_steps_with_or_without_the_info_prefix() {
        for line in [
            "RUN apt-get update",
            "INFO[0011] RUN apt-get update",
            "FROM docker.io/library/debian:12",
            "STEP 3/7: RUN make",
            "INFO[0002] STEP 1/2",
            "CMD",
            "EXPOSE 8080",
            "INFO[0004] EXPOSE 8080",
        ] {
            assert!(is_step(line), "{line}");
        }
        for line in [
            "Reading package lists...",
            "RUNNING",
            "run apt-get update",
            "INFO[] RUN x",
            "STEP three",
            "  RUN indented",
        ] {
            assert!(!is_step(line), "{line}");
        }
    }

    #[test]
    fn escape_codes_are_removed_and_progress_keeps_the_last_state() {
        assert_eq!(clean_line("\u{1b}[1;32mok\u{1b}[0m done"), "ok done");
        assert_eq!(clean_line("10%\r50%\r100%"), "100%");
        assert_eq!(clean_line("\u{1b}]0;title\u{7}text"), "text");
        assert_eq!(clean_line("\u{1b}]8;;http://x\u{1b}\\link"), "link");
    }

    #[test]
    fn lines_are_numbered_across_chunks_and_the_container_is_named_when_it_changes() {
        let mut renderer = LogRenderer::after(LogPosition {
            lines: 0,
            last_container: None,
        });

        let first = renderer
            .render(&chunk(
                LogContainer::Builder,
                "INFO[0011] RUN apt-get update\nReading\n",
            ))
            .into_string();
        let second = renderer
            .render(&chunk(LogContainer::Builder, "done\n"))
            .into_string();
        let third = renderer
            .render(&chunk(LogContainer::Pusher, "pushed\n"))
            .into_string();

        assert!(first.contains("data-container=\"builder\""));
        assert!(first.contains("font-semibold\">INFO[0011] RUN apt-get update"));
        assert!(first.contains("font-normal\">Reading"));
        assert!(first.contains(">1</span>") && first.contains(">2</span>"));
        assert!(second.contains(">3</span>") && !second.contains("data-container"));
        assert!(third.contains("data-container=\"pusher\"") && third.contains(">4</span>"));
    }

    #[test]
    fn a_continued_log_starts_after_the_given_position() {
        let mut renderer = LogRenderer::after(LogPosition {
            lines: 9,
            last_container: Some(LogContainer::Builder),
        });

        let html = renderer
            .render(&chunk(LogContainer::Builder, "next\n"))
            .into_string();

        assert!(html.contains(">10</span>") && !html.contains("data-container"));
    }

    #[test]
    fn html_in_the_output_is_escaped() {
        let mut renderer = LogRenderer::after(LogPosition {
            lines: 0,
            last_container: None,
        });

        let html = renderer
            .render(&chunk(LogContainer::Builder, "<script>alert(1)</script>\n"))
            .into_string();

        assert!(
            html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "{html}"
        );
        assert!(!html.contains("<script>"));
    }
}
