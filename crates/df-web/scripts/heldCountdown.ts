// Alpine component of the waiting hint of a `network-access` request card (`x-data="heldCountdown({…})"`,
// see `components/request_card.rs`): "The agent is waiting · 0:47", counting down every second to
// the moment the gateway stops holding the connection.
//
// `cfg.until` is the deadline as RFC 3339. State: `remaining` (`m:ss`) and `visible` (false at 0).
// The server sends a card with a new deadline as a new element, which starts a new countdown.
// The deadline is on the server clock: `<meta name="server-time">` of the layout gives the offset
// of the browser clock, measured when this script runs (deferred, right after the page loaded).
interface HeldCountdownConfig {
  until: string;
}

const TICK_MS = 1000;

const serverTime = Number(document.querySelector<HTMLMetaElement>('meta[name="server-time"]')?.content);
// Server minus browser clock; 0 without the meta tag.
const clockOffset = Number.isFinite(serverTime) ? serverTime - Date.now() : 0;

document.addEventListener('alpine:init', () => {
  Alpine.data('heldCountdown', (cfg: HeldCountdownConfig) => ({
    remaining: '',
    visible: true,
    timer: 0,

    init(): void {
      this.tick();
      if (this.visible) this.timer = window.setInterval(() => this.tick(), TICK_MS);
    },

    destroy(): void {
      window.clearInterval(this.timer);
    },

    tick(): void {
      const seconds = Math.ceil((Date.parse(cfg.until) - (Date.now() + clockOffset)) / 1000);
      if (!(seconds > 0)) {
        this.visible = false;
        window.clearInterval(this.timer);
        return;
      }
      this.remaining = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
    },
  }));
});
