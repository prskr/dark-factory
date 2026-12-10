// Alpine component of the Files tab of the skill page (`x-data='skillFiles({…})'`, see `files_tab`
// in `config_pages/skill_files.rs`).
//
// The server renders a row per supporting file: its list button (`[data-file-button]`) and its
// editor (`[data-file-row]`), both named by the number of the file; the form fields are
// `file_path_<n>`, `file_content_<n>` and `file_executable_<n>`. The component only shows one row
// at a time (`selected`), adds a row from the two `<template>`s (`__N__` stands for the number),
// removes a row and keeps the rest of the row in step with its path: the list label, the
// "Executable" checkbox, the hint under the content and the content field. A row holds a Markdown
// field and a code field for the content (`[data-markdown-field]`, `[data-code-field-box]`); the
// one that fits the extension shows, and the code field is the one that is submitted, so the text
// of the Markdown field is copied into it on every input and the other way when the path changes.
// The server numbers and validates the files again on save.
//
// Config (from the server, one list of extensions for everything): `selected`, `next`,
// `notExecutable` (extensions without the checkbox), `markdown` (extensions of the Markdown field)
// and `languages` (extension to language name of the code editor).
//
// Highlighting: a visible code field gets the highlighting editor of `/assets/editor.js` with the
// language of the extension when the bundle is embedded and the window is at least 768 px wide;
// without it the textarea stays.
interface SkillFilesConfig {
  /** The number of the file shown first; `null` when there is none. */
  selected: string | null;
  /** The number the next added file gets. */
  next: number;
  notExecutable: string[];
  markdown: string[];
  languages: Record<string, string>;
}

