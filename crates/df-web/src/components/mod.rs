//! The component library of the web UI (`docs/design-system.md`).
//!
//! Pages are composed from these maud functions. They take typed arguments (`ButtonKind`, `Tone`,
//! `TaskStatus`) and only use semantic color tokens from `styles/input.css`, never a raw palette
//! color. Call sites add layout (spacing, grid placement) around them, not styling.

pub mod actions;
pub mod badges;
pub mod detail_head;
pub mod dialog;
pub mod forms;
pub mod host_icon;
pub mod icons;
pub(crate) mod labels;
pub mod lists;
pub(crate) mod log;
pub mod overlay;
pub mod persona_avatar;
pub mod project_host;
pub(crate) mod request_card;
#[cfg(test)]
mod select_guard;
pub mod shell;
pub mod table;
pub mod tabs;
pub mod task_row;
pub mod time;
pub mod toast;
pub mod transcript;

pub use actions::{
    ButtonKind, ICON_BUTTON_CLASS, ROUND_ACTION_CLASS, ROUND_PILL_CLASS, ROUND_TOGGLE_CLASS,
    action_class, button, button_with_icon, filter_toggle, icon_label, link_button,
    round_toggle_state, submit_button,
};
pub use badges::{
    DotSize, StatusDot, Tone, attached_badge, build_badge, change_label_badge, change_label_text,
    chip, count_label, count_pill, deleted_marker, filter_chip, harness_label, needs_you_dot,
    run_state_label, status_badge, status_dot, task_link, task_link_class, tone_badge,
};
pub(crate) use detail_head::detail_head;
pub use dialog::{
    BUTTON_ROW_CLASS, Confirm, DIALOG_CLASS, DIALOG_TEXT_CLASS, DialogFrame, confirm_dialog,
    ref_dialog,
};
pub use forms::{
    FormErrors, MENU_ITEM_CLASS, MESSAGE_TEXTAREA_CLASS, MarkdownField, MenuItem, Preview,
    action_menu, field, field_error, field_label, form_error, form_group, icon_menu, legend_label,
    markdown_field, message_box, mono_text_field_of_form, readonly_field, readonly_field_compact,
    search_menu, select_field, text_field, textarea_field,
};
pub use host_icon::{HostIconSize, host_icon};
pub use icons::{Icon, forge_icon, icon, logo};
pub use lists::{
    EmptyPanel, EmptySize, SMALL_HEADING_CLASS, definition_list, empty_panel, empty_state, section,
    section_marked,
};
pub use overlay::{
    DialogStyle, INITIAL_DETAILS_TAB, ResizeSide, column_resize, details_panel,
    details_panel_with_heading, dialog, dialog_close, dialog_with, wide_dialog_with_action,
};
pub use persona_avatar::{AvatarSize, PersonaLabel, persona_avatar, persona_avatar_preview};
pub use project_host::{HostRole, ProjectHosts, issue_role, project_forge_kind, role_icon};
pub use shell::{
    CreateAction, avatar, bottom_bar, floating_create, initials, page_header,
    page_header_with_subtitle, phone_profile_menu, profile_menu, rail, settings_sidebar,
};
pub use table::{
    Cell, actions_cell, data_table, entry_button, entry_button_with_chip, entry_link, entry_tr,
    name_cell, separator, td, th, tr, tr_with_id,
};
pub use tabs::{MarkerInset, TAB_CLASS, TabCount, TabItem, TabsStyle, tab_class, tab_marker, tabs};
pub use task_row::{RowLevel, TaskRow, task_row};
pub use time::short_time;
pub use toast::{ToastTone, error_toast, toast, toast_answer, with_toast};
pub use transcript::QueuedState;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    const DOC: &str = include_str!("../../../../docs/design-system.md");
    const CSS: &str = include_str!("../../styles/input.css");
    /// WCAG 2.x minimum for body text. No token pair is reserved for large text (3:1).
    const MIN_TEXT_CONTRAST: f64 = 4.5;
    /// Foreground and background tokens of the text pairs in `docs/design-system.md`,
    /// "Contrast ratios".
    const TEXT_PAIRS: [(&str, &str); 40] = [
        ("avatar-1-fg", "avatar-1-bg"),
        ("avatar-2-fg", "avatar-2-bg"),
        ("avatar-3-fg", "avatar-3-bg"),
        ("avatar-4-fg", "avatar-4-bg"),
        ("avatar-5-fg", "avatar-5-bg"),
        ("avatar-6-fg", "avatar-6-bg"),
        ("avatar-7-fg", "avatar-7-bg"),
        ("avatar-8-fg", "avatar-8-bg"),
        ("text", "app"),
        ("text", "panel"),
        ("text", "raised"),
        ("text", "me-bg"),
        ("text", "sunk"),
        ("muted", "app"),
        ("muted", "panel"),
        ("muted", "sunk"),
        ("muted", "raised"),
        ("faint", "app"),
        ("faint", "panel"),
        ("faint", "sunk"),
        ("faint", "raised"),
        ("faint", "accent-soft"),
        ("failed", "raised"),
        ("failed", "panel"),
        ("failed", "app"),
        ("failed", "danger-soft"),
        ("accent-strong", "panel"),
        ("accent-strong", "accent-soft"),
        ("on-accent", "accent"),
        ("agent-fg", "agent-bg"),
        ("agent-fg", "code-on-agent"),
        ("rail-ink", "rail"),
        ("accent", "rail"),
        ("status-running-fg", "status-running-bg"),
        ("status-waiting-fg", "status-waiting-bg"),
        ("status-queued-fg", "status-queued-bg"),
        ("status-completed-fg", "status-completed-bg"),
        ("status-failed-fg", "status-failed-bg"),
        ("status-limited-fg", "status-limited-bg"),
        ("status-review-fg", "status-review-bg"),
    ];

    /// Names of the variables in the light `:root` block of the stylesheet.
    fn tokens() -> Vec<String> {
        let block = CSS
            .split(":root {")
            .nth(1)
            .and_then(|b| b.split('}').next());
        block
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.trim().strip_prefix("--"))
            .filter_map(|line| line.split(':').next())
            .map(str::to_string)
            .collect()
    }

    /// The `--name: #rrggbb` colors of the first `:root { … }` block in `css`.
    fn colors(css: &str) -> HashMap<String, String> {
        let block = css
            .split(":root {")
            .nth(1)
            .and_then(|b| b.split('}').next());
        block
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.trim().strip_prefix("--")?.split_once(':'))
            .map(|(name, value)| {
                let value = value.trim().trim_end_matches(';');
                (name.to_string(), value.to_string())
            })
            .filter(|(_, value)| value.len() == 7 && value.starts_with('#'))
            .collect()
    }

    /// Light and dark colors; the dark theme keeps every light value it does not redefine.
    fn themes() -> [(&'static str, HashMap<String, String>); 2] {
        let light = colors(CSS);
        let mut dark = light.clone();
        let dark_css = CSS
            .split("@media (prefers-color-scheme: dark)")
            .nth(1)
            .expect("dark theme block in styles/input.css");
        dark.extend(colors(dark_css));
        [("light", light), ("dark", dark)]
    }

    /// Relative luminance of `#rrggbb` (WCAG 2.x).
    fn luminance(hex: &str) -> f64 {
        let channel = |at: usize| {
            let c = f64::from(u8::from_str_radix(&hex[at..at + 2], 16).unwrap()) / 255.0;
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn contrast_follows_the_wcag_formula() {
        assert!((contrast("#000000", "#ffffff") - 21.0).abs() < 1e-9);
        assert!((contrast("#ffffff", "#ffffff") - 1.0).abs() < 1e-9);
        // The lightest grey that meets 4.5:1 on white, and the next lighter one.
        assert!(contrast("#767676", "#ffffff") >= MIN_TEXT_CONTRAST);
        assert!(contrast("#777777", "#ffffff") < MIN_TEXT_CONTRAST);
    }

    #[test]
    fn every_text_pair_meets_the_minimum_contrast_in_both_themes() {
        for (theme, colors) in themes() {
            for (fg, bg) in TEXT_PAIRS {
                let (Some(fg_hex), Some(bg_hex)) = (colors.get(fg), colors.get(bg)) else {
                    panic!("`{fg}` or `{bg}` is not a hex color of the {theme} theme");
                };
                let ratio = contrast(fg_hex, bg_hex);
                assert!(
                    ratio >= MIN_TEXT_CONTRAST,
                    "{theme}: `{fg}` on `{bg}` is {ratio:.2}:1, below {MIN_TEXT_CONTRAST}:1"
                );
            }
        }
    }

    /// The classes of the `@apply` lines of the stylesheet source, which leave no utility selector
    /// in `app.css`.
    fn apply_classes() -> Vec<String> {
        CSS.split("@apply ")
            .skip(1)
            .filter_map(|rest| rest.split(';').next())
            .flat_map(str::split_whitespace)
            .map(str::to_string)
            .collect()
    }

    fn violations(classes: impl IntoIterator<Item = String>) -> Vec<String> {
        classes
            .into_iter()
            .filter_map(|class| {
                crate::testkit::forbidden_class(&class).map(|why| format!("{class} ({why})"))
            })
            .collect()
    }

    #[test]
    #[cfg_attr(
        not(df_web_styles),
        ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
    )]
    fn no_page_uses_a_palette_colour_or_an_arbitrary_type_or_radius_value() {
        let css = crate::app_css().expect("app.css is embedded");
        let mut found = violations(crate::testkit::selector_classes(&css));
        found.sort();
        found.dedup();
        assert!(
            found.is_empty(),
            "use a token of `docs/design-system.md` instead: {found:#?}"
        );
    }

    #[test]
    fn no_apply_uses_a_palette_colour_or_an_arbitrary_type_or_radius_value() {
        let found = violations(apply_classes());
        assert!(
            found.is_empty(),
            "use a token of `docs/design-system.md` instead: {found:#?}"
        );
    }

    /// The CSS tokens named in the token table of the "`PenPot` mapping" section of `doc`, one per
    /// row: the second cell, in backticks. Rows without a CSS token say `(none)`.
    fn mapped_tokens(doc: &str) -> Vec<String> {
        let section = doc
            .split("## PenPot mapping")
            .nth(1)
            .and_then(|s| s.split("### Tokens").nth(1))
            .and_then(|s| s.split("\n## ").next())
            .unwrap_or_default();
        section
            .lines()
            .filter_map(|line| line.trim().strip_prefix('|'))
            .filter_map(|row| row.split('|').nth(1))
            .filter_map(|cell| cell.trim().strip_prefix('`')?.strip_suffix('`'))
            .map(str::to_string)
            .collect()
    }

    /// The tokens of the stylesheet that `mapped` lacks, and the mapped ones the stylesheet lacks.
    fn mapping_gaps(mapped: &[String], tokens: &[String]) -> (Vec<String>, Vec<String>) {
        let unmapped = tokens
            .iter()
            .filter(|t| !mapped.contains(t))
            .cloned()
            .collect();
        let missing = mapped
            .iter()
            .filter(|m| !tokens.contains(m))
            .cloned()
            .collect();
        (unmapped, missing)
    }

    #[test]
    fn every_penpot_token_maps_to_a_stylesheet_token() {
        let tokens = tokens();
        let mapped = mapped_tokens(DOC);
        assert!(mapped.len() > 40, "{mapped:?}");

        let (unmapped, missing) = mapping_gaps(&mapped, &tokens);

        assert!(
            unmapped.is_empty(),
            "not in the PenPot mapping: {unmapped:?}"
        );
        assert!(
            missing.is_empty(),
            "not a token of the stylesheet: {missing:?}"
        );
    }

    #[test]
    fn the_mapping_check_fails_on_a_row_that_names_a_missing_token() {
        let doc = "## PenPot mapping\n\n### Tokens\n\n| PenPot token | CSS token |\n|---|---|\n| `color.app` | `app` |\n| `color.x` | `no-such-token` |\n\n## Next\n";
        let tokens = vec!["app".to_string(), "panel".to_string()];

        let (unmapped, missing) = mapping_gaps(&mapped_tokens(doc), &tokens);

        assert_eq!(unmapped, ["panel"]);
        assert_eq!(missing, ["no-such-token"]);
    }

    #[test]
    fn every_type_and_radius_token_is_documented() {
        let theme = CSS
            .split("@theme {")
            .nth(1)
            .and_then(|b| b.split('}').next())
            .expect("`@theme` block of styles/input.css");
        let tokens: Vec<&str> = theme
            .lines()
            .filter_map(|line| line.trim().strip_prefix("--"))
            .filter_map(|line| line.split(':').next())
            .collect();
        assert!(tokens.len() >= 9, "{tokens:?}");
        for token in tokens {
            // `--text-meta` is the utility `text-meta`, `--radius-control` is `rounded-control`.
            let utility = token.replacen("radius-", "rounded-", 1);
            assert!(
                DOC.contains(&format!("`{utility}`")),
                "`{utility}` is not in docs/design-system.md"
            );
        }
    }

    #[test]
    fn every_token_of_the_stylesheet_is_documented() {
        let tokens = tokens();
        assert!(tokens.len() > 20, "{tokens:?}");
        for token in tokens {
            // A `-fg` token shares its table row with the `-bg` token.
            let documented = token
                .strip_suffix("-fg")
                .map_or(token.clone(), |base| format!("{base}-bg"));
            assert!(
                DOC.contains(&format!("`{documented}`")),
                "token `{token}` is not in docs/design-system.md"
            );
        }
    }

    #[test]
    fn the_code_classes_take_their_colors_from_the_hl_variables() {
        // D7 of `arborium-highlighting`: the block and the nine classes read the `--hl-*`
        // variables, so a theme of `arborium` configured with `web.codeTheme` overrides the
        // variables in `code-theme.css` and every place that shows code follows one theme.
        for class in [
            "keyword", "string", "number", "type", "function", "property", "comment",
        ] {
            assert!(
                CSS.contains(&format!(".hl-{class} {{ color: var(--hl-{class}); }}")),
                "no rule `.hl-{class}` with its variable"
            );
        }
        assert!(
            CSS.contains(".hl-code { color: var(--hl-text); background-color: var(--hl-bg); }"),
            "no rule for the code block"
        );
        assert!(
            CSS.contains(".hl-added { background-color: var(--diff-add); }")
                && CSS.contains(".hl-removed { background-color: var(--diff-del); }"),
            "the added and removed lines take the diff tints of the page"
        );
        // The nine variables exist in both color schemes.
        let dark = CSS
            .split("@media (prefers-color-scheme: dark)")
            .nth(1)
            .expect("dark theme block in styles/input.css");
        for variable in [
            "hl-bg",
            "hl-text",
            "hl-keyword",
            "hl-string",
            "hl-number",
            "hl-type",
            "hl-function",
            "hl-property",
            "hl-comment",
        ] {
            assert!(
                tokens().iter().any(|token| token == variable),
                "{variable} in light"
            );
            assert!(
                dark.contains(&format!("--{variable}:")),
                "{variable} in dark"
            );
        }
        // D7: the light word tints stay at 20 %, or several code colors would fall below the
        // minimum contrast on a changed word.
        assert!(CSS.contains("--diff-word-add: color-mix(in srgb, #166534 20%, transparent);"));
        assert!(CSS.contains("--diff-word-del: color-mix(in srgb, #991b1b 20%, transparent);"));
    }

    #[test]
    fn every_component_is_documented() {
        let components = [
            "ButtonKind",
            "button",
            "submit_button",
            "link_button",
            "action_class",
            "ICON_BUTTON_CLASS",
            "Tone",
            "status_badge",
            "tone_badge",
            "chip",
            "filter_chip",
            "FormErrors",
            "field",
            "text_field",
            "textarea_field",
            "markdown_field",
            "Preview",
            "select_field",
            "form_error",
            "search_menu",
            "MenuItem",
            "dialog",
            "dialog_with",
            "wide_dialog_with_action",
            "dialog_close",
            "details_panel",
            "section",
            "definition_list",
            "empty_state",
            "empty_panel",
            "user_message",
            "agent_message",
            "thought",
            "queued_message",
            "run_divider",
            "tool_row",
            "tool_group",
            "tool_content",
            "webhook_row",
            "plan",
            "notice",
            "unreadable",
            "rail",
            "bottom_bar",
            "CreateAction",
            "data_table",
            "ROUND_ACTION_CLASS",
            "confirm_dialog",
            "ref_dialog",
            "tabs",
            "TabsStyle",
            "status_dot",
            "StatusDot",
            "count_label",
            "count_pill",
            "field_label",
            "legend_label",
            "SMALL_HEADING_CLASS",
            "message_box",
            "task_row",
            "request_card",
            "count_badge",
            "ROUND_TOGGLE_CLASS",
            "QueuedState",
            "profile_menu",
            "initials",
            "logo",
            "page_header",
            "avatar",
            "icon",
            "forge_icon",
            "host_icon",
        ];
        for name in components {
            assert!(
                DOC.contains(&format!("`{name}")),
                "component `{name}` is not in docs/design-system.md"
            );
        }
        assert!(DOC.contains("## Review checklist"));
    }
}
