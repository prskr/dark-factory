# Design

See `proposal.md` for the reason and the scope.

## Context

- **Message box:** `message_box` and `MESSAGE_TEXTAREA_CLASS` in `crates/df-web/src/components/forms.rs`, used by `message_area` in `crates/df-web/src/task_pages/view.rs`. The Alpine scope `{ draft, saved, editing }` is on the element around the queued stack and the form, because the Edit buttons of the stack write into it.
- **Send or Interrupt:** `composer_action` renders both buttons into `#composer-action`, which the stream replaces. CSS alone picks one: `group-has-[textarea:placeholder-shown]`.
- **Dialogs:** `compose_form` in `crates/df-web/src/chat_pages/view.rs` and `composer_form` in `crates/df-web/src/task_pages/composer.rs`. Their text is lost when the dialog closes.
- **Same ID twice:** the new-chat dialog opens over a chat page, and both have a `textarea#message`.
- **Preview:** `Preview::PlainTabs` of `markdown_field` with `crates/df-web/scripts/markdownField.ts`. It renders with `markdown::render` (a newline is a space). A sent message is rendered with `markdown::render_with_hard_breaks` (a newline is a line break). Without a change, the preview would show something else than the sent message.

A prototype with the pinned Alpine 3.17.6 and htmx 4.0.2 and the real stylesheet ran in Chromium. Sections marked **(tried)** were checked with it at 390 x 844 and 1280 x 800.

## Goals / Non-Goals

**Goals:**

- One Rust component and one script own the box. The three callers give only what differs.
- The three open proposals can add their controls without a layout change.

**Non-Goals:**

- Building the attach button, the effort and mode pickers or the slash command list. The component gets no empty parameter for them.
- One submit path for the three forms. Each form keeps its own endpoint and answer.

## Decisions

### D1: Layout and places

```text
      ───── handle (from 768 px) ─────
┌───────────────────────────────────────────┐
│ [header]            Write   Preview    ✕  │  ✕ only in the dialogs, tabs only with text
│ text field or preview                     │
│ below the text                            │
│ [start]              [pickers]   [action] │  toolbar, one row
└───────────────────────────────────────────┘
```

| Place | Now | Later |
|---|---|---|
| above the box | – | list of slash commands, anchored to the top edge of the box |
| header | project of the dialogs: a name for a new chat, a picker for a new task | – |
| below the text | chips of issue and branch, field errors, the "Task options" fields on a phone | thumbnails and their error (`message-images`) |
| start | "Task options" (`+`) of a new task | attach button (`message-images`) |
| pickers | persona picker of the dialogs | effort and mode of the message box (`acp-session-options`) |
| action | Send, Interrupt, Save; Start chat; Create task | – |

`crates/df-web/src/components/composer.rs` has a struct `Composer` with `id`, `name`, `label`, `placeholder`, `rows`, `value`, `autofocus`, and the markup for `header`, `below`, `start`, `pickers` and `action`. The dialogs have nothing outside of the box any more (review comment of Peter Kurfer, 2026-12-29). The message box has no header, so its first row shows only while there are tabs. `message_box` and `MESSAGE_TEXTAREA_CLASS` are deleted. The box is `relative` and does not clip, so that a list can open above it.

The text field of the new-chat dialog gets the ID `new-chat-message` (its form name stays `message`), so that no ID is on the page twice.

### D2: The tabs show only while there is text

An empty box has nothing to preview. Without tabs, the empty message box is 104 px high (today 86 px). With tabs it would be about 148 px on a phone, where the keyboard already takes half of the screen. The box is anchored at the bottom, so the text does not move when the tabs appear above it. The CSS is the same `:placeholder-shown` rule that switches Send and Interrupt.

Alternative: the tabs in the toolbar. Rejected: at 390 px they leave about 110 px for the effort and mode pickers together.

### D3: Widths **(tried)**

At 390 px the toolbar is 340 px wide. Attach and Send take 44 px each and the gaps 16 px. This leaves 236 px for the pickers. "Default (high)" and "Default" need 135 px and 92 px, so they fit without a cut. In a transcript column of 360 px (the minimum of `columnResize`) all controls stay inside the box.

