// Alpine component of the handle that resizes a side column of the workspace (`x-data="columnResize({...})"`
// on the `role="separator"` of `column_resize` in `src/components/overlay.rs`): the task list or
// chat list (`side` `list`, handle on its right edge) and the details column (`side` `details`,
// handle on its left edge).
//
// Config: `side`, `key` (localStorage key of the chosen width), `min` (smallest width in pixels) and
// `minMain` (pixels the transcript column keeps).
//
// The width is the CSS variable `--list-w` or `--details-w` on `.ws`; the stylesheet falls back to
// the default width without it. `want` is what the board member chose (remembered in
// `localStorage`, read and written in `try/catch`, `0` for the default), `w` is what fits now.
// Fitting alone (start, window resize) never changes the remembered width.
//
// Methods: the `dragStart`/`dragMove`/`dragEnd` pointer sequence, `keyDown(event)` (arrows with
// Shift for big steps, Home, End), `reset()` (double click) and `fit()`.
interface ColumnResizeConfig {
  side: 'list' | 'details';
  key: string;
  min: number;
  minMain: number;
}

const RESIZE_STEP = 24;
const RESIZE_BIG_STEP = 96;
// Below 1280 px the details are a slide-over above the transcript, which they may cover.
const COLUMN_FROM = 1280;
const OVERLAY_SHARE = 0.8;

document.addEventListener('alpine:init', () => {
  Alpine.data('columnResize', (cfg: ColumnResizeConfig) => ({
    want: 0,
    w: 0,
    dragging: false,
    startX: 0,
    startW: 0,

    init(): void {
      try {
        const stored = parseInt(localStorage.getItem(cfg.key) ?? '', 10);
        if (stored > 0) this.want = stored;
      } catch (e) {}
      this.fit();
    },

    ws(): HTMLElement | null {
      return document.querySelector<HTMLElement>('.ws');
    },

    column(): HTMLElement | null {
      return this.$el.closest<HTMLElement>(cfg.side === 'list' ? '.ws-list' : '.ws-details');
    },

    // The width of the other side column while it sits next to the transcript, else 0.
    other(): number {
      const el = document.querySelector<HTMLElement>(cfg.side === 'list' ? '.ws-details' : '.ws-list');
      if (!el || el.offsetWidth === 0) return 0;
      return cfg.side === 'list' && window.innerWidth < COLUMN_FROM ? 0 : el.offsetWidth;
    },

    limits(): [number, number] {
      const total = this.ws()?.clientWidth ?? 0;
      const overlay = cfg.side === 'details' && window.innerWidth < COLUMN_FROM;
      const high = overlay ? total * OVERLAY_SHARE : total - this.other() - cfg.minMain;
      return [cfg.min, Math.max(cfg.min, Math.floor(high))];
    },

    // Sets the variable from `value` (0: the default) and reads back the width the column has.
    apply(value: number): void {
      const ws = this.ws();
      if (!ws) return;
      const name = `--${cfg.side}-w`;
      if (value > 0) {
        const [lo, hi] = this.limits();
        ws.style.setProperty(name, `${Math.min(hi, Math.max(lo, Math.round(value)))}px`);
      } else {
        ws.style.removeProperty(name);
      }
      this.w = this.column()?.offsetWidth ?? 0;
    },

    fit(): void {
      this.apply(this.want);
    },

    choose(value: number): void {
      this.apply(value);
      this.want = value > 0 ? this.w : 0;
      try {
        if (this.want > 0) localStorage.setItem(cfg.key, String(this.want));
        else localStorage.removeItem(cfg.key);
      } catch (e) {}
    },

    reset(): void {
      this.choose(0);
    },

    dragStart(e: PointerEvent): void {
      // No text selection or native drag of a list link: either would cancel the pointer.
      e.preventDefault();
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
      this.dragging = true;
      this.startX = e.clientX;
      this.startW = this.column()?.offsetWidth ?? 0;
    },

    dragMove(e: PointerEvent): void {
      if (!this.dragging) return;
      const dx = e.clientX - this.startX;
      this.choose(this.startW + (cfg.side === 'list' ? dx : -dx));
    },

    dragEnd(): void {
      this.dragging = false;
    },

    keyDown(e: KeyboardEvent): void {
      const step = e.shiftKey ? RESIZE_BIG_STEP : RESIZE_STEP;
      const grow = cfg.side === 'list' ? 'ArrowRight' : 'ArrowLeft';
      const shrink = cfg.side === 'list' ? 'ArrowLeft' : 'ArrowRight';
      const [lo, hi] = this.limits();
      const targets: Record<string, number | undefined> = {
        [grow]: this.w + step,
        [shrink]: this.w - step,
        Home: lo,
        End: hi,
      };
      const to = targets[e.key];
      if (to === undefined) return;
      e.preventDefault();
      this.choose(to);
    },
  }));
});
