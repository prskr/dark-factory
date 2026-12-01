//! The styling rules of `web-ui-shell` "Pages use only design tokens", as a matcher over class
//! names. The guard tests of `components` run it over the compiled stylesheet and the `@apply`
//! lines of `styles/input.css`, the rendered-page test of `task_pages` over rendered HTML.

/// The 22 Tailwind palettes.
const PALETTES: [&str; 22] = [
    "slate", "gray", "zinc", "neutral", "stone", "red", "orange", "amber", "yellow", "lime",
    "green", "emerald", "teal", "cyan", "sky", "blue", "indigo", "violet", "purple", "fuchsia",
    "pink", "rose",
];

/// Utilities that take a colour (a fixed colour or a palette colour), with their dash: a bare word
/// of the source becomes a rule of the stylesheet, which the size budget of `app.css` counts.
const COLOUR_UTILITIES: [&str; 17] = [
    "text-",
    "bg-",
    "border-",
    "ring-",
    "outline-",
    "fill-",
    "stroke-",
    "from-",
    "via-",
    "to-",
    "divide-",
    "decoration-",
    "caret-",
    "accent-",
    "shadow-",
    "placeholder-",
    "ring-offset-",
];

const RADIUS_SIDES: [&str; 14] = [
    "t", "r", "b", "l", "s", "e", "tl", "tr", "br", "bl", "ss", "se", "es", "ee",
];

/// The black scrim behind modal dialogs and sheets: the only fixed colours a page may use.
const ALLOWED: [&str; 2] = ["backdrop:bg-black/50", "bg-black/40"];

/// The utility of `class` without its variants: the part after the last `:` outside brackets.
fn utility(class: &str) -> &str {
    let mut depth = 0_usize;
    let mut start = 0;
    for (at, c) in class.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => start = at + 1,
            _ => {}
        }
    }
    class[start..].trim_start_matches(['!', '-'])
}

/// Why a page must not use `class`, or `None`.
pub(crate) fn forbidden_class(class: &str) -> Option<&'static str> {
    if ALLOWED.contains(&class) {
        return None;
    }
    let utility = utility(class);
    let without_opacity = utility.split('/').next().unwrap_or(utility);
    let parts: Vec<&str> = without_opacity.split('-').collect();
    if parts.len() >= 3
        && PALETTES.contains(&parts[parts.len() - 2])
        && parts[parts.len() - 1].chars().all(|c| c.is_ascii_digit())
    {
        return Some("palette colour");
    }
    if let Some((prefix, colour)) = without_opacity.rsplit_once('-')
        && COLOUR_UTILITIES.contains(&format!("{prefix}-").as_str())
        && (colour == "white" || colour == "black")
    {
        return Some("fixed colour");
    }
    if ["text-[", "leading-[", "tracking-["]
        .iter()
        .any(|p| utility.starts_with(p))
    {
        return Some("arbitrary type value");
    }
    if utility.starts_with("rounded-[")
        || RADIUS_SIDES
            .iter()
            .any(|side| utility.starts_with(&format!("rounded-{side}-[")))
    {
        return Some("arbitrary radius");
    }
    let arbitrary_colour = ["#", "rgb", "hsl", "oklch", "var(", "color:"]
        .iter()
        .any(|open| {
            COLOUR_UTILITIES
                .iter()
                .any(|prefix| utility.starts_with(&format!("{prefix}[{open}")))
        });
    arbitrary_colour.then_some("arbitrary colour")
}

/// The forbidden class names in rendered HTML.
pub(crate) fn forbidden_classes(html: &str) -> Vec<String> {
    html.split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .filter(|token| forbidden_class(token).is_some())
        .map(str::to_string)
        .collect()
}

