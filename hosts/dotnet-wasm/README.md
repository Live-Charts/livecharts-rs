# LiveCharts (C#) as a wasm module

LiveCharts itself (the C# library at the pinned commit, `external/LiveCharts2`), compiled to WebAssembly with
NativeAOT-LLVM, behind the same exports as this repository's wasm build (`crates/livecharts-wasm`). It exists to
compare the two engines like for like: the same JS package (`packages/livecharts-web`) drives either module, the
conformance driver runs both against the same references, and the report's size table uses its numbers
(`DOTNET_WASM` in `crates/conformance/src/report.rs`). It is not packaged or published.

What is in the module:

- the oracle's engine host (`oracle/Host`: the spec loader, LiveCharts' chart controls, the recorded SkiaSharpView)
  and its hooks (`oracle/Oracle/Internals.cs`), driven the way the oracle drives them;
- `Exports.cs`: the `lvc_*` functions with the Rust build's signatures (strings as UTF-16 pointer + length, results
  through `lvc_text`, `lvc_buffer` and `lvc_pending_list`, -1 on failure with the message in `lvc_text`);
  `-p:LvcConformance=true` adds the conformance driver's `lvc_test_*` exports;
- `JsTextBackend.cs`: LiveCharts' text measured by the page, through the four functions the Rust build imports
  from `lvcjs` (`lvc_js_default_family`, `lvc_js_font_metrics`, `lvc_js_shape`, `lvc_js_has_family`).
  NativeAOT-LLVM links through Emscripten, so they come in through a JS library (`lvcjs.lib.js`) that forwards to
  `Module.lvcjs`. The C# build reads its clocks itself (it does not import `lvc_js_now` or `lvc_js_local_now`).

## Building

NativeAOT-LLVM is experimental: it builds on a Windows or Linux x64 host, with the packages from the
`dotnet-experimental` feed (`nuget.config`) and Emscripten 3.1.56 (the version that ILCompiler.LLVM
10.0.0-rc.1.26357.1 is built with).

```sh
git clone https://github.com/emscripten-core/emsdk.git
emsdk/emsdk install 3.1.56
emsdk/emsdk activate 3.1.56
source emsdk/emsdk_env.sh          # emsdk\emsdk_env.bat on Windows

git submodule update --init external/LiveCharts2
dotnet publish hosts/dotnet-wasm/LiveChartsWasm.csproj -c Release -r browser-wasm \
  -p:MSBuildEnableWorkloadResolver=false -o out/dotnet-wasm
```

The resolver switch has to be on the command line: without it the `net8.0` projects the build references ask for
a wasm workload that this build does not use. The output is `LiveChartsWasm.wasm` and its Emscripten glue,
`LiveChartsWasm.js`.

The build is size-optimized: `OptimizationPreference=Size`, `StackTraceSupport=false`, native wasm exception
handling, invariant globalization, trimmed, and `emcc -Oz` at link time (wasm-opt on the module and a minified
glue). LiveCharts' embedded world map is dropped (`NoWorldMap.xml`): the page registers the map, as it does for the
Rust build. `-p:LvcNoWorldMap=false` keeps it, and `-p:LvcEmccOz=false` links without `-Oz`.

## Running the conformance driver on it

Publish with `-p:LvcConformance=true`, generate the references (`oracle/README.md`), then:

```sh
node packages/livecharts-web/test/conformance.mjs --engine dotnet \
  --wasm out/dotnet-wasm/LiveChartsWasm.wasm --glue out/dotnet-wasm/LiveChartsWasm.js \
  --references artifacts/references --tight-bounds conformance/tightbounds.tsv
```

`packages/livecharts-web/test/dotnet-runtime.mjs` starts the module through its glue (the compiled module goes in
through `Module.instantiateWasm`, the text host through `Module.lvcjs`) and hands the engine the glue's `_lvc_*`
functions and heap.

Known difference: `animation/General.DrawOnCanvas` differs by 1 to 2 ulp in the frames where its `bounceOut`
easing runs. LiveCharts computes the easing's constant in a static initializer (`1f / s_b1 / s_b1`, 7.5625 in
`float`). NativeAOT runs that initializer at compile time and keeps 7.5624995, the result of the same division in
`double`. The same expression computed at run time in the module gives 7.5625.

## Sizes

`conformance size --wasm <wasm> --glue <glue js>` measures a build as CI measures the Rust one (raw, and
`brotli -q 11`). `DOTNET_WASM` in `crates/conformance/src/report.rs` holds the current numbers. CI does not
rebuild this module, so those numbers are refreshed by hand when the pin moves.