Rule: `start` and `action` never shrink. `pickers` is `min-w-0 flex-1`, and each control in it can shrink and cuts its label. In the first row the tabs (94 px) and the close button (44 px) never shrink. On a phone this leaves 188 px for the project, which cuts its name.

### D4: Height **(tried)**

Three rules, all in CSS (`styles/input.css`):

1. The field is as high as its text: at least 1 row (message box) or 5 rows (dialogs), at most 40 % of the viewport, 30 % below 768 px. With 30 %, the full box is 361 px high at 390 x 844, which leaves room for the keyboard.
2. A chosen height is a **minimum**. It can only make the field higher, so growth keeps working.
3. The chosen height is at most 60 % of the viewport. With a chosen height above 40 %, that height is also the maximum.

The preview panel follows the same rules and scrolls inside. The script sets one variable, `--composer-h`. Below 768 px the stylesheet ignores it. A smaller window needs no script, because the limits are CSS.

A height that the text needs anyway is not stored: dragging down to the text goes back to automatic. So there is no state in which the handle does nothing for a reason that the board member cannot see.

Alternative: a chosen height is fixed until reset. Rejected: one drag would turn off growth in all tasks.

**Handle.** It follows `columnResize.ts`: `role="separator"` (`aria-orientation="horizontal"`), pointer capture, steps of 24 px and 96 px, Home, End, double click. A dialog is centered, so its top edge moves only half as far as the height changes. The script therefore does not add the pointer's distance. It measures the gap between the edge and the pointer and repeats until the gap is below 1 px (at most 6 times). This works for the message box and for the dialogs.

**Storage.** `localStorage`, keys `df.composer.height.message`, `.new-chat` and `.new-task`. One common height would make a dialog of five rows as high as a message box that was dragged for a long message.

**Browsers without `field-sizing`** get the growth from `fit()` of `markdownField.ts`, as today. `max-height` of the stylesheet limits it.

The highlighting editor (D5a) follows the same rules: the CSS sets them on `.cm-editor`, and `.cm-scroller` scrolls.

### D5: Preview **(tried, except the server part)**

The box uses the component `markdownField` with a new option `composer: true`: the tabs of the plain tabs layout, together with the highlighting editor (D5a). Requests, errors, retry and diagrams work as in question cards. `markdown_field` and the composer share the Rust functions for the tabs and for the preview panel. New:

- The option also sends the field `hard_breaks=true` to `POST /markdown/preview`, which then renders with `render_with_hard_breaks`. The first message of a task is its description, so this is right for all three boxes.
- The text field is hidden, not removed. `:placeholder-shown` also matches in a hidden textarea, so Send and Interrupt stay correct when the stream replaces `#composer-action`, and `hx-include="#message"` still sends the text.
- Ctrl/Cmd+Enter moves from the textarea to the form of the message box, as in the dialogs. In "Preview" the focus is on a tab, not in the textarea.
- The box goes back to "Write" when the text becomes empty (sent) and when `editing` changes. Without the first rule, the box would stay on an empty preview without tabs.

### D5a: Highlighting while typing **(tried with the real editor bundle)**

From 768 px the composer uses the CodeMirror editor of the Markdown fields. The first version of this proposal kept the plain textarea, because image paste, the slash command list and the Send/Interrupt switch were said to need it. Peter Kurfer questioned that in the review, and the test shows that it is not true. The editor hides the textarea but keeps its value up to date, so:

| Need | Result with the editor |
|---|---|
| Send or Interrupt | works: the CSS rule reads the hidden textarea |
| Image paste | works: the `paste` event reaches the box. A handler belongs on the box, not on the textarea |
| Keys of the slash command list | work: a `keydown` listener on the box in the capture phase gets the arrow keys, Enter, Tab and Escape before the editor |
| Clearing and loading a text (sent, draft, edit) | works with the event `df-editor-sync`, which the editor already listens to |

What the editor needs for the composer, as an option `composer` of `attach` in `crates/df-web/editor/markdown-editor.ts`:

