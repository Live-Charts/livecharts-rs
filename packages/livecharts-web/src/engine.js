// The JS API over the wasm engine: an Engine loads JSON specs (spec/SPEC.md) into Documents, each with its Charts;
// a chart is resized, gets pointer input and gives frames (buffer v2, spec/BUFFER.md) that a View (view.js) paints
// on a canvas. Messages in, state out (ARCHITECTURE.md): every call returns before anything else runs, and the
// events a call raised are drained after it and handed to the document's subscribers.
//
// What LiveCharts runs on timers, the engine runs here (scheduler "animationFrame", the default):
// - the update throttle (ActionThrottler, 50 ms): a chart with an update pending (after a load, an apply, a resize,
//   pointer input that changed it) is measured on the first animation frame 50 ms after the request;
// - the draw loop: on each animation frame, every mounted chart's frame is taken and painted when it changed; the
//   loop stops when nothing changed and nothing is pending, and any call starts it again;
// - the zoom's fit (ActionDebouncer, 300 ms after the last wheel or pinch that left a fit waiting).
// With scheduler "manual" nothing runs by itself: the host measures, takes frames and fits the zoom (tests, video
// export with setClock).

import { Runtime, LiveChartsError, compile } from './runtime.js';
import { browserText } from './text.js';

export { LiveChartsError };

/** lvc_pointer's kinds. */
const POINTER = { move: 0, down: 1, up: 2, leave: 3, wheel: 4, pinch: 5 };
const THROTTLE_MS = 50;
const ZOOM_FIT_MS = 300;
const WORLD_MAP = 'world';
const DEFAULT_WASM = new URL('../dist/livecharts.wasm', import.meta.url);
const DEFAULT_WORLD = new URL('../dist/world.geojson', import.meta.url);

const nextFrame = cb =>
  typeof requestAnimationFrame === 'function' ? requestAnimationFrame(cb) : setTimeout(() => cb(performance.now()), 16);
const cancelFrame = id =>
  typeof cancelAnimationFrame === 'function' ? cancelAnimationFrame(id) : clearTimeout(id);

/**
 * Starts an engine.
 *
 * options.wasm: the engine (a URL, a Response, bytes or a WebAssembly.Module); dist/livecharts.wasm by default.
 * options.text: the text host; the page's fonts (browserText()) by default.
 * options.worldMap: where the world map is fetched from when a map chart first needs it (a URL, or a function that
 *   returns its GeoJSON text); dist/world.geojson by default; null: never fetched.
 * options.scheduler: "animationFrame" (default) or "manual".
 * options.clock: { now, localNow } (tests).
 * options.runtime: (module, text, clock) => a Runtime (runtime.js) for the instance: another build of the engine with
 *   the same exports (tests; the default is the wasm module instantiated as it is).
 */
export async function createEngine(options = {}) {
  const module = await compile(options.wasm ?? DEFAULT_WASM);
  const engine = new Engine(module, options);
  await engine.restart();
  return engine;
}

export class Engine {
  #runtime = null;
  #module;
  #options;
  #generation = 0;
  #files = new Map(); // registered maps, sent again to a restarted instance
  #world = null; // the world map's registration, once started
  #clock = null; // the controlled clock (ms), or null for real time
  #documents = new Map(); // id -> Document
  #listeners = new Map(); // engine events: 'error'
  #due = new Map(); // chart handle -> when its throttled update runs
  #fits = new Map(); // chart handle -> the zoom fit's timer
  #views = new Set();
  #frame = null;
  #text = null;

  constructor(module, options = {}) {
    this.#module = module;
    this.#options = options;
    this.scheduler = options.scheduler ?? 'animationFrame';
  }

  /** The instance (runtime.js), for tests and low-level hosts. */
  get runtime() {
    return this.#runtime;
  }

  /** The message of the panic that stopped the engine, or null while it runs. */
  get dead() {
    return this.#runtime?.dead ?? null;
  }

