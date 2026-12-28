# Spec Delta

## ADDED Requirements

### Requirement: Preloaded code language values
The chart SHALL expose `web.preloadCodeLanguages` (default `bash`, `python`, `json`, `yaml`, `typescript`, `markdown`) and render it as `web.preloadCodeLanguages` of the instance configuration. The values schema SHALL reject a name that is not a supported language.

#### Scenario: Default languages
- **WHEN** a release is rendered without `web.preloadCodeLanguages`
- **THEN** the instance configuration lists the six default languages under `web`

#### Scenario: No preloaded language
- **WHEN** `web.preloadCodeLanguages` is an empty list
- **THEN** the instance configuration has an empty list, not the default

#### Scenario: Unknown language
- **WHEN** `web.preloadCodeLanguages` contains `pyton`
- **THEN** rendering fails with a schema error

## MODIFIED Requirements

### Requirement: Code theme values
The chart SHALL expose `web.codeTheme.light` and `web.codeTheme.dark` (default of both `Dark Factory`) and render them as `web.codeTheme.light` and `web.codeTheme.dark` of the instance configuration. The values schema SHALL reject any name outside the bundled themes (`markdown-rendering`, "Code theme configuration").

#### Scenario: Defaults
- **WHEN** a release is rendered without code theme values
- **THEN** the instance configuration has `codeTheme` with `light: "Dark Factory"` and `dark: "Dark Factory"` under `web`

#### Scenario: Theme name with spaces
- **WHEN** `web.codeTheme.dark` is `Solarized Dark`
- **THEN** the instance configuration has `dark: "Solarized Dark"`, quoted

#### Scenario: Unknown theme
- **WHEN** `web.codeTheme.light` is `InspiredGitHub`
- **THEN** rendering fails with a schema error
