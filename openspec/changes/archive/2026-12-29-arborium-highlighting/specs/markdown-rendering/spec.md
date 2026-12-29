# Spec Delta

## ADDED Requirements

### Requirement: Preloaded code languages
The instance config option `web.preloadCodeLanguages` SHALL list the languages whose highlighting is loaded at startup, before the control plane accepts requests. The default SHALL be `bash`, `python`, `json`, `yaml`, `typescript` and `markdown`; an empty list SHALL be valid. A name SHALL resolve like a fence tag. The option SHALL NOT change which languages are highlighted. An unknown name SHALL fail startup with an error naming the option and the valid names.

#### Scenario: Default languages
- **WHEN** the control plane starts without `web.preloadCodeLanguages`
- **THEN** the six default languages are loaded and no other

#### Scenario: Language of the operator's domain
- **WHEN** the instance config sets `web.preloadCodeLanguages: [rust, sql]`
- **THEN** Rust and SQL are loaded at startup, and a fence tagged `python` is still highlighted

#### Scenario: Alias in the list
- **WHEN** the instance config sets `web.preloadCodeLanguages: [py, Rust]`
- **THEN** the control plane starts, and Python and Rust are loaded at startup

#### Scenario: Typo in a language name
- **WHEN** the instance config sets `web.preloadCodeLanguages: [pyton]`
- **THEN** the control plane does not start and reports `web.preloadCodeLanguages`, `pyton` and the list of valid names

### Requirement: Loading a code language on first use
A supported language that is not preloaded SHALL be loaded when it is used first, once per process, also when several requests use it at the same time. It SHALL stay loaded until the process ends.

#### Scenario: First use on several pages at once
- **WHEN** two requests render a fence tagged `go` at the same time and Go is not loaded
- **THEN** Go is loaded once and both pages show the fence highlighted

### Requirement: Supported code languages
Highlighting SHALL support Bash, C, C++, C#, CSS, Diff, Dockerfile, Go, HCL, HTML, INI, Java, JavaScript, JSON, Make, Markdown, PHP, Protobuf, Python, Ruby, Rust, Scala, SQL, Starlark, TOML, TSX, TypeScript, WIT, XML and YAML. PHP code SHALL be highlighted also without an opening `<?php` tag.

#### Scenario: TypeScript and TOML
- **WHEN** a message contains a fence tagged `ts` and a fence tagged `toml`
- **THEN** both are highlighted

#### Scenario: PHP without the opening tag
- **WHEN** a message contains a fence tagged `php` with `$total = "0";` and no `<?php`
- **THEN** `"0"` has the string color, and the fence shows no added text

#### Scenario: Language without support
- **WHEN** a message contains a fence tagged `lua`
- **THEN** its content is shown as plain text

### Requirement: Time limit for highlighting
Highlighting one text SHALL stop after 500 ms of highlighting work. One text is a Markdown text with all its fences, one file, or both sides of one diff. Code that is not highlighted by then SHALL be shown as plain, escaped text, complete and without an error. Loading a language SHALL NOT count towards the limit.

#### Scenario: Deeply nested code
- **WHEN** an agent message contains a fence tagged `yaml` with 64 KiB of `[`
- **THEN** the message is rendered within about a second and the fence shows the whole text without highlighting

#### Scenario: Nesting that brackets do not show
- **WHEN** an artifact `notes.md` holds 64 KiB of `*`
- **THEN** its source view is rendered within about a second as plain text

#### Scenario: Several difficult fences
- **WHEN** a Markdown text holds ten fences tagged `rust` with 64 KiB of `(` each
- **THEN** the whole text is rendered within about a second, with plain fences

### Requirement: Code cannot stop the control plane
No text SHALL end the control plane process when it is highlighted, whatever its language, nesting or length.

#### Scenario: Deep nesting in a short text
- **WHEN** a fence tagged `markdown` holds 255 times `> `
- **THEN** the text is shown and the control plane keeps running

#### Scenario: PHP heredoc
- **WHEN** a fence tagged `php` holds a heredoc that is opened and closed
- **THEN** the text is shown and the control plane keeps running

## MODIFIED Requirements

### Requirement: Code highlighting by fence language
A fenced code block SHALL be syntax-highlighted when its info string names a supported language by name, alias or file extension ("Supported code languages"). A block without a language, with an unsupported language or with more than 64 KiB of content SHALL be rendered as plain, escaped text. The language SHALL NOT be guessed from the content.

#### Scenario: Rust block
- **WHEN** a completed agent message contains a fence tagged `rust`
- **THEN** keywords, strings and comments of the block are highlighted

#### Scenario: Extension as language
- **WHEN** a fence is tagged `rs`
- **THEN** it is highlighted like a fence tagged `rust`

#### Scenario: No language
- **WHEN** a fence has no info string
- **THEN** its content is shown as plain text, without highlighting

#### Scenario: Unknown language
- **WHEN** a fence is tagged `no-such-language`
- **THEN** its content is shown as plain text and the message renders without error

#### Scenario: Oversized block
- **WHEN** a fence tagged `rust` holds more than 64 KiB
- **THEN** its content is shown as plain text

#### Scenario: Markup inside code
- **WHEN** a fence tagged `html` contains `<script>alert(1)</script>`
- **THEN** the code is shown highlighted as text and no script runs

### Requirement: Code themes per color scheme
Highlighted code SHALL use the theme configured for the light color scheme in the light UI theme and the theme configured for the dark color scheme in the dark UI theme, switching with `prefers-color-scheme` without a reload. A code block SHALL show its theme's background, inside agent message bubbles too. Every color of the default theme SHALL meet the minimum contrast of the page contrast check.

#### Scenario: Default themes
- **WHEN** no code themes are configured
- **THEN** code uses the light colors of `Dark Factory` in the light UI theme and its dark colors in the dark UI theme, and the keywords, strings and comments meet the minimum contrast

#### Scenario: Scheme changes while the page is open
- **WHEN** the browser switches from light to dark while a task page with highlighted code is open
- **THEN** the code switches to the dark code theme without a reload

### Requirement: Code theme configuration
The instance config options `web.codeTheme.light` and `web.codeTheme.dark` SHALL each name one of the bundled themes: `Dark Factory` (the default, with colors for each color scheme) or a theme that the highlighter brings, for example `GitHub Light` or `Gruvbox Dark`. An unknown name SHALL fail control plane startup with an error naming the option and the valid themes. Themes are read at startup. A theme that is not a default MAY miss the minimum contrast.

#### Scenario: Operator picks Solarized
- **WHEN** the instance config sets `web.codeTheme.light: "Solarized Light"` and `web.codeTheme.dark: "Solarized Dark"`
- **THEN** code is shown in the Solarized themes after the control plane starts

#### Scenario: Only one theme configured
- **WHEN** the instance config sets only `web.codeTheme.dark: "Gruvbox Dark"`
- **THEN** code uses `Gruvbox Dark` in the dark UI theme and `Dark Factory` in the light UI theme

#### Scenario: Operator looks for a theme
- **WHEN** an operator opens the configuration reference in the docs
- **THEN** it lists every name that `web.codeTheme.light` and `web.codeTheme.dark` accept, with light and dark themes apart

#### Scenario: Typo in a theme name
- **WHEN** the instance config sets `web.codeTheme.dark: "Monokay"`
- **THEN** the control plane does not start and reports `web.codeTheme.dark` and the list of valid themes
