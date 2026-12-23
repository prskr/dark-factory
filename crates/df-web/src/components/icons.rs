//! Icons: a subset of Lucide (ISC licence, `LICENSE-Lucide.txt`), inlined as SVG, and the Dark
//! Factory logo.

use maud::{Markup, PreEscaped, html};

use super::host_icon::brand_glyph;

/// The available icons. Add one by saving the inner elements of its Lucide SVG as
/// `icons/<name>.svg` and adding an arm to [`Icon::svg`] and the icon to [`Icon::ALL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Plus,
    Tasks,
    Projects,
    Personas,
    Credentials,
    /// Egress allowlist (Lucide `shield-check`).
    Shield,
    /// Egress log (Lucide `activity`).
    Activity,
    /// The requests inbox (Lucide `inbox`).
    Inbox,
    /// The settings area (Lucide `settings`).
    Settings,
    LogOut,
    PanelRight,
    Close,
    Search,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Pencil,
    PullRequest,
    Issue,
    Send,
    /// A filled square: stop (the Interrupt button of the message box, the interrupted-turn row).
    Stop,
    ArrowUp,
    Link,
    /// Delete (Lucide `trash`).
    Trash,
    /// Download an export archive (Lucide `download`).
    Download,
    /// Row actions menu (Lucide `ellipsis`).
    Ellipsis,
    /// A sandbox (Lucide `box`).
    Box,
    /// A cluster service (Lucide `server`).
    Server,
    /// A host without a brand monogram (Lucide `globe`).
    Globe,
    /// More filters (Lucide `list-filter`).
    Filter,
    /// Pause the live view (Lucide `pause`).
    Pause,
    /// Resume the live view (Lucide `play`).
    Play,
    /// A tool call (Lucide `wrench`).
    Wrench,
    /// A row written by the system, not the agent (Lucide `bot-message-square`).
    BotMessage,
    /// Generic Git (branch).
    Git,
    /// A link that opens in a new tab (Lucide `external-link`).
    ExternalLink,
    /// A push in the transcript (Lucide `git-commit-horizontal`).
    GitCommit,
    /// An opened draft pull request in the transcript (Lucide `git-pull-request-draft`).
    PullRequestDraft,
    /// Open an artifact on its own page (Lucide `maximize`).
    Maximize,
    /// A text artifact (Lucide `file-text`).
    FileText,
    /// An image artifact (Lucide `image`).
    ImageFile,
    /// Collapse or expand the task list (Lucide `panel-left`).
    PanelLeft,
    /// Show a hidden value (Lucide `eye`).
    Eye,
    /// Hide a shown value (Lucide `eye-off`).
    EyeOff,
    /// Copy to the clipboard (Lucide `copy`).
    Copy,
    /// The sort menu of the task list (Lucide `arrow-down-up`).
    ArrowDownUp,
    /// The chats (Lucide `message-square`).
    Chat,
    /// Archive a chat (Lucide `archive`).
    Archive,
    /// Back out of an archived chat or artifact (Lucide `arrow-left`).
    ArrowLeft,
    /// The agent's reasoning in the transcript (Lucide `brain`).
    Brain,
    /// A received webhook event in the transcript (Lucide `webhook`).
    Webhook,
    /// A call in progress; spun by the caller (Lucide `loader-circle`).
    Loader,
    /// Generate a text with the factory minion (Lucide `wand-sparkles`).
    WandSparkles,
    /// The split view of a Markdown field (Lucide `columns-2`).
    Columns,
    /// A chosen option of a single-choice answer (Lucide `circle-check`).
    CircleCheck,
    /// A chosen option of a multiple-choice answer (Lucide `square-check`).
    SquareCheck,
    /// An error toast (Lucide `circle-alert`).
    CircleAlert,
    /// The skills section of the settings area (Lucide `book-open`).
    BookOpen,
    /// Save a form (Lucide `save`).
    Save,
    /// A pinned memory (Lucide `pin`).
    Pin,
    /// Undo the memory changes of a run (Lucide `undo-2`).
    Undo,
    /// The agent waits for a decision (Lucide `hourglass`).
    Hourglass,
    /// Routines (Lucide `calendar-clock`).
    CalendarClock,
    /// Build an image (Lucide `hammer`).
    Hammer,
    /// Load again (Lucide `refresh-cw`).
    Refresh,
}

