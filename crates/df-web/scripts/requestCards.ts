// Alpine component of the sink of live request card updates (`x-data="requestCards"` on the
// hidden `#request-updates` of the inbox, task and chat pages; `requests.rs`, `sse.rs`).
//
// The server appends each live card as
// `<template data-request-card data-before="<anchor id or empty>" data-into="<list selector>">`
// and each removal as `<template data-request-delete="<card id>">`. This component takes every
// template that arrives:
// - no card with that id on the page: the card goes before the anchor, else at the end of the list;
// - a card with that id: it is replaced; when both the old and the new card are pending and their
//   forms carry the same `data-question` (a question) or `data-approval` (an approval, for
//   example after its hold deadline changed), the old `<form>` moves into the new card first, so
//   checked options, typed text, the open tab and focus stay;
// - a delete template removes the card while it is pending: a card decided on this page shows its
//   decision (the answer of its own POST) until the page is reloaded;
// - a keep template (`data-request-keep="<card ids>"`, the first send of a connection) removes
//   every card of the list it does not name: those were decided while the page was offline.
//
// A removal (a delete, or a keep that does not name the card) never takes a card whose own
// decision POST is still in flight: the stream can overtake the response of the POST that
// decided the card, and htmx drops a response whose target left the page. The removal waits for
// `htmx:finally:request` and then takes the card only while it is still pending: the response
// either replaced it with its decision (a decided card keeps showing it, as a delete alone
// would), or never arrived — the request is decided on the server, the removal says so, so no
// answerable card stays behind and the error toast says what happened.
// Without this script the sink stays hidden and live card updates do nothing until a reload.

// The cards a request of this page is in flight for (htmx swaps the response into the card,
// `ctx.target`), and the removals that wait for such a request to settle.
const inFlight = new Map<string, number>();
const removalWaiting = new Set<string>();

// The card a htmx request swaps its response into, if the target is one (`data-state` marks a
// card). htmx 4 fires `htmx:before:request` when a request starts and `htmx:finally:request`
// when it settles, on success and on error alike; both carry `{ ctx }` in the detail.
function requestedCard(event: Event): HTMLElement | null {
  const ctx = (event as CustomEvent<{ ctx?: { target?: unknown } }>).detail?.ctx;
  const target = ctx?.target;
  return target instanceof HTMLElement && target.dataset.state !== undefined ? target : null;
}

document.addEventListener('htmx:before:request', (event) => {
  const card = requestedCard(event);
  if (card) inFlight.set(card.id, (inFlight.get(card.id) ?? 0) + 1);
});

document.addEventListener('htmx:finally:request', (event) => {
  const card = requestedCard(event);
  // A request that never started (a declined confirm) settles without having counted.
  const count = card ? inFlight.get(card.id) : undefined;
  if (!card || count === undefined) return;
  if (count > 1) {
    inFlight.set(card.id, count - 1);
    return;
  }
  inFlight.delete(card.id);
  if (!removalWaiting.delete(card.id)) return;
  // The removal that waited is due: the card leaves unless the response replaced it with its
  // decision.
  const current = document.getElementById(card.id);
  if (current?.dataset.state === 'pending') current.remove();
});

document.addEventListener('alpine:init', () => {
  // A question form, or the form of a pending approval (comment and scope).
  const FORM = 'form[data-question], form[data-approval]';
  const formKey = (form: HTMLElement): string | undefined => form.dataset.question ?? form.dataset.approval;

  // The old form of an unchanged pending question or approval replaces the new card's form.
  // Returns a function that gives the focus back to the field that had it, once the card is on
  // the page.
  function keepForm(old: HTMLElement, card: HTMLElement): () => void {
    const none = (): void => {};
    if (old.dataset.state !== 'pending' || card.dataset.state !== 'pending') return none;
    const oldForm = old.querySelector<HTMLElement>(FORM);
    const newForm = card.querySelector<HTMLElement>(FORM);
    if (!oldForm || !newForm || formKey(oldForm) !== formKey(newForm)) return none;
    // Moving the form out of the page drops its focus.
    const focused = document.activeElement;
    const field = focused instanceof HTMLElement && oldForm.contains(focused) ? focused : null;
    const text = field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement ? field : null;
    const [start, end] = [text?.selectionStart ?? null, text?.selectionEnd ?? null];
    newForm.replaceWith(oldForm);
    return () => {
      field?.focus();
      if (text && start !== null && end !== null) text.setSelectionRange(start, end);
    };
  }

  // Removes every card of the list that the server no longer names.
  function keepOnly(template: HTMLTemplateElement, ids: string): void {
    const keep = new Set(ids.split(' '));
    const list = document.querySelector(template.dataset.into ?? '#request-list');
    for (const card of list?.querySelectorAll<HTMLElement>(':scope > [data-state]') ?? []) {
      if (keep.has(card.id)) continue;
      // Like a delete: a card whose own request is in flight stays until that request settles.
      if (inFlight.has(card.id)) removalWaiting.add(card.id);
      else card.remove();
    }
  }

  function apply(template: HTMLTemplateElement): void {
    const removed = template.dataset.requestDelete;
    if (removed !== undefined) {
      const card = document.getElementById(removed);
      // A card this page decided already shows the answer from its own POST: it stays.
      if (card?.dataset.state === 'pending') {
        // The stream overtook the POST that decides this card: the removal waits for it, so the
        // response still finds its target.
        if (inFlight.has(removed)) removalWaiting.add(removed);
        else card.remove();
      }
      return;
    }
    const kept = template.dataset.requestKeep;
    if (kept !== undefined) {
      keepOnly(template, kept);
      return;
    }
    const card = template.content.firstElementChild as HTMLElement | null;
    if (!card) return;
    const old = document.getElementById(card.id);
    if (old) {
      const refocus = keepForm(old, card);
      old.replaceWith(card);
      refocus();
      // htmx does not see nodes the script inserts: without this the form would not post by htmx.
      htmx.process(card);
      return;
    }
    const anchor = template.dataset.before ? document.getElementById(template.dataset.before) : null;
    if (anchor) anchor.before(card);
    else document.querySelector(template.dataset.into ?? '#transcript')?.append(card);
    htmx.process(card);
    // The first card of an empty inbox replaces the empty state.
    document.querySelector('#request-list [data-empty-state]')?.remove();
  }

  Alpine.data('requestCards', () => ({
    observer: null as MutationObserver | null,

    init(): void {
      this.drain();
      this.observer = new MutationObserver(() => this.drain());
      this.observer.observe(this.$el, { childList: true });
    },

    destroy(): void {
      this.observer?.disconnect();
    },

    // Applies and removes every template in the sink.
    drain(): void {
      for (const template of this.$el.querySelectorAll<HTMLTemplateElement>('template')) {
        apply(template);
        template.remove();
      }
    },
  }));
});
