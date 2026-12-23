//! The lines of a log box, shared by the build log and the sidecar log: escape codes removed, a
//! number per line, long lines scrolling sideways. maud escapes the text, so a line never
//! becomes markup.

use maud::{Markup, html};

/// One numbered line; `weight` is the font weight class of the text.
pub(crate) fn log_line(number: u64, weight: &str, text: &str) -> Markup {
    // `log-line` (styles/input.css): unwrapped, a line keeps its width and the box scrolls
    // sideways; a "Wrap lines" switch of the box wraps it.
    html! {
        div class="log-line" {
            span class="w-8 shrink-0 select-none text-right text-faint" { (number) }
            span class=(weight) { (text) }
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
