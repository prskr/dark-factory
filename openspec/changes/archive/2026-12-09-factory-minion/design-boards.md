# Design boards: factory-minion

- Status: approved (2026-12-09)
- Tokens added: none
- Components added or changed: `Icon button` (Components): variants Icon `WandSparkles` and `Loader`, Size Desktop and Phone, State Default

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Factory minion / Model providers · factory minion, off | `/model-providers` | as Model providers · two-line rows (1350); minion off | 1350 |
| Config - Factory minion / Model providers · factory minion, on | `/model-providers` | as above; minion on with "Anthropic API · claude-haiku-5-5", reasoning effort `low` saved, effort field focused with its suggestions open. Partial board: main column only | 1350 |
| Config - Factory minion / Model providers · factory minion, invalid effort | `/model-providers` | as above; reasoning effort `very low` saved. Partial board: Factory minion panel only | 1350 |
| Config - Factory minion / Phone · model providers, factory minion | `/model-providers` | as Model providers · factory minion, on, suggestions closed, before saving. Partial board: Factory minion panel only | 390 |
| Tasks - Status / Desktop · rename task, generate title states | `/tasks/<id>` | as Desktop · rename task (DF-12, description set); rename open. States top to bottom: idle, running, minion off (tooltip), empty description (tooltip), call failed, phone 390. Partial board: header only | 1440, 390 |
| Config - Persona page / Persona page · generate description states | `/personas/<id>` | as Persona page · general. States top to bottom: idle, running, minion off (tooltip), empty system prompt (tooltip), call failed, phone 390. Partial board: description field only | 1440, 390 |
| Tasks - Details Sidebar / Desktop · factory minion usage | `/tasks/<id>` | as Desktop · run usage, requests without usage, plus one minion record of job `task-title`: `claude-haiku-5-5`, 300 input, 12 output tokens. Partial board: Runs section only | 1440 |

## Decisions the specs don't carry

- Factory minion panel: `rounded-xl border bg-panel` like the providers table, 12 px below it, padding 20 / 24 px; title 16 px semibold, explanation `text-sm text-muted` (max ~680 px wide). Desktop: one row aligned at the bottom: "Model" select 332 px, "Reasoning effort" input 200 px (mono), secondary "Save" button, then the saved status: reuse the markup of "Model provider saved" on the provider settings page (check icon + text, `text-accent-strong`). The effort hint is a `text-xs text-faint` line under the row; the effort error (`field_error` style, red input border) sits between the row and the hint.
- Reasoning effort suggestions: a `datalist` is enough; the board shows the browser list as a panel menu under the input, the current value highlighted. Suggestions follow the selected model's wire API (Alpine on the select).
- Effort field hidden while "Off" is selected (selecting a model shows it without a reload).
- Phone (below `md`): panel full width with 16 px padding, fields stacked full width with 44 px controls, the effort hint under its input, Save on its own row.
- The "Used by" cell appends " · Factory minion" to the persona list ("Ken · Factory minion"); with no persona it reads "Factory minion" instead of "no persona".

- New icon `Icon::WandSparkles` (`crates/df-web/src/components/icons/wand_sparkles.svg`, Lucide `wand-sparkles`; paths in the PenPot `Icon button` variant `WandSparkles`). The running state uses the existing `Icon::Loader`.
- Disabled 🪄 buttons: some browsers show no `title` on a `disabled` button. Put the tooltip on a wrapping element, or use `aria-disabled="true"` and ignore clicks, so the reason stays readable.
- The 🪄 error texts come from the Alpine call, not from a server render: each needs its own element in the `field_error` style (`text-sm text-failed`, `role="alert"`), next to the server-rendered `field_error` of the rename.
- Title 🪄 button: an `Icon button` (Lucide `wand-sparkles`, `text-muted`) inside the title input at its right end (input right padding 2 px, gap 4 px), 30 px on desktop, 40 px on phone; the title text truncates before it.
- Running: the icon switches to `loader` (spinning); the title input is read-only with `bg-sunk` and a 1 px `border-strong` border instead of the focus ring.
- Disabled (minion off, empty description): icon `text-faint` and 50% opacity; the reason is the button's tooltip (`title`). Empty description: "The task has no description to make a title from."
- Error text under the title input in the `field_error` style (`text-sm text-failed`), aligned with the input.
- Phone (below `md`): the rename form puts key and input on one row and Save / Cancel right-aligned on a second row, so the input keeps the row's width. The board shows only the rename form: the back link, the status badge and the Details button of `head_region` stay as they are.
- Description 🪄 button: the same `Icon button` positioned in the lower right corner inside the description box (4 px from the edges), 30 px on desktop, 40 px on phone; the text wraps before it. Running, disabled and tooltip as for the title button; empty system prompt: "Write a system prompt first: the description is made from it."
- Description error text: under the box on the left (`field_error` style); the character counter stays on the right of the same line.
- "Factory minion" usage: a card after the run cards (same `rounded-lg border p-3` style), the title "Factory minion" (13 px, medium) in place of `#n`, badge and time, then the per-model token table of the run cards and the "requests without usage" line when there are any. It is shown even when the task has no runs yet: `runs_region` (`crates/df-web/src/task_pages/view.rs`) renders the Runs section only for `!runs.is_empty()` today, so the condition becomes "runs or minion records". The card sits below the run cards' `ul`, outside its scroll area, so it stays visible with many runs.
