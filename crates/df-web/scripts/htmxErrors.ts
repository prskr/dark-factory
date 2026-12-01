// Shows the "could not reach the server" toast when a request got no answer.
//
// Plain script (not an Alpine component), like `sse-cleanup.ts`. htmx fires `htmx:error` with
// `{ ctx, error }` when a request throws: a failed fetch, a timeout, and also an exception while
// swapping. `ctx.response` is set once `fetch` returned, so a missing response means that no
// answer arrived. An error without `ctx` is a script error. Streams that drop fire
// `htmx:sse:error` and reconnect, so they show nothing.
//
// The layout renders the toast region and the toast in a template and names both by selector in
// `data-toasts` and `data-network-error` of the body, so no element ID is written here.
document.addEventListener('htmx:error', (event) => {
  const { ctx } = (event as CustomEvent<{ ctx?: { response?: Response } }>).detail
  if (!ctx || ctx.response) return
  const region = selectorElement('data-toasts')
  const template = selectorElement('data-network-error')
  if (!region || !(template instanceof HTMLTemplateElement)) return
  region.replaceChildren(template.content.cloneNode(true))
})

// A modal `<dialog>` is in the top layer and makes the rest of the page inert, so a toast in the
// region below it would be neither seen nor announced. While a modal dialog is open, the region
// moves into the topmost one (the last in the document; shortcut: two modal dialogs open at once
// are not a case of this UI, so the order in which they were opened is not tracked), and goes
// back to its place when none is open. The region stays the one live region: its ID and the
// `data-toasts` selector do not change. The `open` attribute is what changes when a dialog opens
// or closes (`showModal()`, `close()`, Escape).
let home: { parent: Node; next: Node | null } | null = null

function placeToasts(): void {
  const region = selectorElement('data-toasts')
  if (!region) return
  const modals = document.querySelectorAll('dialog:modal')
  const top = modals.item(modals.length - 1)
  if (top) {
    if (region.parentNode === top) return
    home ??= region.parentNode ? { parent: region.parentNode, next: region.nextSibling } : null
    top.appendChild(region)
  } else if (home && region.parentNode !== home.parent) {
    home.parent.insertBefore(region, home.next?.parentNode === home.parent ? home.next : null)
  }
}

new MutationObserver(placeToasts).observe(document.documentElement, {
  subtree: true,
  attributes: true,
  attributeFilter: ['open'],
})
// A dialog that removes itself on `close` must not take the region with it: `close` does not
// bubble, so listen in the capture phase, before the dialog's own handler runs.
document.addEventListener('close', placeToasts, true)

function selectorElement(attribute: string): Element | null {
  const selector = document.body.getAttribute(attribute)
  return selector ? document.querySelector(selector) : null
}
