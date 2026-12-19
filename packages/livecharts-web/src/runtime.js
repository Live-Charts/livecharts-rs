// One instance of the wasm engine (crates/livecharts-wasm): its imports (the text host and the clocks), its exports
// called through a guard, and the UTF-16 strings and float buffers that cross the edge.
//
// A panic in the engine traps the instance (wasm32 cannot unwind; ARCHITECTURE.md, "No panic crosses the API").
// Every export is called through `call`: a WebAssembly.RuntimeError marks the instance dead, with the message the
// engine's panic hook recorded in static memory (lvc_panic_text, readable on a trapped instance), and every later
// call throws the same LiveChartsError without entering the instance. The engine (engine.js) can start a new
// instance from the same compiled module (Engine.restart).

/** An engine call that failed. `dead`: the engine trapped (a panic) and this instance takes no more calls. */
export class LiveChartsError extends Error {
  constructor(message, options = {}) {
    super(message);
    this.name = 'LiveChartsError';
    this.dead = options.dead ?? false;
  }
}

/** Compiles the engine's wasm from a URL, a Response (or a promise of one), bytes, or a compiled module. */
export async function compile(source) {
  if (source instanceof WebAssembly.Module) return source;
  if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) return WebAssembly.compile(source);
  let response = source;
  if (typeof source === 'string' || source instanceof URL) {
    response = await fetch(source);
    if (!response.ok) throw new Error(`livecharts: ${source}: HTTP ${response.status}`);
  } else {
    response = await source;
  }
  if (WebAssembly.compileStreaming && response.headers?.get('content-type')?.startsWith('application/wasm')) {
    try {
      return await WebAssembly.compileStreaming(response.clone());
    } catch {
      // a server or a proxy that mangles the type: compile the bytes instead
    }
  }
  return WebAssembly.compile(await response.arrayBuffer());
}

const now = () => (globalThis.performance ?? Date).now();

export class Runtime {
  /**
   * @param module the compiled engine
   * @param text the text host (text.js `browserText`, or a test's table)
   * @param clock { now(): ms of real time, localNow(): local time in ms since 1970 (the expressions' now()) }
   */
  constructor(module, text, clock = {}) {
    this.module = module;
    this.text = text;
    this.clock = {
      now: clock.now ?? now,
      localNow: clock.localNow ?? (() => {
        const d = new Date();
        return d.getTime() - d.getTimezoneOffset() * 60000;
      }),
    };
    this.exports = null;
    this.dead = null; // the message, once the instance trapped
    this.views = null;
  }

  async instantiate() {
    const instance = await WebAssembly.instantiate(this.module, { lvcjs: this.imports() });
    this.exports = instance.exports;
    return this;
  }

  // ------------------------------------------------------------------ memory

  heap() {
    const buffer = this.exports.memory.buffer;
    if (this.views?.buffer !== buffer)
      this.views = { buffer, u16: new Uint16Array(buffer), f32: new Float32Array(buffer), i32: new Int32Array(buffer) };
    return this.views;
  }

  /** A UTF-16 string at ptr, `length` code units. */
  string(ptr, length) {
    const h = this.heap().u16;
    let s = '';
    for (let i = 0; i < length; i += 4096)
      s += String.fromCharCode.apply(null, h.subarray((ptr >> 1) + i, (ptr >> 1) + Math.min(length, i + 4096)));
    return s;
  }

  /** The text the last call left (lvc_text), `length` code units (by default lvc_text_length). */
  lastText(length) {
    const n = length ?? this.call('lvc_text_length');
    return this.string(this.call('lvc_text'), n);
  }

  /** Calls fn(ptr, length) with `s` copied into the engine's memory as UTF-16, and frees it after. */
  withString(s, fn) {
    const p = this.call('lvc_alloc', s.length * 2);
    if (!p) throw new LiveChartsError('the engine could not allocate ' + s.length * 2 + ' bytes');
    const h = this.heap().u16;
    for (let i = 0; i < s.length; i++) h[(p >> 1) + i] = s.charCodeAt(i);
    try {
      return fn(p, s.length);
    } finally {
      if (!this.dead) this.call('lvc_free', p);
    }
  }

  /** The floats of the last frame (lvc_buffer): a view of the engine's memory, valid until the next call. */
  floats(n) {
    const p = this.call('lvc_buffer') >> 2;
    return this.heap().f32.subarray(p, p + n);
  }

  // ------------------------------------------------------------------ calls

  /** Calls an export; a trap marks the instance dead and throws (and so does every later call). */
  call(name, ...args) {
    if (this.dead !== null) throw new LiveChartsError(this.dead, { dead: true });
    const fn = this.exports[name];
    if (typeof fn !== 'function') throw new LiveChartsError(`the engine has no export ${name}`);
    try {
      return fn(...args);
    } catch (e) {
      if (!(e instanceof WebAssembly.RuntimeError)) throw e;
      // lvc_panic_length and lvc_panic_text read statics: safe on a trapped instance
      const n = this.exports.lvc_panic_length();
      this.dead = (n >= 0 ? this.string(this.exports.lvc_panic_text(), n) : 'the engine trapped: ' + e.message) +
        ' (the engine stopped: restart it, or reload the page)';
      this.onDead?.(this.dead);
      throw new LiveChartsError(this.dead, { dead: true });
    }
  }

  /** Calls an export that returns -1 on failure (lvc_text has the error), and throws that error. */
  check(name, ...args) {
    const r = this.call(name, ...args);
    if (r < 0) throw new LiveChartsError(this.lastText());
    return r;
  }

  // ------------------------------------------------------------------ imports: the engine's host

  /** The engine's imports (module "lvcjs"): the text host's four questions and the clocks. */
  imports() {
    const text = this.text;
    const clock = this.clock;
    return {
      lvc_js_default_family: (buffer, capacity) => {
        const s = text.defaultFamily();
        const n = Math.min(s.length, capacity);
        const h = this.heap().u16;
        for (let i = 0; i < n; i++) h[(buffer >> 1) + i] = s.charCodeAt(i);
        return n;
      },
      lvc_js_font_metrics: (family, length, weight, slant, out) => {
        const m = text.metrics(this.string(family, length), weight, slant);
        const f = this.heap().f32;
        for (let i = 0; i < 5; i++) f[(out >> 2) + i] = m[i];
      },
      lvc_js_shape: (family, length, weight, slant, s, sLength, out, capacity) => {
        const a = text.shape(this.string(family, length), weight, slant, this.string(s, sLength));
        const n = Math.min(a.length, capacity);
        const h = this.heap().i32;
        for (let i = 0; i < n; i++) h[(out >> 2) + i] = a[i];
        return n;
      },
      lvc_js_has_family: (family, length) => (text.hasFamily(this.string(family, length)) ? 1 : 0),
      lvc_js_now: () => clock.now(),
      lvc_js_local_now: () => clock.localNow(),
    };
  }
}
