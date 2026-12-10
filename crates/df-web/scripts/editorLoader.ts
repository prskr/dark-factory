// Loads the highlighting editor bundle (`/assets/editor.js`, `editor/markdown-editor.ts`) on demand
// and once per page. `window.dfLoadEditor(src)` resolves when `window.DfMarkdownEditor` exists; a
// failed load rejects and can be retried by the next caller. The Markdown field (`markdownField.ts`)
// and the Files tab of a skill (`skillFiles.ts`) share it.
(() => {
  let loading: Promise<void> | null = null;

  window.dfLoadEditor = (src: string): Promise<void> => {
    if (window.DfMarkdownEditor) return Promise.resolve();
    loading ??= new Promise<void>((resolve, reject) => {
      const script = document.createElement('script');
      script.src = src;
      script.addEventListener('load', () => resolve());
      script.addEventListener('error', () => {
        loading = null;
        script.remove();
        reject(new Error('The editor bundle did not load'));
      });
      document.head.append(script);
    });
    return loading;
  };
})();
