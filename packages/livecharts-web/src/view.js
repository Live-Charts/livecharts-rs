// A chart on a <canvas>: the canvas' CSS size is the chart's size, its backing store has devicePixelRatio pixels per
// CSS pixel (HiDPI), the painter (painter.js) replays each new frame on it, and the canvas' pointer input goes to
// the chart (move, down, up, leave, wheel, and a two-finger pinch).

import { Painter } from './painter.js';
import { LiveChartsError } from './runtime.js';

/**
 * Mounts a chart on a canvas (Chart is engine.js'). options:
 * - interactive (default true): forward the canvas' pointer input;
 * - dpr: device pixels per CSS pixel (default: devicePixelRatio, followed when it changes);
 * - size: [width, height] in CSS pixels; by default the canvas' layout size, followed with a ResizeObserver;
 * - onWarn: the painter's warnings (default console.warn).
 */
export function mount(chart, canvas, options = {}) {
  return new View(chart, canvas, options);
}

export class View {
  #chart;
  #canvas;
  #ctx;
  #painter;
  #dpr;
  #fixedDpr;
  #size = [0, 0];
  #last = null; // the last frame painted, to repaint it at a new pixel ratio
  #cleanup = [];

  constructor(chart, canvas, options = {}) {
    if (chart.view) throw new LiveChartsError('the chart is already mounted');
    this.#chart = chart;
    this.#canvas = canvas;
    this.#ctx = canvas.getContext('2d');
    this.#painter = new Painter({ onWarn: options.onWarn });
    this.#fixedDpr = options.dpr ?? null;
    this.#dpr = this.#fixedDpr ?? globalThis.devicePixelRatio ?? 1;
    chart.view = this;
    chart.attach();

    if (options.size) this.#resize(options.size[0], options.size[1]);
    else this.#observeSize();
    if (this.#fixedDpr === null) this.#observeDpr();
    if (options.interactive !== false) this.#listen();
    chart.document.engine._mount(this);
  }

  get chart() {
    return this.#chart;
  }

  get canvas() {
    return this.#canvas;
  }

  /** Device pixels per CSS pixel. */
  get dpr() {
    return this.#dpr;
  }

  /** A new size in CSS pixels (a view mounted with `size`; otherwise the canvas' layout size is followed). */
  resize(width, height) {
    this.#resize(width, height);
  }

  /** Stops painting and listening; the chart is detached (LiveCharts' Unload) until it is mounted again. */
  unmount() {
    if (this.#chart.view !== this) return;
    for (const f of this.#cleanup) f();
    this.#cleanup = [];
    this.#chart.document.engine._unmount(this);
    this.#chart.view = null;
    if (!this.#chart.document._gone && !this.#chart.document.engine.dead) this.#chart.detach();
  }

  /** @internal Takes the chart's next frame and paints it; whether there was one. */
  _render() {
    const f = this.#chart._frameView();
    if (f) {
      this.#last = f.slice(); // the engine's memory is reused by the next call
      this.#paint(this.#last);
    }
    this.#chart.document._drain();
    return f !== null;
  }

  #paint(frame) {
    const c = this.#canvas;
    const w = Math.max(1, Math.round(this.#size[0] * this.#dpr));
    const h = Math.max(1, Math.round(this.#size[1] * this.#dpr));
    if (c.width !== w || c.height !== h) {
      c.width = w;
      c.height = h;
    }
    const ctx = this.#ctx;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, w, h);
    this.#painter.paint(ctx, frame, this.#dpr);
  }

  #resize(width, height) {
    if (width === this.#size[0] && height === this.#size[1]) return;
    this.#size = [width, height];
    this.#chart.resize(width, height);
    if (this.#last) this.#paint(this.#last);
  }

  #observeSize() {
    const c = this.#canvas;
    const measure = () => {
      const r = c.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) this.#resize(r.width, r.height);
    };
    measure();
    if (typeof ResizeObserver === 'function') {
      const ro = new ResizeObserver(entries => {
        for (const e of entries) {
          const box = e.contentBoxSize?.[0];
          const width = box ? box.inlineSize : e.contentRect.width;
          const height = box ? box.blockSize : e.contentRect.height;
          if (width > 0 && height > 0) this.#resize(width, height);
        }
      });
      ro.observe(c);
      this.#cleanup.push(() => ro.disconnect());
    }
  }

  #observeDpr() {
    if (typeof matchMedia !== 'function') return;
    let mq = null;
    const onChange = () => {
      this.#dpr = globalThis.devicePixelRatio ?? 1;
      if (this.#last) this.#paint(this.#last);
      watch();
    };
    const watch = () => {
      mq?.removeEventListener('change', onChange);
      mq = matchMedia(`(resolution: ${globalThis.devicePixelRatio ?? 1}dppx)`);
      mq.addEventListener('change', onChange);
    };
    watch();
    this.#cleanup.push(() => mq?.removeEventListener('change', onChange));
  }

  #listen() {
    const c = this.#canvas;
    const chart = this.#chart;
    const touches = new Map(); // pointerId -> [x, y], for the pinch
    let spread = 0;
    const at = e => {
      const r = c.getBoundingClientRect();
      return [e.clientX - r.left, e.clientY - r.top];
    };
    const send = (kind, x, y, value = 0) => {
      try {
        chart.pointer(kind, x, y, value);
      } catch (e) {
        if (!(e instanceof LiveChartsError)) throw e; // a stopped engine reports itself through its "error" event
      }
    };
    const distance = () => {
      const [a, b] = [...touches.values()];
      return Math.hypot(a[0] - b[0], a[1] - b[1]);
    };
    const on = (type, fn, opts) => {
      c.addEventListener(type, fn, opts);
      this.#cleanup.push(() => c.removeEventListener(type, fn, opts));
    };

    on('pointermove', e => {
      const [x, y] = at(e);
      if (touches.has(e.pointerId)) {
        touches.set(e.pointerId, [x, y]);
        if (touches.size === 2) {
          const d = distance();
          if (spread > 0 && d > 0) {
            const [a, b] = [...touches.values()];
            send('pinch', (a[0] + b[0]) / 2, (a[1] + b[1]) / 2, d / spread);
          }
          spread = d;
          return;
        }
      }
      send('move', x, y);
    });
    on('pointerdown', e => {
      const [x, y] = at(e);
      if (e.pointerType === 'touch') {
        touches.set(e.pointerId, [x, y]);
        if (touches.size === 2) {
          spread = distance();
          return;
        }
      }
      c.setPointerCapture?.(e.pointerId);
      send('down', x, y, e.button === 2 ? 2 : 0);
    });
    const up = e => {
      const [x, y] = at(e);
      const pinching = touches.size === 2;
      touches.delete(e.pointerId);
      spread = 0;
      if (pinching) return;
      send('up', x, y, e.button === 2 ? 2 : 0);
    };
    on('pointerup', up);
    on('pointercancel', up);
    on('pointerleave', e => {
      if (touches.size === 0) send('leave', ...at(e));
    });
    on('wheel', e => {
      e.preventDefault();
      const [x, y] = at(e);
      send('wheel', x, y, e.deltaY);
    }, { passive: false });
    on('contextmenu', e => e.preventDefault());
    if (c.style && !c.style.touchAction) c.style.touchAction = 'none';
  }
}