impl Icon {
    pub const ALL: &'static [Self] = &[
        Self::Plus,
        Self::Tasks,
        Self::Projects,
        Self::Personas,
        Self::Credentials,
        Self::Shield,
        Self::Activity,
        Self::Inbox,
        Self::Settings,
        Self::LogOut,
        Self::PanelRight,
        Self::Close,
        Self::Search,
        Self::Check,
        Self::ChevronDown,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::Pencil,
        Self::PullRequest,
        Self::Issue,
        Self::Send,
        Self::Stop,
        Self::ArrowUp,
        Self::Link,
        Self::Trash,
        Self::Download,
        Self::Ellipsis,
        Self::Box,
        Self::Server,
        Self::Globe,
        Self::Filter,
        Self::Pause,
        Self::Play,
        Self::Wrench,
        Self::BotMessage,
        Self::Git,
        Self::ExternalLink,
        Self::GitCommit,
        Self::PullRequestDraft,
        Self::Maximize,
        Self::FileText,
        Self::ImageFile,
        Self::PanelLeft,
        Self::Eye,
        Self::EyeOff,
        Self::Copy,
        Self::ArrowDownUp,
        Self::Chat,
        Self::Archive,
        Self::ArrowLeft,
        Self::Brain,
        Self::Webhook,
        Self::Loader,
        Self::WandSparkles,
        Self::Columns,
        Self::CircleCheck,
        Self::SquareCheck,
        Self::CircleAlert,
        Self::BookOpen,
        Self::Save,
        Self::Pin,
        Self::Undo,
        Self::Hourglass,
        Self::CalendarClock,
        Self::Hammer,
        Self::Refresh,
    ];

    /// Inner SVG elements of the 24x24 icon, from `icons/<name>.svg` (Lucide, same inner markup
    /// as the file of the icon; the trailing newline of the file is not part of it).
    fn body(self) -> &'static str {
        self.svg().trim_end()
    }

    const fn svg(self) -> &'static str {
        match self {
            Self::Wrench => include_str!("icons/wrench.svg"),
            Self::BotMessage => include_str!("icons/bot_message.svg"),
            Self::Plus => include_str!("icons/plus.svg"),
            Self::Tasks => include_str!("icons/tasks.svg"),
            Self::Projects => include_str!("icons/projects.svg"),
            Self::Personas => include_str!("icons/personas.svg"),
            Self::Credentials => include_str!("icons/credentials.svg"),
            Self::Shield => include_str!("icons/shield.svg"),
            Self::Activity => include_str!("icons/activity.svg"),
            Self::Inbox => include_str!("icons/inbox.svg"),
            Self::Settings => include_str!("icons/settings.svg"),
            Self::LogOut => include_str!("icons/log_out.svg"),
            Self::PanelRight => include_str!("icons/panel_right.svg"),
            Self::Close => include_str!("icons/close.svg"),
            Self::Search => include_str!("icons/search.svg"),
            Self::Check => include_str!("icons/check.svg"),
            Self::ChevronDown => include_str!("icons/chevron_down.svg"),
            Self::ChevronLeft => include_str!("icons/chevron_left.svg"),
            Self::ChevronRight => include_str!("icons/chevron_right.svg"),
            Self::Pencil => include_str!("icons/pencil.svg"),
            Self::PullRequest => include_str!("icons/pull_request.svg"),
            Self::Issue => include_str!("icons/issue.svg"),
            Self::Send => include_str!("icons/send.svg"),
            Self::Stop => include_str!("icons/stop.svg"),
            Self::ArrowUp => include_str!("icons/arrow_up.svg"),
            Self::Git => include_str!("icons/git.svg"),
            Self::GitCommit => include_str!("icons/git_commit.svg"),
            Self::Maximize => include_str!("icons/maximize.svg"),
            Self::FileText => include_str!("icons/file_text.svg"),
            Self::ImageFile => include_str!("icons/image_file.svg"),
            Self::PanelLeft => include_str!("icons/panel_left.svg"),
            Self::Eye => include_str!("icons/eye.svg"),
            Self::EyeOff => include_str!("icons/eye_off.svg"),
            Self::Copy => include_str!("icons/copy.svg"),
            Self::ArrowDownUp => include_str!("icons/arrow_down_up.svg"),
            Self::Chat => include_str!("icons/chat.svg"),
            Self::Archive => include_str!("icons/archive.svg"),
            Self::ArrowLeft => include_str!("icons/arrow_left.svg"),
            Self::Loader => include_str!("icons/loader.svg"),
            Self::WandSparkles => include_str!("icons/wand_sparkles.svg"),
            Self::Columns => include_str!("icons/columns.svg"),
            Self::CircleCheck => include_str!("icons/circle_check.svg"),
            Self::CircleAlert => include_str!("icons/circle_alert.svg"),
            Self::BookOpen => include_str!("icons/book_open.svg"),
            Self::Save => include_str!("icons/save.svg"),
            Self::Pin => include_str!("icons/pin.svg"),
            Self::Undo => include_str!("icons/undo.svg"),
            Self::Hourglass => include_str!("icons/hourglass.svg"),
            Self::CalendarClock => include_str!("icons/calendar_clock.svg"),
            Self::Hammer => include_str!("icons/hammer.svg"),
            Self::Refresh => include_str!("icons/refresh.svg"),
            Self::SquareCheck => include_str!("icons/square_check.svg"),
            Self::Brain => include_str!("icons/brain.svg"),
            Self::Webhook => include_str!("icons/webhook.svg"),
            Self::PullRequestDraft => include_str!("icons/pull_request_draft.svg"),
            Self::Trash => include_str!("icons/trash.svg"),
            Self::Download => include_str!("icons/download.svg"),
            Self::Ellipsis => include_str!("icons/ellipsis.svg"),
            Self::Box => include_str!("icons/box.svg"),
            Self::Server => include_str!("icons/server.svg"),
            Self::Globe => include_str!("icons/globe.svg"),
            Self::Filter => include_str!("icons/filter.svg"),
            Self::Pause => include_str!("icons/pause.svg"),
            Self::Play => include_str!("icons/play.svg"),
            Self::ExternalLink => include_str!("icons/external_link.svg"),
            Self::Link => include_str!("icons/link.svg"),
        }
    }
}

