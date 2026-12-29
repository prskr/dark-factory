# markdown-rendering Specification

## Purpose

Defines how agent-written Markdown is shown to humans in the web UI: what is rendered, what is refused because the text is untrusted, how code blocks are highlighted and themed, and how Mermaid diagrams are drawn.

## Requirements

### Requirement: Untrusted Markdown
Rendered Markdown SHALL NOT pass through raw HTML: markup in the source SHALL be shown as text. Links with unsafe schemes SHALL be dropped, every link SHALL carry `rel="noopener noreferrer nofollow"`, and images SHALL be rendered as links, so the browser fetches nothing an agent names.

#### Scenario: Script in Markdown
- **WHEN** an agent message contains `<script>alert(1)</script>`
- **THEN** the text is shown literally and no script runs

#### Scenario: Image in Markdown
- **WHEN** an agent message contains `![logo](https://example.com/logo.png)`
- **THEN** a link to the URL is shown and the browser makes no request to `example.com`

#### Scenario: JavaScript link
- **WHEN** an agent message contains `[click](javascript:alert(1))`
- **THEN** no link with a `javascript:` URL is rendered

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

### Requirement: Highlighting only completed Markdown
Markdown SHALL be rendered and highlighted only once its text is complete. An agent message SHALL stay plain text while it streams and be rendered when its turn ends.

#### Scenario: Streaming fence
- **WHEN** an agent streams a message containing a fence tagged `rust`
- **THEN** the message grows as plain text and the fence is highlighted only after the turn ends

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

### Requirement: Mermaid diagrams
A fenced code block tagged `mermaid` in completed Markdown SHALL be rendered as a diagram in the browser. Each diagram SHALL be isolated from the page so that diagram source cannot run script in the page or read its content. The diagram renderer SHALL be served by the control plane and loaded only on pages that contain a diagram.

#### Scenario: Flowchart
- **WHEN** a completed agent message contains a `mermaid` fence with `flowchart LR; A-->B`
- **THEN** a diagram with the nodes A and B is shown instead of the source

#### Scenario: Script in a diagram
- **WHEN** a `mermaid` fence contains a node label with `<img src=x onerror=alert(1)>`
- **THEN** no script runs in the page

#### Scenario: Diagram tries to lower its isolation
- **WHEN** a `mermaid` fence starts with `%%{init: {"securityLevel": "loose"}}%%` and contains a node label with `<img src=x onerror=alert(1)>`
- **THEN** the diagram stays isolated and no script runs in the page

#### Scenario: Page without diagrams
- **WHEN** a task page contains no `mermaid` fence
- **THEN** the page does not load the diagram renderer

### Requirement: Mermaid errors and theme
A diagram whose source cannot be parsed SHALL be shown as its source in a plain code block with a one-line error. Diagrams SHALL use a light or a dark diagram theme following `prefers-color-scheme` and SHALL be redrawn when it changes.

#### Scenario: Invalid diagram
- **WHEN** a `mermaid` fence contains `flowchart LR; A-->`
- **THEN** the source is shown as plain text with a one-line error, and the rest of the message renders normally

#### Scenario: Scheme changes
- **WHEN** the browser switches from light to dark while a diagram is shown
- **THEN** the diagram is redrawn in the dark diagram theme without a reload

### Requirement: Diagrams without JavaScript
Without JavaScript, a `mermaid` fence SHALL be shown as its source in a plain code block; all other Markdown of a page, including highlighted code, SHALL render without JavaScript. The content of a tool call is not part of the page (`task-ui`, "Tool call content loads when its row is opened") and needs JavaScript.

#### Scenario: Script disabled
- **WHEN** a page with a `mermaid` fence and a `rust` fence is opened with JavaScript disabled
- **THEN** the diagram source is shown as plain text and the Rust code is highlighted

#### Scenario: Tool call with scripts disabled
- **WHEN** a task page with a finished tool call is opened with JavaScript disabled
- **THEN** the row shows the title, kind and status of the call, and its content is not available

