# Design

## Context

Motivation: see `proposal.md`. How it works today (checked on `main`, dfaedb92):

- `df-web/src/markdown.rs` writes each code block as `<pre class="hl-code"><code>`. A Mermaid block is the same `<pre>` with `x-data="mermaidDiagram"`; the script hides it and draws the diagram into a sibling after it.
- A page holds a finished message only as HTML. A streaming message is plain text; the live update that ends it replaces it with the rendered Markdown (htmx morph).
- `df_db::task_views::transcript_item` reads one item and filters by task. The endpoint for tool call content uses it, with `content_task_by_key` for access. The merged change that reads the transcript without tool call content did not alter this function, and messages keep their content everywhere, so this design fits it.
- The view of a text artifact already holds the whole text: a Markdown artifact as Preview and as Source (hidden), any other text as one block.
- `copy-values.ts` and `secret-field.ts` each call `navigator.clipboard.writeText`. `secretField` does it after an awaited `fetch`.
- The toast region of the layout is a live region and moves into an open modal dialog (`htmxErrors.ts`).

## Goals / Non-Goals

**Goals:** one press copies a code block, a message, an artifact or a block of an opened tool call. The transcript stays as fast and nearly as small as today.

**Non-Goals:** everything in `proposal.md`, "Out of Scope".

## Decisions

### D1: The server writes a small button, one script does the work

```html
<button type="button" data-copy="code" aria-label="Copy code"></button><pre class="hl-code">…
<button type="button" data-copy="message" data-copy-url="/tasks/DF-31/transcript/42/raw" aria-label="Copy message"></button>
```

- The button has no classes and no icon markup. `styles/input.css` draws the icon (Lucide `copy` and `check`) as a CSS mask, so the icon is sent once and not with each button.
- `scripts/copyButtons.ts` is a plain script with one `click` listener on `document`. It needs no setup for each button, so buttons that arrive later work at once.
- The button is part of the server's HTML, so an htmx morph keeps it, its focus and its place. If the morph comes within the 2 seconds of the check mark, the check mark ends early. Accepted.

*Alternative:* the script adds the buttons. Rejected: it saves 71 bytes for each block, but needs an observer for every live update, and each morph removes what the server did not send.

### D2: What each button copies

| `data-copy` | Source | Request |
|---|---|---|
| `code` | text of the `<pre>` that follows, without the final line break | no |
| `message` | `data-copy-url` | yes |
| `text` (artifact) | the element `[data-copy-source]` in the same artifact view | no |
| `image` (artifact) | `data-copy-url`, the existing `/raw` endpoint of images | yes |

- The final line break is removed because a terminal can run a pasted command at once when it ends with one.
- The text of a hidden `<pre>` is still readable, so a drawn Mermaid diagram copies its source.
- Text artifacts need no endpoint: the whole text is on the page. "Image endpoint" of `artifact-ui` stays as it is, and no agent text is served from a new artifact address. Windows line ends in an artifact arrive as plain line ends, because the browser converts them when it reads the HTML. Accepted.
- `df-web/src/markdown.rs` writes the button for every code block and Mermaid block, so request cards, the Markdown preview, thoughts and tool output have it too. `df-web/src/transcript/tool.rs` adds it to the blocks that do not come from Markdown (shell line, input, result, running output). Diffs have none.

### D3: The endpoint for the text of one message

`GET /tasks/{key}/transcript/{item}/raw` and the same under `/chats/`, one handler in the new file `df-web/src/task_pages/message_text.rs`.

- Access and errors are those of the tool call content: `content_task_by_key` (404 for the wrong section, 410 for a deleted task or chat), then `transcript_item`. An archived chat is served.
- The text comes from the functions that also fill the message (`blocks_text`, and `block_parts` without hidden blocks), so the copy and the page cannot differ. Hidden blocks are never served, also with `web.showHiddenBlocks`.
- The text is untrusted. The answer is `text/plain; charset=utf-8` with `nosniff`, so a browser never renders it as HTML, and `no-store`.
- `render_item` gets the path of the task or chat for every item, not only inside `Panel::Load`: the update that ends a streaming message also needs the address.

*Alternative:* put the Markdown into the page (attribute or `<template>`). Rejected: every message would be sent twice.

*Alternative:* turn the HTML back into Markdown in the browser. Rejected: it does not give the original text and needs a library.

### D4: No button while a message streams

The text is not complete, and the page shows it as plain text. The live update that ends the message brings the button together with the Markdown. An interrupted message is finished, so it has the button. A truncated message copies the stored text, which is what the page shows.

### D5: The clipboard gets a promise

`copyButtons.ts` puts one object on `window`, because the scripts have no imports: `dfClipboard.writeText(text | Promise<text>)` and `dfClipboard.writePng(Promise<Blob>)`. Both call `navigator.clipboard.write` inside the click, with a `ClipboardItem` that holds the promise. `copyValues` and `secretField` call `writeText` too; their markup and messages stay.