/// The icon of a forge integration (`None`: no integration, generic Git). Named by `label` for
/// assistive technology and as tooltip.
pub fn forge_icon(kind: Option<&df_core::ForgeKind>) -> Markup {
    let (glyph, name, data) = match kind {
        Some(df_core::ForgeKind::Forgejo) => return forgejo_logo(),
        Some(df_core::ForgeKind::GitHub) => (brand_glyph("github"), "GitHub", "github"),
        Some(df_core::ForgeKind::Other(name)) => (icon(Icon::Git), name.as_str(), "git"),
        None => (icon(Icon::Git), "Git", "git"),
    };
    html! {
        span class="inline-flex shrink-0" data-forge=(data) role="img" aria-label=(name) title=(name) { (glyph) }
    }
}

/// The Forgejo logo as drawn on the design canvas: a git graph in Forgejo's orange and red, so it
/// does not follow the text colour. Forgejo logo (c) Forgejo contributors, CC BY-SA 4.0,
/// <https://forgejo.org>; shown only to identify the forge.
fn forgejo_logo() -> Markup {
    html! {
        span class="inline-flex shrink-0" data-forge="forgejo" role="img" aria-label="Forgejo" title="Forgejo" {
            svg class="size-5 shrink-0" viewBox="0 0 212 212" aria-hidden="true" {
                g fill="none" stroke-width="25" {
                    path d="M58 168V70a50 50 0 0 1 50-50h20" stroke="#ff6600" {}
                    path d="M58 168v-30a50 50 0 0 1 50-50h20" stroke="#d40000" {}
                    circle cx="142" cy="20" r="18" stroke="#ff6600" {}
                    circle cx="142" cy="88" r="18" stroke="#d40000" {}
                    circle cx="58" cy="180" r="18" stroke="#d40000" {}
                }
            }
        }
    }
}

/// The Dark Factory mark on a 32-unit grid: a saw-tooth roof over six sandboxes, four of them
/// lit. Brand colours instead of tokens, because it always sits on its dark tile. The favicon
/// `assets/logo.svg` is the same mark on the tile without the accent edge. Tailwind scans this
/// file: a word here that names a utility adds its rule to `app.css`.
const LOGO_MARK: &str = include_str!("icons/logo.svg");

/// The logo of the navigation rail: the mark on a dark 44 px tile with a 1.5 px accent edge.
/// Decorative like [`icon`]: the link around it carries the name.
pub fn logo() -> Markup {
    html! {
        svg class="size-11 shrink-0" viewBox="0 0 44 44" aria-hidden="true" {
            rect x="0.75" y="0.75" width="42.5" height="42.5" rx="11.25"
                fill="#0c0a09" stroke="#00ff41" stroke-width="1.5" {}
            // The mark cropped to its content (3 to 29), 24 px in the middle of the tile.
            svg x="10" y="10" width="24" height="24" viewBox="3 3 26 26" {
                (PreEscaped(LOGO_MARK.trim_end()))
            }
        }
    }
}

