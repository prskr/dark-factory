# Design boards: arborium-highlighting

- Status: approved (2026-12-28)
- Tokens added: `color.code.number`, `color.code.type`, `color.code.property` (sets `light` and `dark`); `color.code.bg`, `.text`, `.keyword`, `.string`, `.function`, `.comment` changed to the `Dark Factory` values
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Diffs / Diff block · highlighted | `/tasks/<key>` | manual seed (not built): two opened diff blocks: new file `docs/setup.md` (+3: `## Install`, an empty line, a line with inline code); `src/lib.rs` (+3 −2: a changed line inside a `/* … */` comment, a `debug!` line with a string, `cents.round()` replaced by `(cents + 0.5).floor()`, changed words emphasised). Partial board: blocks only | 1440 |
| Tasks - Markdown / Markdown · fences, Dark Factory | `/tasks/<key>` | manual seed (not built): a user message with a `toml` fence and a `lua` fence (plain), an agent message with a `rust` fence holding an attribute, a struct, a comment, a string and a number. Partial board: transcript only | 1440 |
| Config - Persona page / Persona page · system prompt, 1024, editor (changed) | `/personas/<id>?tab=system-prompt` | existing board; the headings now take `color.code.function` | 1024 |

## Decisions the specs don't carry

- Token values (light / dark): `bg` `#FFFFFF` / `#292524`, `text` `#1C1917` / `#F5F5F4` (the UI text colour; D7 names no text value), `keyword` `#701A75` / `#F0ABFC`, `string` `#14532D` / `#86EFAC`, `number` `#7C2D12` / `#FDBA74`, `type` `#134E4A` / `#5EEAD4`, `function` `#1E3A8A` / `#93C5FD`, `property` `#0C4A6E` / `#BAE6FD`, `comment` `#44403C` / `#D6D3D1`. The variables of `Dark Factory` in `styles/input.css` take these values; `docs/design-system.md` lists the nine tokens as built.
- A Markdown heading text has the function colour in a diff and in a fence; the `##` marker stays in the text colour (it is punctuation in the `arborium` grammar; changed and board redrawn 2026-12-28). Inline code in Markdown source has no colour of its own. In the editor the `#` marker keeps its token colour (spec "Heading in the code theme").
- An emphasised word keeps the colour of its part (comment, number) on top of the word tint. In PenPot the word tint is the status colour at 20 % over the line tint; under Dark it only approximates the CSS values, and `styles/input.css` is the source for them.
- A fence keeps the code background and its 4 px radius inside the inverted agent bubble and inside the user bubble; no border.
- Expected classes on the boards: Rust attributes and struct fields `hl-property`, `struct`/`let`/`pub fn`/`as` `hl-keyword`, `Session`/`Cookie`/`u32`/`f64`/`i64` `hl-type`, calls and macros `hl-function`; TOML table names `hl-type`, keys `hl-property`. Where the `arborium` grammar assigns a different class, the grammar wins; the boards only show the colours.
- Section 7 of `tasks.md` (tech debt) needs no board: TD-98 adds only a native `title` tooltip to the egress rule cells; the other entries change no view.
- Drift found and left alone: PenPot `color.me-bg` is `#ECEBE9` / `#292524`, `input.css` has `#E7E5E4` / `#44403C`. The PenPot dark preview therefore shows the user bubble's fence on its own colour; in the UI it stands out.