- **Look:** no border, no focus ring, the padding, font and size of the text field (Inter, 16 px). Only code is monospace. So the text does not move when the editor replaces the textarea.
- **Ctrl/Cmd+Enter:** the default keys of the editor add an empty line before the form sends. The option leaves this key out.
- **Placeholder** (`placeholder` of `@codemirror/view`, already a dependency) and **spell checking** (the editor turns it off by default).
- **Focus:** today `mount` hides the focused textarea and the focus is lost. It must move the focus and the cursor to the editor. A dialog opens with the focus in the field, and the bundle loads after that.

Cost: a page with a composer loads the bundle once (243 KiB with gzip, then from the browser cache). Attaching took about 25 ms. Phones never load it.

The switch "Highlighting" of a Markdown field (`df.editor.plain`) also counts for the composer, so there is a way back to the plain field without a new control. Every rule of the composer must therefore work with both fields. Phones use the plain one anyway.

### D6: Scripts and scopes

- `scripts/composer.ts` is the new component `composer({ draft, height })`: `draft`, `saved`, `editing`, the stored draft and the height. Its element is `message_area` for the message box, because the stack needs the scope, and the box itself in the dialogs, because the form of a new task already has the scope `newTask`. In a dialog the component listens on the form around it for the end of the request (D7).
- `markdownField` is a nested scope on the box. The box calls its `select()` and `fit()` from short `$watch` expressions on `draft` and `editing`. When `draft` changes, `composer` fires `df-editor-sync` on the textarea.
- **An `x-ref` inside the box is not visible outside of it (tried):** Alpine registers it at the nearest scope. Today the Edit button of the stack uses `$refs.message` and the shortcut uses `$refs.save`; both would find nothing. The component `composer` therefore keeps its textarea and has a method `edit(id, text)` for the stack, which also moves the focus. The shortcut finds the Save button as it finds Send today, by a selector.
- Today's `scripts/composer.ts` (linked issue, branch, last project and persona) becomes `scripts/newTask.ts` with the component `newTask`. The storage key `df.composer` stays.

### D7: Drafts **(tried: reload, sent, reload during an edit)**

| Question | Decision |
|---|---|
| Where | `sessionStorage`: it survives a reload and belongs to one tab |
| Keys | `df.draft.<KEY>` for a task or chat (`df.draft.DF-12`), `df.draft.new-chat`, `df.draft.new-task` |
| Written | on every change of `draft`; an empty text removes the key |
| Removed | sent: `message-queued` clears the message box; in the dialogs, `htmx:after:request` with a status below 300 clears the field. htmx fires it before it follows `HX-Redirect` |
| Server text | a text in the textarea of a 422 answer wins. `init()` stores it, because `$watch` does not run for the first value |
| Editing | the stored draft is `saved` while `editing` is set; `message-saved` sets `draft = saved` |
| Storage blocked or full | `try/catch` around the access to `sessionStorage` itself, which already throws; the draft lives as long as the page, as today |

The draft of the new-chat dialog has one key for all projects: a board member who opened the dialog in the wrong project finds the text again in the right one. Only the text is a draft. Project, persona, issue and branch are not. A tab that the browser duplicates starts with a copy of the drafts; from then on the two are separate.

Alternative: `localStorage`. Drafts would last after the browser is closed, but two tabs with the same task would overwrite each other, and drafts of deleted tasks would need a cleanup. The agreed goal is the reload.

### D8: Persona picker **(tried: today's keys and the new ones)**

`crates/df-web/src/components/persona_picker.rs`, moved from `chat_pages/view.rs`: a button and a list of radio buttons named `persona`, without the description. Four differences from today:

- **Look.** Each entry has the avatar (`persona_avatar`) and, when chosen, a check mark instead of the visible radio button. The older boards already draw it like this.

- **Keyboard.** Today the first arrow key closes the list and the focus is lost, and Escape closes the whole dialog, because the key press is not cancelled. New: opening moves the focus to the chosen radio button, arrow keys keep the list open, Enter and Escape close it, are cancelled and give the focus back. A click on an entry closes the list. This state needs methods, so it is a component `scripts/personaPicker.ts`.
- **Position.** At 390 px a list that is anchored to the button ends 1 px from the screen edge. It is anchored to the toolbar instead, at most 22 rem wide.
- **Remembering.** `newTask.ts` reads and sets the radio button instead of `<select>` options. A `data-explicit` on the `fieldset` keeps the rule "Explicit choice wins". Choosing by script must update the name on the button.