### Requirement: Diagram renderer missing
When the control plane was built without Mermaid, or the renderer fails to load, a `mermaid` fence SHALL be shown as its source in a plain code block with the one-line error "Diagram renderer not available", and the rest of the page SHALL render normally.

#### Scenario: Build without Mermaid
- **WHEN** a control plane built by plain `cargo` without Mermaid shows a message with a `mermaid` fence
- **THEN** the page does not request `/assets/vendor/mermaid.min.js`, shows the diagram source, and shows "Diagram renderer not available" below it

#### Scenario: Renderer fails to load
- **WHEN** the request for `/assets/vendor/mermaid.min.js` fails
- **THEN** each diagram on the page shows its source and "Diagram renderer not available"

### Requirement: Markdown in user messages
The visible text of a user message in the transcript SHALL be rendered as Markdown with the same rules as agent messages (untrusted input, code highlighting by fence language, code themes, Mermaid), except that a single newline SHALL be a line break. One or more blank lines SHALL separate paragraphs, as in agent messages. Hidden blocks shown with `web.showHiddenBlocks` and the queued message stack SHALL stay plain text.

#### Scenario: Code in a user message
- **WHEN** a board member sends a message with a fence tagged `rust`
- **THEN** the message bubble shows the block highlighted like the same block in an agent message

#### Scenario: Line breaks kept
- **WHEN** a board member sends "first line" and "second line" separated by a single newline
- **THEN** the message shows them on two lines

#### Scenario: Several blank lines
- **WHEN** a board member sends "first" and "second" separated by three blank lines
- **THEN** the message shows two paragraphs with the usual paragraph spacing

#### Scenario: Script in a user message
- **WHEN** a user message contains `<script>alert(1)</script>`
- **THEN** the text is shown literally and no script runs

#### Scenario: Queued message stays plain
- **WHEN** a message with a fence tagged `rust` is queued
- **THEN** the queued stack shows its text plain, without highlighting

### Requirement: GitHub Markdown extensions
Rendered Markdown SHALL support GitHub-style tables, strikethrough, task lists and autolinks in every place that renders Markdown. "Untrusted Markdown" SHALL apply to their output unchanged.

#### Scenario: Table in an agent message
- **WHEN** a completed agent message contains a pipe table
- **THEN** it is shown as an HTML table, not as raw text

#### Scenario: Table in a Markdown artifact
- **WHEN** a `.md` artifact with a pipe table is opened in Preview
- **THEN** the table is shown as an HTML table

#### Scenario: Bare URL
- **WHEN** completed Markdown contains `https://example.com` without link syntax
- **THEN** it is a link with `rel="noopener noreferrer nofollow"`, and a bare `javascript:` text is not a link

#### Scenario: Task list
- **WHEN** completed Markdown contains `- [x] done`
- **THEN** it is shown as a disabled, checked checkbox, and raw HTML in the source stays escaped

### Requirement: Table layout
A rendered Markdown table SHALL break a cell's text only between words and SHALL separate every row, the last one included, with a faint line in the text colour, and SHALL set its header row in a bold font above a stronger line, in agent bubbles, user bubbles, request cards and on panels alike. A table wider than its place SHALL scroll in its own box. Inline code outside an agent bubble SHALL use the background of its own surface, not the agent bubble's code color.

#### Scenario: Narrow column
- **WHEN** an agent message holds a table whose second column has a long sentence and the bubble is 390 px wide
- **THEN** every word of the first column stays on one line and the sentence wraps between words

#### Scenario: Rows are separated
- **WHEN** a `.md` artifact with a table of three rows is opened in Preview
- **THEN** a line separates each row from the next and the header row is bold, above a stronger line

#### Scenario: Wide table
- **WHEN** a table holds a long URL in a cell
- **THEN** the table scrolls horizontally inside its box and the page does not scroll

#### Scenario: Inline code on a panel
- **WHEN** a Markdown preview with inline code is shown in the light theme
- **THEN** the inline code reaches at least 4.5:1 against its background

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
