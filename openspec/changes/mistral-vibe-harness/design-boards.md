# Design boards: mistral-vibe-harness

- Status: approved (2026-12-20)
- Tokens added: none
- Components added or changed: none

The first preparation (2026-12-19) needed no boards: only new text and select options in existing views (the "Mistral" preset in the provider form, harness "Mistral Vibe" in the persona harness select, "Mistral Vibe · <model>" in the persona card and page lines). The provider kind (design D10) adds a field to the provider form and the provider settings page, drawn on the new page "Config - Model provider kind".

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Model provider kind / Model providers · new, Mistral preset | `/model-providers/new` | "New model provider" clicked, preset Mistral chosen (kind Mistral, OpenAI Chat Completions only, credential `mistral`); tab General. Partial board: modal only | 1440 |
| Config - Model provider kind / Model providers · new, Mistral kind with another API | `/model-providers/new` | as above; OpenAI Responses also checked, "Create model provider" clicked. Partial board: form column only | 1440 |
| Config - Model provider kind / Model providers · settings page, general, Mistral | `/model-providers/<id>` | manual seed (not built): provider Mistral (preset values, kind Mistral). Partial board: main column only | 1440 |

The existing boards stay the reference for the rest: "Config - Model providers / Model providers · new, OpenCode Go preset" and "…, models" for the preset models, "Config - Persona page / Persona page · general" and "Config - Personas / Settings · personas, identity" for the harness label.

## Decisions the specs don't carry

- The preset select lists "Mistral" last, after "OpenCode Go".
- The harness select lists "Mistral Vibe" last, after the existing harnesses.
- The persona harness select labels every option with the harness's product name via `harness_label` ("Claude Code", "OpenCode", "Mistral Vibe"), not only the new one; the stored value stays the harness id (`claude-code`, `opencode`, `mistral-vibe`). The persona card and page lines show the same label next to the model (fix round 1, kept as built).
- **Kind is always in the right column** (user decision, 2026-12-20), so the new-provider modal and the settings page match:
  - new-provider modal: "Name" alone in the first row, full width; second row "Preset" (left) and "Kind" (right), each half width with its hint below; then "Wire APIs and upstream URLs";
  - provider settings page, tab General: first row "Name" (left) and "Kind" (right), half width each, the Kind hint below the select; then "Wire APIs and upstream URLs".
- The Kind select lists "Generic" first, then "Mistral". Picking a preset sets it (Mistral preset: "Mistral"; every other preset: "Generic"); changing it by hand changes nothing else in the form.
- The kind error is an inline form error in the existing style (13 px, `color.failed`), placed below the three wire API rows and above the hint "Dark Factory passes each API through unchanged…". The wire API inputs get no error border.
- On the settings page board the page header button reads "Save" with a leading 14 px save icon (`docs/design-system.md`, "Actions"). This change does not rename the built button: it keeps "Save model provider" like the other settings pages until DF-195.
