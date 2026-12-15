// Alpine component of the log section of the build page (`x-data="buildLog({follow})"`, see
// `image_builds/page.rs`).
//
// `wrap`: long lines wrap (the log box, `x-ref="log"`, reads it from `data-wrap`). `follow`: while
// lines arrive, the page stays scrolled to its end. The page scrolls, not the log box, so the
// details column stays in view. Scrolling away from the end turns `follow` off, scrolling back to
// it turns it on again; `cfg.follow` is false for a build that is over.
interface BuildLogConfig {
  follow: boolean;
}

// Distance to the end of the page, in px, that still counts as at the end.
const END_THRESHOLD = 48;

const atEnd = (): boolean =>
  document.documentElement.scrollHeight - window.scrollY - window.innerHeight < END_THRESHOLD;

const toEnd = (): void => window.scrollTo(0, document.documentElement.scrollHeight);

document.addEventListener('alpine:init', () => {
  Alpine.data('buildLog', (cfg: BuildLogConfig) => ({
    wrap: false,
    follow: cfg.follow,
    observer: null as MutationObserver | null,
    scrolled: null as (() => void) | null,

    init(): void {
      // New lines (the stream appends them) and a changed wrapping move the end.
      this.observer = new MutationObserver(() => {
        if (this.follow) toEnd();
      });
      this.observer.observe(this.$refs.log, { childList: true, subtree: true });
      this.$watch('wrap', () => {
        if (this.follow) this.$nextTick(toEnd);
      });
      this.scrolled = () => {
        this.follow = atEnd();
      };
      window.addEventListener('scroll', this.scrolled, { passive: true });
      if (this.follow) toEnd();
    },

    destroy(): void {
      this.observer?.disconnect();
      if (this.scrolled) window.removeEventListener('scroll', this.scrolled);
    },

    toggleFollow(): void {
      this.follow = !this.follow;
      if (this.follow) toEnd();
    },
  }));
});