  /**
   * Starts a new wasm instance (the first one, or after a panic stopped the engine). The registered maps are
   * registered again and the clock is kept; the documents of the old instance are gone: load them again.
   */
  async restart() {
    this.#text ??= this.#options.text ?? browserText();
    const runtime = this.#options.runtime
      ? this.#options.runtime(this.#module, this.#text, this.#options.clock)
      : new Runtime(this.#module, this.#text, this.#options.clock);
    await runtime.instantiate();
    runtime.onDead = message => this.#died(message);
    this.#stop();
    this.#runtime = runtime;
    this.#generation++;
    for (const doc of this.#documents.values()) doc._gone = true;
    this.#documents.clear();
    this.#views.clear(); // their canvases keep the last picture
    for (const [name, content] of this.#files) this.#register(name, content);
    if (this.#clock !== null) runtime.check('lvc_clock', this.#clock);
    return this;
  }

  /** Subscribes to the engine's events: "error" (the engine stopped after a panic: the message). */
  on(event, handler) {
    let set = this.#listeners.get(event);
    if (!set) this.#listeners.set(event, (set = new Set()));
    set.add(handler);
    return () => set.delete(handler);
  }

  #died(message) {
    this.#stop();
    const error = new LiveChartsError(message, { dead: true });
    for (const h of this.#listeners.get('error') ?? []) h(error);
  }

  // ------------------------------------------------------------------ maps

  /**
   * Makes a GeoJSON map available to the specs loaded from now on, under the name a spec's activeMap "source"
   * gives it ("world" is the map a map chart shows when it names none). Registering a name again replaces it.
   */
  registerMap(name, geojson) {
    this.#register(name, geojson);
    this.#files.set(name, geojson);
  }

  #register(name, content) {
    const r = this.#runtime;
    r.withString(name, (p, pn) => r.withString(content, (c, cn) => r.check('lvc_file', p, pn, c, cn)));
  }

  /** Fetches and registers the world map (once; load does it when a spec needs it). */
  loadWorldMap() {
    if (this.#files.has(WORLD_MAP)) return Promise.resolve();
    return (this.#world ??= (async () => {
      const source = this.#options.worldMap === undefined ? DEFAULT_WORLD : this.#options.worldMap;
      if (source === null) throw new LiveChartsError('the world map is not available (worldMap: null)');
      let text;
      if (typeof source === 'function') text = await source();
      else {
        const r = await fetch(source);
        if (!r.ok) throw new LiveChartsError(`the world map: ${source}: HTTP ${r.status}`);
        text = await r.text();
      }
      this.registerMap(WORLD_MAP, text);
    })().catch(e => {
      this.#world = null;
      throw e;
    }));
  }

  // ------------------------------------------------------------------ documents

  /**
   * Loads a spec (an object or JSON text) and returns its document. A map chart that shows the world map fetches
   * it first (once). options.animations (default true); options.maps: {name: GeoJSON text} to register first.
   */
  async load(spec, options = {}) {
    try {
      return this.loadSync(spec, options);
    } catch (e) {
      if (!(e instanceof LiveChartsError) || e.dead || !/world map is not registered/.test(e.message)) throw e;
      await this.loadWorldMap();
      return this.loadSync(spec, options);
    }
  }

  /** load, without fetching anything: a spec that needs a map that is not registered throws. */
  loadSync(spec, options = {}) {
    const r = this.#runtime;
    for (const [name, content] of Object.entries(options.maps ?? {})) this.registerMap(name, content);
    const json = typeof spec === 'string' ? spec : JSON.stringify(spec);
    const flags = options.animations === false ? 1 : 0;
    const id = r.withString(json, (p, n) => r.check('lvc_load', p, n, flags));
    const root = typeof spec === 'string' ? safeParse(spec) : spec;
    const doc = new Document(this, id, root);
    this.#documents.set(id, doc);
    this._after(doc);
    return doc;
  }

  /** LiveCharts' animation clock for every chart: ms >= 0 freezes it there; null (or -1) is real time again. */
  setClock(ms) {
    const value = ms == null || ms < 0 ? -1 : ms;
    this.#runtime.check('lvc_clock', value);
    this.#clock = value < 0 ? null : value;
  }

  // ------------------------------------------------------------------ internal: calls, events, scheduling

  /** @internal The instance, checked for a document of this engine's current instance. */
  _runtime(doc) {
    if (doc._gone) throw new LiveChartsError('the document was removed, or loaded before the engine restarted');
    return this.#runtime;
  }

  /** @internal After a call on a document: drain its events, schedule what it asked for. */
  _after(doc, handle = null, kind = null) {
    doc._drain();
    if (this.scheduler === 'manual' || this.dead) return;
    if (handle !== null && (kind === POINTER.wheel || kind === POINTER.pinch)) this.#debounceFit(doc, handle);
    this.#schedule();
    // a call can change a picture without an update (a hover shows the tooltip): the loop takes the frames
    if (this.#views.size > 0) this.#wake();
  }

  /** @internal */
  _removed(doc) {
    this.#documents.delete(doc.id);
    for (const c of doc.charts) {
      this.#due.delete(c.handle);
      clearTimeout(this.#fits.get(c.handle));
      this.#fits.delete(c.handle);
    }
  }

  /** @internal */
  _mount(view) {
    this.#views.add(view);
    this.#wake();
  }

  /** @internal */
  _unmount(view) {
    this.#views.delete(view);
  }

  /** @internal Requests a pass of the loop (a view needs painting). */
  _wake() {
    this.#wake();
  }

  /** The charts with an update pending (handles). */
  _pending() {
    const r = this.#runtime;
    const n = r.call('lvc_pending');
    if (n <= 0) return [];
    const p = r.call('lvc_pending_list') >> 2;
    return Array.from(r.heap().i32.subarray(p, p + n));
  }

  #chartOf(handle) {
    for (const doc of this.#documents.values()) {
      const c = doc.charts.find(c => c.handle === handle);
      if (c) return c;
    }
    return null;
  }

  #schedule() {
    const at = performance.now() + THROTTLE_MS;
    let any = false;
    for (const h of this._pending()) {
      if (!this.#due.has(h)) this.#due.set(h, at);
      any = true;
    }
    if (any) this.#wake();
  }

  #debounceFit(doc, handle) {
    if (!this.#runtime.check('lvc_zoom_fit_pending', handle)) return;
    clearTimeout(this.#fits.get(handle));
    this.#fits.set(handle, setTimeout(() => {
      this.#fits.delete(handle);
      if (doc._gone || this.dead) return;
      this.#runtime.check('lvc_zoom_fit', handle);
      this._after(doc);
    }, ZOOM_FIT_MS));
  }

  #wake() {
    if (this.scheduler === 'manual' || this.#frame !== null || this.dead) return;
    this.#frame = nextFrame(t => this.#tick(t));
  }

  #stop() {
    if (this.#frame !== null) cancelFrame(this.#frame);
    this.#frame = null;
    for (const t of this.#fits.values()) clearTimeout(t);
    this.#fits.clear();
    this.#due.clear();
  }

  #tick() {
    this.#frame = null;
    if (this.dead) return;
    const r = this.#runtime;
    const now = performance.now();
    let busy = false;
    try {
      // the throttled updates that are due (lvc_run_update measures a chart whose update is still pending)
      for (const [h, due] of [...this.#due]) {
        if (due > now) continue;
        this.#due.delete(h);
        r.call('lvc_run_update', h);
        const c = this.#chartOf(h);
        if (c) c.document._drain();
      }
      // the frames of the mounted charts
      for (const view of this.#views) busy = view._render() || busy;
      this.#schedule(); // a measure's or a frame's behaviors can ask for another update
    } catch (e) {
      if (!(e instanceof LiveChartsError && e.dead)) throw e;
      return;
    }
    if (busy || this.#due.size > 0) this.#wake();
  }
}

/**
 * A loaded spec: its charts (one, or one per entry of a layout's "charts"), the update API and the events.
 */
export class Document {
  #handlers = new Map(); // event name or '*' -> Set
  #count = 0;

  constructor(engine, id, spec) {
    this.engine = engine;
    this.id = id;
    this.spec = spec;
    this._gone = false;
    const r = engine.runtime;
    const n = r.check('lvc_chart_count', id);
    const entries = Array.isArray(spec?.charts) ? spec.charts : [spec];
    /** @type {Chart[]} */
    this.charts = [];
    for (let i = 0; i < n; i++) this.charts.push(new Chart(this, i, r.check('lvc_chart', id, i), entries[i]));
  }

  /** A chart by its spec id or its index. */
  chart(key) {
    return typeof key === 'number' ? this.charts[key] : this.charts.find(c => c.id === key);
  }

  /**
   * Update operations (SPEC.md 5a): one operation, an array of them, or their JSON text. Returns
   * {ok: true, result} (the last operation's result) or {ok: false, error}; it does not throw for a rejected
   * operation, nor for a stopped engine.
   */
  apply(ops) {
    let r;
    try {
      r = this.engine._runtime(this);
    } catch (e) {
      return { ok: false, error: e.message };
    }
    const json = typeof ops === 'string' ? ops : JSON.stringify(ops);
    let result;
    try {
      result = JSON.parse(r.lastText(r.withString(json, (p, n) => r.call('lvc_apply', this.id, p, n))));
    } catch (e) {
      if (e instanceof LiveChartsError) return { ok: false, error: e.message };
      throw e;
    }
    this.engine._after(this);
    return result;
  }

  /**
   * Subscribes to the document's events (SPEC.md 5b): an event name ("dataPointerDown", "hoveredPointsChanged",
   * "updateStarted", "propertyChanged", "pointerDown", ...) or "*" for all. The handler gets the event object
   * ({event, chart, ...}) after the engine call that raised it returned, so it may call the engine. Returns a
   * function that unsubscribes. While a document has no subscriber, its events wait in the engine (the newest
   * 4,096) for events().
   */
  on(event, handler) {
    let set = this.#handlers.get(event);
    if (!set) this.#handlers.set(event, (set = new Set()));
    set.add(handler);
    this.#count++;
    return () => {
      if (set.delete(handler)) this.#count--;
    };
  }

  /** Takes the events waiting in the engine, oldest first (without dispatching them). */
  events() {
    const r = this.engine._runtime(this);
    const n = r.check('lvc_events', this.id);
    return n > 2 ? JSON.parse(r.lastText(n)) : [];
  }

  /** @internal Drains the events into the subscribers, when there are any. */
  _drain() {
    if (this.#count === 0 || this._gone || this.engine.dead) return;
    for (const e of this.events()) {
      for (const key of [e.event, '*']) for (const h of this.#handlers.get(key) ?? []) h(e);
    }
  }

  /** Removes the document and its charts (their views stop). */
  remove() {
    if (this._gone) return;
    for (const c of this.charts) c.view?.unmount();
    const r = this.engine._runtime(this);
    this._gone = true;
    this.engine._removed(this);
    if (!this.engine.dead) r.check('lvc_remove', this.id);
  }
}

/** One chart of a document. Sizes and coordinates are CSS pixels. */
export class Chart {
  constructor(document, index, handle, spec) {
    this.document = document;
    this.index = index;
    this.handle = handle;
    /** The chart's entry in the spec. */
    this.spec = spec;
    const r = document.engine.runtime;
    /** The chart's spec id ("id", or "chart{index}"): events carry it as "chart". */
    this.id = r.lastText(r.check('lvc_chart_id', handle));
    /** @type {import('./view.js').View | null} */
    this.view = null;
    this._detached = false;
  }

  #r() {
    return this.document.engine._runtime(this.document);
  }

  #call(name, ...args) {
    const r = this.#r().check(name, this.handle, ...args);
    this.document.engine._after(this.document, this.handle, name === 'lvc_pointer' ? args[0] : null);
    return r;
  }

  /** The chart's size, in CSS pixels. */
  resize(width, height) {
    this.#call('lvc_resize', width, height);
  }

  /**
   * Pointer input as the page gets it: kind "move", "down", "up", "leave", "wheel" or "pinch"; x, y relative to the
   * chart; value: the button of a down or an up (0 primary, 2 secondary), a wheel's deltaY, a pinch's scale.
   */
  pointer(kind, x = 0, y = 0, value = 0) {
    const k = POINTER[kind];
    if (k === undefined) throw new LiveChartsError(`pointer kind '${kind}' (move, down, up, leave, wheel, pinch)`);
    this.#call('lvc_pointer', k, x, y, value);
  }

  /** Measures the chart now, at the current clock, instead of after the update throttle. */
  measure() {
    this.#call('lvc_measure');
  }

  /** Whether the chart has an update pending (the throttle measures it). */
  get pending() {
    return this.document.engine._pending().includes(this.handle);
  }

  /** Whether a zoom left the debounced fit waiting. */
  get zoomFitPending() {
    return this.#r().check('lvc_zoom_fit_pending', this.handle) === 1;
  }

  /** Runs the zoom's fit now (the scheduler runs it 300 ms after the last wheel or pinch). */
  zoomFit() {
    this.#call('lvc_zoom_fit');
  }

  /**
   * The next frame (buffer v2, a copy) when the chart changed since its last frame, else null. A mounted chart's
   * frames are taken by its view: don't take them here too.
   */
  frame() {
    const r = this.#r();
    const n = r.check('lvc_frame', this.handle);
    const f = n > 0 ? r.floats(n).slice() : null;
    this.document.engine._after(this.document);
    return f;
  }

  /** @internal The next frame as a view of the engine's memory (valid until the next engine call), or null. */
  _frameView() {
    const r = this.#r();
    const n = r.check('lvc_frame', this.handle);
    return n > 0 ? r.floats(n) : null;
  }

  /** The chart left the page (LiveCharts' Unload): nothing is measured until attach. A view's unmount does it. */
  detach() {
    if (this._detached) return;
    this.#call('lvc_detach');
    this._detached = true;
  }

  /** The chart is in the page again (Load): an update is requested. A view's mount does it. */
  attach() {
    if (!this._detached) return;
    this.#call('lvc_attach');
    this._detached = false;
  }

  /** Measure statistics: { ms, count (throttled updates run), measures (measure passes) }. */
  get stats() {
    const r = this.#r();
    return {
      ms: r.call('lvc_measure_ms', this.handle),
      count: r.call('lvc_measure_count', this.handle),
      measures: r.call('lvc_measures', this.handle),
    };
  }
}

function safeParse(text) {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}
