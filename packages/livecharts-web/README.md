# livecharts-web

> **Experimental.** Part of [livecharts-rs](../../README.md), an experiment. Not published to npm, not an official
> LiveCharts release; the API may change or go away.

The livecharts-rs engine (a Rust port of the LiveCharts core, compiled to wasm) in the browser. It loads a JSON spec
([spec/SPEC.md](../../spec/SPEC.md)), measures and animates the chart, and records each frame as a drawing-command
buffer ([spec/BUFFER.md](../../spec/BUFFER.md)) that a Canvas 2D painter replays on a `<canvas>`.

```js
import { createEngine, mount } from 'livecharts-web';

const engine = await createEngine();
const doc = await engine.load({ series: [{ type: 'line', id: 'sales', values: [3, 1, 4, 1, 5] }] });
mount(doc.charts[0], document.querySelector('canvas'));   // sized to the canvas, HiDPI, pointer input

doc.apply({ op: 'append', target: 'sales', values: [9] }); // SPEC.md 5a: { ok, result } or { ok: false, error }
doc.on('dataPointerDown', e => console.log(e.chart, e));   // SPEC.md 5b
```

Or in one call: `await render(canvas, spec)`. The [demo](demo/index.html) shows a live line chart, columns, a pie
and the world map.

## Build

```bash
cargo build --release --target wasm32-unknown-unknown -p livecharts-wasm   # the engine
cd packages/livecharts-web
npm run build      # dist/livecharts.wasm and dist/world.geojson (from the LiveCharts submodule)
npm run demo       # serves the repository: http://127.0.0.1:8780/packages/livecharts-web/demo/
```

`npm pack` makes the package (`private` keeps it from being published by accident).

## The API

The types are in [index.d.ts](index.d.ts). Sizes and coordinates are CSS pixels.

| | |
|---|---|
| `createEngine(options)` | compiles and starts the engine. `wasm` (default `dist/livecharts.wasm` next to the package), `text` (the text host, default `browserText()`), `worldMap` (a URL or a function; `null`: never), `scheduler` (`"animationFrame"` or `"manual"`) |
| `engine.load(spec, {animations, maps})` | a `Document`; a map chart that shows the world map fetches it first, once. `loadSync` fetches nothing |
| `engine.registerMap(name, geojson)` | a map a spec's `activeMap` names (`"world"` is the default map) |
| `engine.setClock(ms)` | freezes LiveCharts' animation clock at `ms` for every chart (frame by frame: tests, video); `null` is real time |
| `engine.on('error', f)`, `engine.dead`, `engine.restart()` | a panic in the engine (below) |
| `doc.charts`, `doc.chart(idOrIndex)` | one chart, or one per entry of a layout's `"charts"` |
| `doc.apply(ops)` | update operations; never throws for a rejected operation |
| `doc.on(event, f)`, `doc.events()` | events, pushed to subscribers after each engine call, or polled |
| `doc.remove()` | |
| `chart.resize(w, h)`, `chart.pointer(kind, x, y, value)` | `kind`: `move`, `down`, `up`, `leave`, `wheel` (`value` = deltaY), `pinch` (`value` = scale); `down`/`up` take the button (2 = secondary) |
| `chart.measure()`, `chart.frame()`, `chart.pending`, `chart.zoomFit()`, `chart.zoomFitPending` | for hosts that drive the engine themselves |
| `mount(chart, canvas, {dpr, size, interactive})` | a `View`: the canvas' size (ResizeObserver) at `devicePixelRatio` device pixels per CSS pixel (followed when it changes), its pointer input (a two-finger touch is a pinch), a repaint on every new frame. `view.unmount()` detaches the chart (LiveCharts' Unload) |
| `paint(ctx, frame, dpr)`, `Painter` | the Canvas 2D painter alone |
| `browserText()`, `cssFont()` | the text backend alone |

### What runs by itself