- **Why:** Safari refuses a write that comes after an awaited `fetch`; [web.dev](https://web.dev/articles/async-clipboard) names the promise as the solution. Chromium refuses it too when the answer is slow (see the table).
- **Always a promise of a `Blob`, never of a string:** Chromium accepts strings only from version 133. With blobs, the documented minimum is Chromium 98, Firefox 127 and Safari 13.1 ([MDN browser-compat-data](https://github.com/mdn/browser-compat-data/blob/main/api/ClipboardItem.json), read on 2026-12-29). MDN also says that Firefox and Safari write only shortly after a user action and have no permission that lifts this ([Clipboard API](https://developer.mozilla.org/en-US/docs/Web/API/Clipboard_API)).
- **Requests:** `fetch` with `redirect: 'error'` and a check of `response.ok`. Without this, an ended session would copy the sign-in page.
- **Images:** the clipboard takes `image/png` reliably. A PNG is passed on as it is. JPEG, WebP and GIF are drawn on a canvas and written as PNG. An animated GIF becomes its first frame. *Alternative:* no button for these types. Rejected: agents choose the format, and the reader wants the picture.

Tested on 2026-12-29 with a prototype (the page styles of this repository, htmx 4.0.2, Chromium 160, no clipboard permission granted):

| Check | Result |
|---|---|
| Code block, Mermaid source, message after a request | copied |
| Answer after 7 s, with the promise | copied |
| Answer after 7 s, `writeText` after `await` (as `secretField` does today) | `NotAllowedError` |
| 410 answer, redirect to the sign-in page | error, the clipboard keeps its content |
| PNG, JPEG, WebP, GIF | `image/png` with the same width and height |
| Morph of a finished message; morph from streaming to finished | same button and focus; buttons appear |
| **Safari (macOS, iOS) and Firefox** | **not tested (unverified)**; supported according to MDN; task 5.1 |

### D6: Place, visibility and feedback

- **Message:** a 16 px icon in the line below the bubble, after the time for an agent and before the name for a board member, so the text stays aligned with the bubble. An invisible area around it makes the target 44 x 44 px without a higher line.
- **Code:** a 28 px button with a panel background in the top right corner, with the same 44 px target. It is positioned absolutely before the `<pre>`, so it does not scroll with the code and moves nothing: the prototype measured a shift of 0 px with and without the button. The `<pre>` gets space at its right end, so the end of a long line can be scrolled out from under the button.
- **Artifact:** a normal icon button (`ICON_BUTTON_CLASS`) in the header, always visible.
- **Hover:** `@media (hover: hover)` hides the first two until the pointer is over the block or message, or the button has the focus. A touch screen has no hover, so there they always show. This follows "no hover-only interactions".
- **Success:** `data-copied` on the button switches the icon to a check mark for 2 seconds. The script also adds the word "Copied" as visually hidden text to the toast region and removes it again. The region is already a live region and is reachable inside a modal dialog.
- **Failure:** a toast "Could not copy" from a second `<template>` of the layout, like the one for a lost connection.
- **No secure clipboard:** the script sets `data-can-copy` on `<html>` when the clipboard API exists. A rule outside the CSS layers hides every `[data-copy]` without it; it must win over the `inline-flex` utility of the artifact button.

### D7: Cost

| | Bytes |
|---|---|
| Button of a message | 128 |
| Button of a code block | 71 |
| 35 messages and 35 code blocks (as many messages as `DF-101` has) | 6,965; 315 with gzip |
| 1,000 messages and 1,000 code blocks | 199,000; 5,993 with gzip |
| Tool call that was not opened | 0 |
| Stylesheet, once | 2,100; 517 with gzip |

The two transcripts are generated pages, measured with and without the buttons. For comparison: the messages of `DF-101` hold 54 kB of source text (change `lazy-tool-call-content`, D6), which a copy in the page would add.

`app.css` has 65,317 bytes and a budget of 65,500 (`df-web/src/assets.rs`). With the prototype's rules it has 67,417, so the budget goes to 68,000. The rules are already in `@layer components` and shared by all buttons; the two icons are about a third of them.

### D8: Browser tests use a fake clipboard

The e2e suite opens the web UI over plain HTTP on a cluster address, where browsers offer no clipboard. The tests of this change install a fake with `add_init_script` (secure context, `ClipboardItem`, `navigator.clipboard.write` that waits for the promise and records the result). The prototype confirmed that this works on a plain HTTP page. The real clipboard is checked by hand (task 5.1).

## Risks / Trade-offs

- [Safari or Firefox behaves differently from the documentation] → Task 5.1 checks both before the change is archived. A failure shows the toast; nothing else breaks.
- [Many visible buttons on a phone] → Small, in the muted colour, one for each block or message. Accepted, because a phone has no hover.
- [Screen readers read "Copy message" when a new message arrives in the transcript] → Accepted: two words after the message.
- [The button covers part of a long first line on a phone] → The block scrolls, and the space at its end keeps the line readable.
