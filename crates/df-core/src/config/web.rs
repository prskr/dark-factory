//! Web UI settings (`web` of the instance configuration).

use serde::{Deserialize, Serialize};

/// Web UI settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebConfig {
    /// Show transcript content blocks marked `hidden` (instructions for the agent), for
    /// debugging prompts. Read at startup.
    #[serde(default)]
    pub show_hidden_blocks: bool,
    /// Themes of highlighted code blocks per color scheme. Read at startup.
    #[serde(default)]
    pub code_theme: CodeThemes,
    /// The languages whose highlighting is loaded at startup, before the control plane accepts
    /// requests (D5 of `arborium-highlighting`). Every other language loads on first use, so the
    /// option does not change which languages are highlighted. Read at startup; a name that is
    /// not a supported language fails startup.
    #[serde(default = "default_preload_code_languages")]
    pub preload_code_languages: Vec<String>,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            show_hidden_blocks: false,
            code_theme: CodeThemes::default(),
            preload_code_languages: default_preload_code_languages(),
        }
    }
}

/// The default of `web.preloadCodeLanguages` (D5): the languages agents write most. SQL is not
/// among them: it needs 9.3 MB, more than the six together.
pub const DEFAULT_PRELOAD_CODE_LANGUAGES: [&str; 6] =
    ["bash", "python", "json", "yaml", "typescript", "markdown"];

fn default_preload_code_languages() -> Vec<String> {
    DEFAULT_PRELOAD_CODE_LANGUAGES
        .iter()
        .map(|name| (*name).to_string())
        .collect()
}

/// The own code theme (D7 of `arborium-highlighting`): its colors are the `--hl-*` variables of
/// `styles/input.css`, one set per color scheme. Valid for both `web.codeTheme` options and their
/// default; every other valid name is the display name of a theme bundled with `arborium`.
pub const DARK_FACTORY_CODE_THEME: &str = "Dark Factory";

/// The names of the code themes (`web.codeTheme`): `Dark Factory` or the display name of a theme
/// bundled with `arborium`. The control plane checks them at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeThemes {
    /// Theme in the light UI theme.
    #[serde(default = "default_code_theme")]
    pub light: String,
    /// Theme in the dark UI theme.
    #[serde(default = "default_code_theme")]
    pub dark: String,
}

impl Default for CodeThemes {
    fn default() -> Self {
        Self {
            light: default_code_theme(),
            dark: default_code_theme(),
        }
    }
}

fn default_code_theme() -> String {
    DARK_FACTORY_CODE_THEME.into()
}