/// The class names a stylesheet selects: every `.name` with its escapes resolved. A `.` inside a
/// declaration (`.5rem`) yields a name no rule matches.
pub(crate) fn selector_classes(css: &str) -> Vec<String> {
    let mut classes = Vec::new();
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '.' {
            continue;
        }
        let mut name = String::new();
        while let Some(&next) = chars.peek() {
            if next == '\\' {
                chars.next();
                if let Some(escaped) = chars.next() {
                    name.push(escaped);
                }
            } else if next.is_alphanumeric() || next == '-' || next == '_' {
                name.push(next);
                chars.next();
            } else {
                break;
            }
        }
        if !name.is_empty() {
            classes.push(name);
        }
    }
    classes
}

#[cfg(test)]
mod tests {
    use super::*;

    // The forbidden classes are built with `concat!`: Tailwind turns every class-like string of the
    // sources into a rule of `app.css`, which the guard would then reject.
    #[test]
    fn palette_colours_are_forbidden_with_variants_and_opacity() {
        for class in [
            concat!("bg-slate", "-900"),
            concat!("hover:text-sky", "-400"),
            concat!("md:border-rose", "-500/50"),
            concat!("ring-violet", "-300"),
        ] {
            assert_eq!(forbidden_class(class), Some("palette colour"), "{class}");
        }
    }

    #[test]
    fn white_and_black_are_forbidden_except_for_the_scrim() {
        for class in [
            concat!("text-wh", "ite"),
            concat!("bg-whi", "te/80"),
            concat!("text-bl", "ack"),
            concat!("bg-bla", "ck/60"),
            concat!("hover:border-bl", "ack"),
        ] {
            assert_eq!(forbidden_class(class), Some("fixed colour"), "{class}");
        }
        assert_eq!(forbidden_class("backdrop:bg-black/50"), None);
        assert_eq!(forbidden_class("bg-black/40"), None);
    }

    #[test]
    fn arbitrary_type_radius_and_colour_values_are_forbidden() {
        for (class, why) in [
            (concat!("text-", "[13px]"), "arbitrary type value"),
            (concat!("md:leading-", "[1.2]"), "arbitrary type value"),
            (concat!("tracking-", "[0.02em]"), "arbitrary type value"),
            (concat!("rounded-", "[10px]"), "arbitrary radius"),
            (concat!("rounded-t-", "[18px]"), "arbitrary radius"),
            (concat!("bg-", "[#ff0000]"), "arbitrary colour"),
            (concat!("text-", "[var(--x)]"), "arbitrary type value"),
            (concat!("border-", "[rgb(0,0,0)]"), "arbitrary colour"),
        ] {
            assert_eq!(forbidden_class(class), Some(why), "{class}");
        }
    }

    #[test]
    fn tokens_variants_and_arbitrary_spacing_pass() {
        for class in [
            "text-meta",
            "text-text",
            "rounded-control",
            "rounded-t-sheet",
            "[&_svg]:size-4",
            concat!("pl-", "[17px]"),
            concat!("grid-cols-", "[76px_1fr]"),
            "[body[data-view=task]_&]:hidden",
            "border-current/20",
            "bg-sunk",
        ] {
            assert_eq!(forbidden_class(class), None, "{class}");
        }
    }

    #[test]
    fn selector_classes_resolve_escapes() {
        let css = ".md\\:x-\\[1px\\]:hover{width:.5rem}.y\\/80,.a{}";
        let classes = selector_classes(css);
        assert!(classes.contains(&"md:x-[1px]".to_string()), "{classes:?}");
        assert!(classes.contains(&"y/80".to_string()), "{classes:?}");
        assert!(classes.contains(&"a".to_string()), "{classes:?}");
    }

    #[test]
    fn rendered_html_is_scanned_for_forbidden_classes() {
        let html = format!(
            "<p class=\"mt-2 {}\" :class=\"open ? '{}' : ''\">",
            concat!("text-gray", "-500"),
            concat!("rounded-", "[4px]")
        );
        assert_eq!(forbidden_classes(&html).len(), 2, "{html}");
    }
}
