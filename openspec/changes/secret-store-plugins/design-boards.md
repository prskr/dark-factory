# Design boards: secret-store-plugins

- Status: approved (2026-12-01)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Credentials / Credentials · new, scheme choice | `/credentials/new` | plugin store serving `bao`, no `generatedPrefix`; "New credential reference" clicked, name `openai-team`. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · edit, removed store | `/credentials/<id>/edit` | plugin store serving `bao`; reference `claude-subscription` stored as `azkv://vault/a`; its edit button clicked. Partial board: dialog only | 1440 |

## Decisions the specs don't carry

- Scheme select: a native `select` in the place of the fixed `k8s://` segment (`bg-sunk`, `border-r border-border-strong`, mono `text-muted`). The chevron is the house `ChevronDown` icon, `right-3` from the divider, over an `appearance-none` select (`pr-9`): the browser's native arrow ignores `padding-right` and sat on the divider (changed while testing on the dev instance). Accessible name `aria-label="Scheme"` (the label "Secret reference" points to the input).
- Border of the compound field: `border-failed` only with an error at `secret_ref_rest`; with the note alone it stays `border-border-strong`.
- With only `k8s` served, the fixed segment stays as on "Credentials · new, invalid secret reference" (D7: no one-option select).
- `bao://` preselected through `generatedPrefix` looks like "new, scheme choice" with `bao://` in the select; no own board.
- Removed-store note: `p id="secret_ref_rest-note" class="text-sm text-status-limited-fg"` (light `#9A3412`), the stored reference in `font-mono`, no `role="alert"` (not an error); its id joins the input's `aria-describedby`. `field()` has no note slot: render the note in `secret_reference_field` as part of the control markup, after the compound input; `field_with_markup_hint` (`src/components/forms.rs`) renders control, hint, error, so the note lands between input and hint as on the board. Errors keep their place below the hint (the boards draw the error above the hint; the code order stays, no change to `field()`). The fixed-`k8s://` variant shows the same note under the fixed segment and the k8s-only hint.
- Edit dialog submit button: "Save" (was "Save credential reference"; `config_pages.rs` has it twice, `config_pages/tests/forms.rs` asserts it). The create dialog keeps "Create credential reference" as in the code; the boards' "Create" is an older board label.
- Phone (390 px): the dialog is the existing sheet; the field is unchanged in layout, no own board.