(() => {
  const DESKTOP = '(min-width: 768px)';

  const extensionOf = (path: string): string => {
    const name = path.split('/').pop() ?? '';
    return name.includes('.') ? (name.split('.').pop() ?? '').toLowerCase() : '';
  };

  // The same text as `size_label` of the server.
  const sizeLabel = (bytes: number): string => {
    if (bytes < 1024) return `${bytes} B`;
    const tenths = Math.floor((bytes * 10) / 1024);
    return `${Math.floor(tenths / 10)}.${tenths % 10} KiB`;
  };

  document.addEventListener('alpine:init', () => {
    Alpine.data('skillFiles', (config: SkillFilesConfig) => ({
      selected: config.selected as string | null,
      next: config.next,
      editors: new Map<string, { destroy(): void }>(),

      init(): void {
        for (const row of this.root().querySelectorAll<HTMLElement>('[data-file-row]')) {
          this.sync(row.dataset.fileRow ?? '');
        }
        if (this.selected !== null) void this.highlight(this.selected);
      },

      // `$el` is the element an event handler runs on, so the component's root is looked up.
      root(): HTMLElement {
        return this.$el.closest<HTMLElement>('[data-skill-files]') ?? this.$el;
      },

      row(index: string): HTMLElement | null {
        return this.root().querySelector<HTMLElement>(`[data-file-row="${index}"]`);
      },

      button(index: string): HTMLElement | null {
        return this.root().querySelector<HTMLElement>(`[data-file-button="${index}"]`);
      },

      pathOf(index: string): string {
        return this.row(index)?.querySelector<HTMLInputElement>('input[type="text"]')?.value ?? '';
      },

      codeField(index: string): HTMLTextAreaElement | null {
        return this.row(index)?.querySelector<HTMLTextAreaElement>('textarea[data-code-field]') ?? null;
      },

      markdownTextarea(index: string): HTMLTextAreaElement | null {
        return this.row(index)?.querySelector<HTMLTextAreaElement>('[data-markdown-field] textarea') ?? null;
      },

      select(index: string): void {
        this.selected = index;
        void this.highlight(index);
      },

      // Instantiates a template, with the number in place of `__N__`.
      fromTemplate(selector: string, index: string): Element | null {
        const template = this.root().querySelector<HTMLTemplateElement>(selector);
        if (!template) return null;
        const holder = document.createElement('div');
        holder.innerHTML = template.innerHTML.replaceAll('__N__', index);
        return holder.firstElementChild;
      },

      add(): void {
        const index = String(this.next++);
        const button = this.fromTemplate('[data-file-button-template]', index);
        const row = this.fromTemplate('[data-file-row-template]', index);
        if (!button || !row) return;
        this.root().querySelector('[data-file-list]')?.append(button);
        this.root().querySelector('[data-file-rows]')?.append(row);
        this.root().querySelector<HTMLElement>('[data-file-empty]')?.setAttribute('hidden', '');
        this.select(index);
        void this.$nextTick(() => row.querySelector<HTMLInputElement>('input[type="text"]')?.focus());
      },

      remove(index: string): void {
        this.editors.get(index)?.destroy();
        this.editors.delete(index);
        this.row(index)?.remove();
        this.button(index)?.remove();
        const first = this.root().querySelector<HTMLElement>('[data-file-button]');
        if (first) {
          this.select(first.dataset.fileButton ?? '');
        } else {
          this.selected = null;
          this.root().querySelector<HTMLElement>('[data-file-empty]')?.removeAttribute('hidden');
        }
      },

      // Makes the row match its path: the list label, the checkbox, the content field and the hint.
      sync(index: string): void {
        const row = this.row(index);
        if (!row) return;
        const path = this.pathOf(index);
        const extension = extensionOf(path);
        const label = this.button(index)?.querySelector('[data-path-label]');
        if (label) label.textContent = path;
        const markdown = config.markdown.includes(extension);
        const box = row.querySelector<HTMLInputElement>('[data-executable-field] input[type="checkbox"]');
        const field = row.querySelector<HTMLElement>('[data-executable-field]');
        if (field) {
          const hidden = config.notExecutable.includes(extension);
          field.hidden = hidden;
          field.toggleAttribute('data-no-executable', hidden);
          if (hidden && box?.checked) {
            box.checked = false;
            this.executableChanged(index);
          }
        }
        const markdownField = row.querySelector<HTMLElement>('[data-markdown-field]');
        const codeBox = row.querySelector<HTMLElement>('[data-code-field-box]');
        const code = this.codeField(index);
        const source = this.markdownTextarea(index);
        if (markdownField && codeBox && code && source) {
          // The text moves to the field that shows next.
          if (markdown && markdownField.hidden) {
            source.value = code.value;
            // An attached editor shows the text only when told; the input updates the preview.
            source.dispatchEvent(new Event('df-editor-sync'));
            source.dispatchEvent(new Event('input', { bubbles: true }));
          }
          markdownField.hidden = !markdown;
          codeBox.hidden = markdown;
        }
        this.hint(index);
      },

      // The line under the content: its size and what the editor does with the file.
      hint(index: string): void {
        const code = this.codeField(index);
        const target = this.row(index)?.querySelector<HTMLElement>('[data-file-hint]');
        if (!code || !target) return;
        const extension = extensionOf(this.pathOf(index));
        const language = config.languages[extension];
        let what = 'Plain text.';
        if (config.markdown.includes(extension)) what = 'Markdown.';
        else if (language) what = `${language}, from the file extension.`;
        target.textContent = `${sizeLabel(new TextEncoder().encode(code.value).length)} · ${what}`;
      },

      // The path changed: the row and the highlighting follow.
      pathChanged(index: string): void {
        this.editors.get(index)?.destroy();
        this.editors.delete(index);
        this.sync(index);
        void this.highlight(index);
      },

      // Text typed into the Markdown field goes into the code field, which is submitted.
      contentChanged(event: Event): void {
        const target = event.target;
        if (!(target instanceof HTMLTextAreaElement)) return;
        const row = target.closest<HTMLElement>('[data-file-row]');
        const index = row?.dataset.fileRow;
        if (index === undefined) return;
        const code = this.codeField(index);
        if (code && target !== code) code.value = target.value;
        this.hint(index);
      },

      executableChanged(index: string): void {
        const box = this.row(index)?.querySelector<HTMLInputElement>('input[type="checkbox"]');
        const tag = this.button(index)?.querySelector<HTMLElement>('[data-executable-tag]');
        if (tag) tag.hidden = !(box?.checked ?? false);
      },

      // Attaches the highlighting editor to the code field of a row that shows it.
      async highlight(index: string): Promise<void> {
        const src = document.body.dataset.editorSrc;
        const textarea = this.codeField(index);
        const markdown = config.markdown.includes(extensionOf(this.pathOf(index)));
        if (!src || !textarea || markdown || this.editors.has(index) || !window.matchMedia(DESKTOP).matches) return;
        try {
          await window.dfLoadEditor(src);
        } catch {
          return;
        }
        if (this.editors.has(index) || !textarea.isConnected) return;
        const language = config.languages[extensionOf(this.pathOf(index))] ?? '';
        this.editors.set(index, window.DfMarkdownEditor.attachCode(textarea, { language }));
      },
    }));
  });
})();
