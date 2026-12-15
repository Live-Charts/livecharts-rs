// The Rust engine's stand-in for the Emscripten glue: web/lvc-engine.js (unchanged) sets globalThis.Module
// ({ lvcText, lvcEvent, locateFile, onRuntimeInitialized }) and appends this script as data-engine. It loads the
// wasm next to it, gives it the same lvc_js_* text functions the .NET engine imports (lvc-engine-lib.js), and
// exposes Module._lvc_* and Module.HEAPU16 / HEAPF32 the way Emscripten does.
//
// The update throttler lives here (LiveCharts' ActionThrottler, 50 ms of real time): after a load, a resize or an
// apply, each chart the engine marks pending gets one timer; when it fires the engine measures (lvc_run_update).
// So does the zoom's debouncer (ActionDebouncer, 300 ms): a wheel or a pinch (lvc_pointer 4, 5) restarts the chart's
// timer; when it fires the engine fits the zoomed axes into the data (lvc_zoom_fit).
//
// The world map (the map a spec's map chart shows when it names none) is not in the wasm: it is a file next to it,
// world.geojson, which the glue fetches in the background once the engine is ready and registers as "world"
// (lvc_file). A map spec loaded before it arrives fails with "the world map is not registered": a page that shows
// a map right away awaits Module.lvcWorldMap() first (it resolves once the map is registered). Set
// Module.lvcWorldMapUrl to another URL, or to null to not fetch it (a page without world maps).
//
// A panic in the engine traps the instance (wasm cannot unwind; spec/CAPI.md). Every export is called through
// `guard`: a WebAssembly.RuntimeError becomes the export's error status, with the message the engine's panic hook
// recorded (lvc_panic_text) as lvc_text, and the instance is dead: every later call returns the same error
// without entering it. Reload the page to start a new engine.
(() => {
  const M = globalThis.Module;
  let exp = null;
  let mem = null;
  let views = null;
  const heap = () => {
    if (!views || views.buffer !== mem.buffer)
      views = { buffer: mem.buffer, u16: new Uint16Array(mem.buffer), f32: new Float32Array(mem.buffer), i32: new Int32Array(mem.buffer) };
    return views;
  };
  const str = (ptr, length) => {
    const h = heap().u16;
    let s = '';
    for (let i = 0; i < length; i += 4096)
      s += String.fromCharCode.apply(null, h.subarray((ptr >> 1) + i, (ptr >> 1) + Math.min(length, i + 4096)));
    return s;
  };
  const lvcjs = {
    lvc_js_default_family(buffer, capacity) {
      const s = M.lvcText.defaultFamily();
      const n = Math.min(s.length, capacity);
      const h = heap().u16;
      for (let i = 0; i < n; i++) h[(buffer >> 1) + i] = s.charCodeAt(i);
      return n;
    },
    lvc_js_font_metrics(family, length, weight, slant, out) {
      const m = M.lvcText.metrics(str(family, length), weight, slant);
      const f = heap().f32;
      for (let i = 0; i < 5; i++) f[(out >> 2) + i] = m[i];
    },
    lvc_js_shape(family, length, weight, slant, text, textLength, out, capacity) {
      const a = M.lvcText.shape(str(family, length), weight, slant, str(text, textLength));
      const n = Math.min(a.length, capacity);
      const h = heap().i32;
      for (let i = 0; i < n; i++) h[(out >> 2) + i] = a[i];
      return n;
    },
    lvc_js_now: () => performance.now(),
    lvc_js_has_family: (family, length) => (M.lvcText.hasFamily(str(family, length)) ? 1 : 0),
    // DateTime.Now for the expressions' now(): the local time, in ms since 1970-01-01
    lvc_js_local_now: () => {
      const d = new Date();
      return d.getTime() - d.getTimezoneOffset() * 60000;
    },
  };

  // a trapped instance: its message, and what each export returns from then on (-1, its usual error status, for
  // the rest; lvc_text and lvc_text_length read the message, which guard writes to the panic buffer)
  let dead = null;
  let panicText = 0;
  let panicCapacity = 0;
  let textLength = 0;
  const setText = s => {
    const h = heap().u16;
    textLength = Math.min(s.length, panicCapacity);
    for (let i = 0; i < textLength; i++) h[(panicText >> 1) + i] = s.charCodeAt(i);
    return textLength;
  };
  const deadResult = {
    lvc_text: () => panicText,
    lvc_text_length: () => textLength,
    lvc_apply: () => setText(JSON.stringify({ ok: false, error: dead })),
    lvc_alloc: () => 0,
    lvc_free: () => undefined,
    lvc_buffer: () => 0,
    lvc_pending: () => 0,
    lvc_pending_list: () => 0,
    lvc_panic_text: () => panicText,
    lvc_panic_length: () => textLength,
    lvc_panic_capacity: () => panicCapacity,
  };
  const guard = (name, fn) => (...args) => {
    if (dead === null) {
      try {
        return fn(...args);
      } catch (e) {
        if (!(e instanceof WebAssembly.RuntimeError)) throw e;
        const n = exp.lvc_panic_length(); // reads a static: safe on a trapped instance
        dead = (n >= 0 ? str(panicText, n) : 'the engine trapped: ' + e.message) +
          ' (the engine stopped; reload the page)';
        setText(dead);
        M.printErr?.('lvc-rust-glue: ' + dead);
      }
    }
    return (deadResult[name] ?? (() => { setText(dead); return -1; }))();
  };

  // ActionThrottler: one timer per chart while one is waiting
  const waiting = new Set();
  const schedule = () => {
    const n = M._lvc_pending();
    if (n <= 0) return;
    const p = M._lvc_pending_list() >> 2;
    const list = Array.from(heap().i32.subarray(p, p + n));
    for (const h of list) {
      if (waiting.has(h)) continue;
      waiting.add(h);
      setTimeout(() => {
        waiting.delete(h);
        M._lvc_run_update(h);
      }, 50);
    }
  };
  // the calls that can request updates (a pointer event's behaviors can change the data)
  const throttled = new Set(['lvc_load', 'lvc_apply', 'lvc_resize', 'lvc_pointer', 'lvc_zoom_fit']);
  // the zoom's debouncer (CartesianChartEngine: 300 ms after the last wheel or pinch on a chart, the fit)
  const fits = new Map();
  const debounceFit = (h, kind) => {
    if (kind !== 4 && kind !== 5) return;
    clearTimeout(fits.get(h));
    fits.set(h, setTimeout(() => { fits.delete(h); M._lvc_zoom_fit(h); }, 300));
  };

  const url = M.locateFile('lvc-engine.wasm');
  const instantiate = async () => {
    const imports = { lvcjs };
    try {
      return await WebAssembly.instantiateStreaming(fetch(url), imports);
    } catch {
      const bytes = await (await fetch(url)).arrayBuffer();
      return await WebAssembly.instantiate(bytes, imports);
    }
  };
  instantiate().then(({ instance }) => {
    exp = instance.exports;
    mem = exp.memory;
    panicText = exp.lvc_panic_text();
    panicCapacity = exp.lvc_panic_capacity();
    for (const [name, raw] of Object.entries(exp)) {
      if (typeof raw !== 'function' || !name.startsWith('lvc_')) continue;
      const fn = guard(name, raw);
      M['_' + name] = name === 'lvc_pointer'
        ? (...args) => { const r = fn(...args); debounceFit(args[0], args[1]); schedule(); return r; }
        : throttled.has(name)
          ? (...args) => { const r = fn(...args); schedule(); return r; }
          : fn;
    }
    // the world map: fetched once, in the background, and registered as "world"
    let world = null;
    M.lvcWorldMap = () => world ??= (async () => {
      const r = await fetch(M.lvcWorldMapUrl ?? M.locateFile('world.geojson'));
      if (!r.ok) throw new Error('world.geojson: HTTP ' + r.status);
      const text = await r.text();
      const alloc = s => {
        const p = M._lvc_alloc(s.length * 2);
        const h = heap().u16;
        for (let i = 0; i < s.length; i++) h[(p >> 1) + i] = s.charCodeAt(i);
        return p;
      };
      const name = 'world';
      const [pn, pt] = [alloc(name), alloc(text)];
      const status = M._lvc_file(pn, name.length, pt, text.length);
      M._lvc_free(pn);
      M._lvc_free(pt);
      if (status !== 0) throw new Error('world.geojson: ' + str(M._lvc_text(), M._lvc_text_length()));
    })();
    if (M.lvcWorldMapUrl !== null)
      M.lvcWorldMap().catch(e => M.printErr?.('lvc-rust-glue: ' + (e?.message ?? e)));
    Object.defineProperty(M, 'HEAPU16', { get: () => heap().u16 });
    Object.defineProperty(M, 'HEAPF32', { get: () => heap().f32 });
    Object.defineProperty(M, 'HEAP32', { get: () => heap().i32 });
    M.onRuntimeInitialized?.();
  }, e => M.printErr?.('lvc-rust-glue: ' + (e?.message ?? e)));
})();
