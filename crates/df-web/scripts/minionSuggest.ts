// Alpine component of the 🪄 buttons (`x-data="minionSuggest({…})"`, see `minion_pages.rs`): one
// call of the factory minion that writes a suggestion into a field of the form. Nothing is stored;
// the board member saves the form it landed in.
//
// Config: `url` (the endpoint), `field` (name of the field that gets the answer), `send` (names of
// form fields posted with the call), `error` (the generic text of the field, shown first when the
// call fails; a hint of the answer follows), `reason` (why the button is disabled from the start:
// the minion is off or the task has no description; empty if none), `emptyField` and `emptyReason`
// (the button is disabled while that field of the form is empty).
//
// State: `running` (the call runs: the button shows a spinner and is disabled, the field is
// read-only), `error` (shown under the field), `editing` (only for the inline rename that carries
// the component).
//
// Classic scripts share one global scope: the names differ from the ones of the other components.
interface MinionSuggestConfig {
  url: string;
  field: string;
  send: string[];
  error: string;
  reason: string;
  emptyField: string;
  emptyReason: string;
  /** Values posted with the call that are not form fields (the persona ID). */
  extra: Record<string, string>;
}

type TextField = HTMLInputElement | HTMLTextAreaElement;

document.addEventListener('alpine:init', () => {
  Alpine.data('minionSuggest', (config: MinionSuggestConfig) => ({
    running: false,
    error: '',
    // The inline rename (task title, chat topic) that carries the component is open.
    editing: false,
    // Counts the events that may have changed the form, so that `reason()` is evaluated again.
    tick: 0,

    /** The form of the field: around the component, or the one inside it (the inline rename). */
    form(): HTMLFormElement | null {
      return this.$el.closest('form') ?? this.$el.querySelector('form');
    },

    textField(name: string): TextField | null {
      const field = this.form()?.elements.namedItem(name);
      return field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement ? field : null;
    },

    /** Why the button is disabled; empty when it is not. */
    reason(): string {
      void this.tick;
      if (config.reason !== '') {
        return config.reason;
      }
      const empty = config.emptyField === '' ? null : this.textField(config.emptyField);
      return empty !== null && empty.value.trim() === '' ? config.emptyReason : '';
    },

    async generate(): Promise<void> {
      const target = this.textField(config.field);
      if (this.running || target === null || this.reason() !== '') {
        return;
      }
      const body = new URLSearchParams(config.extra);
      for (const name of config.send) {
        body.set(name, this.textField(name)?.value ?? '');
      }
      this.running = true;
      this.error = '';
      target.readOnly = true;
      try {
        const response = await fetch(config.url, {
          method: 'POST',
          headers: { 'HX-Request': 'true', 'Content-Type': 'application/x-www-form-urlencoded' },
          body,
        });
        const text = await response.text();
        if (!response.ok) {
          // Only the handlers' plain text is an error text; an error page is not.
          const plain = response.headers.get('content-type')?.startsWith('text/plain') === true;
          // A failed call answers 502 with a marker header and only a hint for the field's own
          // error; a 502 without the marker (a proxy) is the field's error alone. The other
          // statuses (off, nothing to make it from) answer the whole text.
          if (response.status === 502) {
            const marked = response.headers.has('x-factory-minion-call-failed');
            this.error = config.error + (marked && plain ? text : '');
          } else {
            this.error = plain && text.trim() !== '' ? text : config.error;
          }
          return;
        }
        target.value = text;
        target.dispatchEvent(new Event('input', { bubbles: true }));
      } catch {
        this.error = config.error;
      } finally {
        this.running = false;
        target.readOnly = false;
      }
    },
  }));
});