What LiveCharts runs on timers, the engine runs on the page's animation frames (scheduler `"animationFrame"`):

- **The update throttle** (LiveCharts' `ActionThrottler`, 50 ms): a chart with an update pending (a load, an apply, a
  resize, input that changed it) is measured on the first frame 50 ms after the first request.
- **The draw loop**: on each frame every mounted chart's frame is taken, and painted when it changed. The loop stops
  when nothing changed and nothing is pending; any call starts it again.
- **The zoom's fit** (`ActionDebouncer`, 300 ms after the last wheel or pinch that left a fit waiting).
- **Events** are drained after every engine call and handed to the document's subscribers, after the call
  returned, so a handler may call the engine. A document without subscribers keeps its events (the newest 4,096)
  for `doc.events()`.

With `scheduler: "manual"` nothing runs by itself: the host calls `measure`, `frame` and `zoomFit`.

### Text

The engine lays text out with the page's fonts: the text backend (`src/text.js`) answers the engine's questions
(the default family, whether a family exists, font metrics, advances per code point) with
`CanvasRenderingContext2D.measureText`, and the painter draws every run with the same CSS font string. It is the
engine's text host: a page can pass its own (`createEngine({ text })`), as the conformance test passes the oracle's
recorded table.

### The world map

The world map (LiveCharts' built-in GeoJSON) is not in the wasm: it is `dist/world.geojson`, fetched the first time
a map chart that shows it is loaded (178 KB, 38.5 KB brotli). Other maps are registered by the page
(`registerMap`).

### When the engine panics

wasm cannot unwind, so a panic in the engine traps the instance. Every export is called through a guard: the trap
becomes a `LiveChartsError` with `dead: true` and the panic's message (the engine records it before the trap), the
engine's `error` event fires once, the draw loop stops, and every later call throws the same error without entering
the instance (`apply` returns `{ ok: false, error }`). `engine.restart()` starts a new instance from the compiled
module: the registered maps are registered again and the clock is kept; the old documents are gone, so the page
loads them again.

## Tests

All run in CI (`.github/workflows/wasm.yml`):

- **Conformance through the wasm build** (`test/conformance.mjs`): every suite of the corpus, driven through this
  package as the native runner drives it, with the oracle's recorded text table as the text host; every frame must
  equal the reference bit for bit. It also checks the tight-bounds table through the wasm build: a few random arc
  paths differ in the last bits there, because the wasm build's sin, cos, tan and atan2 come from Rust's libm, not
  glibc (`test/tightbounds-wasm.tsv` lists them; no corpus path is among them).
- **Unit tests** (`test/unit.mjs`): the API, the throttle, the zoom's fit, the lazy world map, a panic and a restart.
- **A headless-browser smoke test** (`test/smoke.mjs`, Playwright and Chromium at deviceScaleFactor 2): a line
  chart, columns, a pie, a polar chart and the world map, a hover and a wheel zoom; each picture must be painted, at
  the device-pixel size, and stable. The screenshots are a CI artifact. Pixels are not compared with Skia (Canvas 2D
  anti-aliases differently).
- **Size budgets** (`test/size.mjs`, `test/size-budgets.json`).

## Size budgets

Bytes, raw and brotli (quality 11, window 24, Node's zlib), with some headroom over the sizes when the package was
added (the same on macOS and in CI):

| asset | raw | budget | brotli | budget |
|---|---:|---:|---:|---:|
| `livecharts.wasm` | 1,081,859 | 1,140,000 | 320,525 | 336,000 |
| the JS (`src/*.js`: runtime, scheduler, view, text, painter; not minified) | 127,002 | 135,000 | 33,901 | 36,000 |
| `world.geojson` (loaded only with a map) | 178,383 | 180,000 | 38,517 | 40,000 |

A page without a map loads 354.4 KB brotli, one with a map 392.9 KB. CI fails when an asset is over its budget. A
budget is raised on purpose, with the reason in the pull request.
