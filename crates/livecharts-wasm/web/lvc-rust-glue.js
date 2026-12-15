// The Rust engine's stand-in for the Emscripten glue: web/lvc-engine.js (unchanged) sets globalThis.Module
// ({ lvcText, lvcEvent, locateFile, onRuntimeInitialized }) and appends this script as data-engine. It loads the
// wasm next to it, gives it the same lvc_js_* text functions the .NET engine imports (lvc-engine-lib.js), and
// exposes Module._lvc_* and Module.HEAPU16 / HEAPF32 the way Emscripten does.
//
// The update throttler lives here (LiveCharts' ActionThrottler, 50 ms of real time): after a load, a resize or an
// apply, each chart the engine marks pending gets one timer; when it fires the engine measures (lvc_run_update).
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

  // ActionThrottler: one timer per chart while one is waiting
  const waiting = new Set();
  const schedule = () => {
    const n = exp.lvc_pending();
    if (n <= 0) return;
    const p = exp.lvc_pending_list() >> 2;
    const list = Array.from(heap().i32.subarray(p, p + n));
    for (const h of list) {
      if (waiting.has(h)) continue;
      waiting.add(h);
      setTimeout(() => {
        waiting.delete(h);
        exp.lvc_run_update(h);
      }, 50);
    }
  };
  const throttled = new Set(['lvc_load', 'lvc_apply', 'lvc_resize']);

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
    for (const [name, fn] of Object.entries(exp)) {
      if (typeof fn !== 'function' || !name.startsWith('lvc_')) continue;
      M['_' + name] = throttled.has(name)
        ? (...args) => { const r = fn(...args); schedule(); return r; }
        : fn;
    }
    Object.defineProperty(M, 'HEAPU16', { get: () => heap().u16 });
    Object.defineProperty(M, 'HEAPF32', { get: () => heap().f32 });
    Object.defineProperty(M, 'HEAP32', { get: () => heap().i32 });
    M.onRuntimeInitialized?.();
  }, e => M.printErr?.('lvc-rust-glue: ' + (e?.message ?? e)));
})();