`Choices::personas` of `crates/df-web/src/task_pages/composer.rs` holds `PersonaRecord`s instead of `(id, name)` pairs. The persona select of routines stays a select.

### D9: PenPot

PenPot is the master of the UI design, so it changes first (task 1.2). The boards are on the new page "Tasks - Composer"; `design-boards.md` lists them with the sizes. One board shows the message box at 390 px with the controls of the three proposals, to check the room.

The boards of today's boxes on "Chat - New chat", "Tasks - Queue", "Tasks - Filter and new task" and "Tasks - Phone" change only when the change is built (task 7.4). Until then they show what the web UI has.

## Text changes in the open proposals

To be made on their branches after this change is approved. This change does not touch them.

All three: name `shared-composer` as the base in `proposal.md`, and use `crates/df-web/src/components/composer.rs` where they name `chat_pages/view.rs`, `task_pages/view.rs` or `composer_action` as the place of a control.

**`chat-slash-commands` (PR #600)**

- `design.md`, "Behavior": the list is anchored to the top edge of the composer box. Choosing a command writes the Alpine value `draft`, not the textarea, so that the stored draft follows.
- `design.md`, "Behavior": Escape must be cancelled (`preventDefault`), or it closes the new-chat dialog. The list closes when "Preview" opens.
- `design.md`, "Behavior": from 768 px the field is the highlighting editor (D5a above). The keys of the list need a listener on the box in the capture phase. The text before the cursor comes from the editor, so `Attached` needs a method for the cursor position.
- `design.md`: the composer is shared with tasks, but the list is for chats only. Say how it is switched on.
- `tasks.md` 4.2: the persona change comes from the radio buttons `persona` of the shared picker. 4.3: compare with `components/persona_picker.rs`.

**`acp-session-options` (PR #601)**

- `design.md` D8 and `tasks.md` 6.2: the pickers go into the place `pickers`, not into `composer_action`. That region is replaced by the stream and holds Send and Interrupt.
- `design.md` D8: the pickers can shrink and cut their labels (D3 above), and they are hidden while a queued message is edited, because "Save" is wider than Send.
- `tasks.md` 6.3: check 390 px and a transcript column of 360 px.

**`message-images` (PR #637)**

- `design.md` D7 and `tasks.md` 6.1: the attach button goes into `start`, thumbnails and their error into `below`. The box is the drop target, in "Preview" too. The `paste` handler also belongs on the box, because from 768 px the textarea is hidden behind the highlighting editor.
- `design.md` D7: **a message with only an image has no text, so the box would show Interrupt instead of Send while a turn runs.** The rule of `composer_action` must also look at pending images.
- `design.md` D7: images are not part of the draft. After a reload the text is back and the images are not. Say so in the spec and in the docs.
- `specs/task-ui/spec.md`, "Message input", and `specs/chat-ui/spec.md`, "New chat dialog": both are MODIFIED here too. Start from the new texts. "listing every persona with harness, model and description" is gone.

## Risks / Trade-offs

- [A second person who logs in in the same tab sees the draft of a dialog] → Accepted. The draft of a task shows only on the page of that task, which needs access. Closing the tab removes all drafts.
- [The box gets 18 px higher when it is empty] → The text has the full width, which today it shares with the button. From two lines on, the text field is as high as needed.
- [A nested Alpine scope is easy to break] → The e2e tests of "Send from the preview" cover each connection between the two scopes.
- [`#message`, `#description` and the persona select are used by many e2e tests, and from 768 px the editor hides the textareas] → The tests write through helpers in `crates/df-e2e/src/browser.rs`. They get one helper that finds the visible field of a composer; `crates/df-e2e/tests/ui.rs` and `crates/df-e2e/tests/composer.rs` use it, too.
- [Two kinds of text field: the editor and the plain one] → Both exist already in the Markdown fields. The e2e tests for sending, drafts and Interrupt run at desktop width and at 390 px.
- [Firefox and Safari were not tried] → The growth without `field-sizing` has an e2e test that turns the property off (task 4.1). Task 7.2 checks the page in Firefox by hand.

## Migration Plan

One release, no data. `df.composer` keeps its format, so the remembered project and persona stay. Rollback: revert; the new storage keys are then ignored.