/// An inline icon in the text colour. Decorative: it is hidden from assistive technology, so the
/// control that holds it needs its own accessible name.
pub fn icon(icon: Icon) -> Markup {
    html! {
        svg class="size-5 shrink-0" viewBox="0 0 24 24" fill="none" stroke="currentColor"
            stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" {
            (PreEscaped(icon.body()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAVICON: &str = include_str!("../../assets/logo.svg");

    #[test]
    fn the_rail_logo_is_the_mark_on_a_dark_tile_with_an_accent_edge() {
        let html = logo().into_string();
        assert!(html.contains(LOGO_MARK.trim_end()), "{html}");
        assert!(
            html.contains("fill=\"#0c0a09\" stroke=\"#00ff41\" stroke-width=\"1.5\""),
            "{html}"
        );
        assert!(
            html.contains("class=\"size-11 shrink-0\"") && html.contains("aria-hidden=\"true\""),
            "{html}"
        );
    }

    #[test]
    fn the_favicon_is_the_same_mark_on_the_tile_without_the_accent_edge() {
        assert!(FAVICON.contains(LOGO_MARK.trim_end()), "{FAVICON}");
        assert!(
            FAVICON.contains("<rect width=\"32\" height=\"32\" rx=\"7\" fill=\"#0c0a09\"/>"),
            "{FAVICON}"
        );
        assert!(!FAVICON.contains("stroke"), "no accent edge: {FAVICON}");
    }

    #[test]
    fn the_mark_uses_only_the_brand_colours() {
        for fill in LOGO_MARK.split("fill=\"").skip(1) {
            let colour = &fill[..fill.find('"').unwrap()];
            assert!(
                ["#e7e5e4", "#00ff41", "#44403c"].contains(&colour),
                "{colour}"
            );
        }
    }

    #[test]
    fn every_icon_has_a_body_of_inner_svg_elements() {
        for glyph in Icon::ALL {
            let body = glyph.body();
            assert!(body.starts_with('<'), "{glyph:?}: {body:?}");
            assert!(!body.ends_with('\n'), "{glyph:?}");
            assert!(!body.contains("<svg"), "{glyph:?}: no wrapper");
        }
    }

    #[test]
    fn credentials_icon_is_the_lucide_key() {
        assert!(
            Icon::Credentials
                .body()
                .contains("cx=\"7.5\" cy=\"15.5\" r=\"5.5\"")
        );
    }

    #[test]
    fn the_external_link_icon_is_the_lucide_one() {
        assert!(Icon::ExternalLink.body().contains("M15 3h6v6"));
    }

    #[test]
    fn forge_icons_are_named_and_marked_by_kind() {
        use df_core::ForgeKind;
        let forgejo = forge_icon(Some(&ForgeKind::Forgejo)).into_string();
        assert!(
            forgejo.contains("data-forge=\"forgejo\"")
                && forgejo.contains("aria-label=\"Forgejo\""),
            "{forgejo}"
        );
        // The logo of the canvas: its own viewBox and brand colors.
        assert!(
            forgejo.contains("viewBox=\"0 0 212 212\"")
                && forgejo.contains("#ff6600")
                && forgejo.contains("#d40000")
        );
        let github = forge_icon(Some(&ForgeKind::GitHub)).into_string();
        assert!(
            github.contains("data-forge=\"github\"")
                && github.contains("fill=\"currentColor\"")
                && github.contains("d=\"M12 .297c-6.63")
        );
        let other = forge_icon(Some(&ForgeKind::Other("gitea".into()))).into_string();
        assert!(other.contains("data-forge=\"git\"") && other.contains("title=\"gitea\""));
        let none = forge_icon(None).into_string();
        assert!(none.contains("data-forge=\"git\"") && none.contains("aria-label=\"Git\""));
    }

    #[test]
    fn every_icon_is_decorative_inline_svg_without_external_references() {
        for glyph in Icon::ALL {
            let html = icon(*glyph).into_string();
            assert!(
                html.contains("aria-hidden=\"true\"") && html.contains("currentColor"),
                "{glyph:?}"
            );
            assert!(
                html.contains("<path")
                    || html.contains("<circle")
                    || html.contains("<rect")
                    || html.contains("<line"),
                "{glyph:?}"
            );
            assert!(!html.contains("http"), "{glyph:?}");
        }
    }
}
