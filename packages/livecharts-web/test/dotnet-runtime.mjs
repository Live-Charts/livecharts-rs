// The C# wasm build (hosts/dotnet-wasm: LiveCharts itself, NativeAOT-LLVM) as a Runtime of this package: it has the
// Rust build's exports (lvc_*), so the same engine.js and the same conformance driver run it. NativeAOT-LLVM links
// through Emscripten, so the module starts through its glue (LiveChartsWasm.js), not a bare
// WebAssembly.instantiate: the glue builds the imports (the runtime's own, and the text host's four functions,
// which hosts/dotnet-wasm/lvcjs.lib.js forwards to Module.lvcjs) and initializes the runtime. The exports are read
// from the glue's Module (_lvc_*, HEAPU8): an optimized link (emcc -Oz) minifies the wasm's own export names.
//
//   const engine = await createEngine({ wasm, text, runtime: dotnetRuntime('path/to/LiveChartsWasm.js') });

import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { Runtime } from '../src/runtime.js';

/** A runtime factory for createEngine's `runtime` option: the C# build, started through its Emscripten glue. */
export function dotnetRuntime(gluePath) {
  const file = path.resolve(gluePath);
  const glue = readFileSync(file, 'utf8');
  const require = createRequire(file);
  // the glue is a classic script: it reads `Module` from its scope and uses Node's require for its Node branch
  const start = new Function('Module', 'require', '__filename', '__dirname', glue);
  return (module, text, clock) => new DotnetRuntime(module, text, clock, Module => start(Module, require, file, path.dirname(file)));
}

class DotnetRuntime extends Runtime {
  #start;

  constructor(module, text, clock, start) {
    super(module, text, clock);
    this.#start = start;
  }

  async instantiate() {
    const Module = {
      lvcjs: this.imports(),
      // the compiled module the engine was given, instead of the glue fetching LiveChartsWasm.wasm
      instantiateWasm: (imports, success) => {
        WebAssembly.instantiate(this.module, imports).then(i => success(i, this.module), e => Module.onAbort(e));
        return {};
      },
      print: s => console.log(s),
      printErr: s => console.error(s),
    };
    await new Promise((resolve, reject) => {
      Module.onRuntimeInitialized = resolve;
      Module.onAbort = reason => reject(new Error(`the C# engine aborted: ${reason}`));
      this.#start(Module);
    });
    // the views are the glue's: it renews them when the heap grows
    const exports = { memory: { get buffer() { return Module.HEAPU8.buffer; } } };
    for (const key of Object.keys(Module)) {
      if (key.startsWith('_lvc_') && typeof Module[key] === 'function') exports[key.slice(1)] = Module[key];
    }
    this.exports = exports;
    return this;
  }
}
