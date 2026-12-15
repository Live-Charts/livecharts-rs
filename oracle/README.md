# The oracle (C#)

The oracle runs **LiveCharts itself** on every spec of the conformance corpus (`corpus/`). It writes the reference
outputs that the Rust engine must reproduce float for float. It is the only judge of "same output".

| path | what |
|---|---|
| `../external/LiveCharts2` | LiveCharts, a git submodule pinned at `e7c930a5e` (the commit the spike's engines were built and measured on; the `2.2.0` tag is on a release branch that lacks the treemap and sankey charts the corpus uses). Bumped only on purpose, in its own pull request |
| `Shim/SkiaSharp.Recording` | a managed stand-in for the SkiaSharp API that LiveCharts' SkiaSharpView uses: every canvas call becomes a buffer v2 command (`spec/BUFFER.md`). Contains ports of parts of Skia (BSD-3) and SkiaSharp's managed code (MIT), see `Shim/THIRD-PARTY-NOTICES.md` |
| `Shim/LiveChartsCore.SkiaSharpView.Recorded` | LiveCharts' own `LiveChartsCore.SkiaSharpView` sources, unchanged, compiled against the shim |
| `Shim/Painter` | replays a buffer on a real SkiaSharp canvas (the PNGs), and the oracle's text source (`FontFiles.cs`) |
| `LiveChartsSpec` | the JSON spec loader, with its generated accessor table (no runtime reflection) |
| `Host` | the chart controls of the spike's browser engine (LiveCharts' shared control code + the views), without the wasm exports |
| `Oracle` | the CLI: the conformance driver, the text table, the reference writer, the .NET benchmark, the formatting table (`oracle formats`, `FormatTable.cs`) |
| `fonts` | Open Sans 3.003 (SIL Open Font License 1.1, `fonts/OFL.txt`) |
| `skip.tsv` | suites the oracle does not run yet, with the reason |

## Run

```sh
git submodule update --init
dotnet build oracle/Oracle/Oracle.csproj -c Release
dotnet oracle/Oracle/bin/Release/net10.0/oracle.dll references --out artifacts/references \
    --pin "$(git rev-parse HEAD:external/LiveCharts2)" --png
diff references/manifest.tsv artifacts/references/manifest.tsv   # empty: the references did not change
```

It needs the .NET 10 SDK. A full run takes about 10 seconds after the build: 142 specs, 446 suites, 7,559
frames. `--png` also paints the settled and hover frames to `artifacts/references/png/`. Name specs
(`samples/Lines.Basic`) to run only those.

## What a reference is

For every spec `<folder>/<Group>.<Name>`:

- `<spec>.frames`: the floats of every frame. Per frame: the key as a .NET `BinaryWriter` string (7-bit encoded
  UTF-8 length, then the bytes), an `int32` float count, then the `float32` values, all little endian. A count of 0
  means the engine had nothing to draw: the chart did not change since its previous frame.
- `<spec>.json`: the driver's inputs (the resolved animation schedule, the settled pointer), and per suite its
  error or `null`, its log, and each frame's key, float count and SHA-256.

For the whole corpus:

- `text.json`: the text-measure table (below).
- `manifest.tsv`: one line per spec and suite: status, frame count, float count, and a hash of all of it (the
  schedule included). **This is the only generated file that is committed** (`references/manifest.tsv`).

Three suites per spec, and a fourth for the specs with `test.steps`, each a fresh document:

| suite | what | frames |
|---|---|---|
| `settled` | animations off, the final state (with the spec's `test.pointer` if it has one) | `settled.c<chart>` |
| `hover` | the same with the pointer at the center of every chart: tooltips, hover states (the hover pipeline only: no crosshair, see `steps`) | `hover.c<chart>` |
| `anim` | animations on, the controlled clock: the intro (0 to 1200 ms, every 50 ms), or the spec's `test.animation` block with its events | `anim.c<chart>.t<ms>` |
| `steps` | the dynamic test's steps (`test.steps`, SPEC.md 5b) as a host forwards them: pointer input through the chart's own handlers and the spec's events (which run its `on` behaviors), the update operations, reattaching the charts; animations on, the controlled clock | `steps.c<chart>.t<ms>` |

## The conformance driver

Both engines make exactly these calls, in this order (`Oracle/Conformance.cs`, `crates/conformance/src/drive.rs`).
Every step is synchronous. LiveCharts' update throttle (50 ms of real time, then a measure on a pool thread) is
pushed out to a day so it never runs, and the driver measures where a live control's throttled update would. A
map's forced updates (`Update` with `Throttling = false`: `CenterLongitude`, `CenterLatitude`, `RotateTo`, and a
validated frame while the globe rotates) skip the throttle and measure at once on a pool thread; the oracle gives
each map an update throttler whose action does nothing (`Internals.DropForcedUpdates`, before the spec is applied),
so a map measures only where the driver measures it. The
oracle checks that every measure was one it asked for: a measure from anywhere else would run at an arbitrary clock
time, and the suite fails instead.

All suites: the clock is controlled (`CoreMotionCanvas.DebugElapsedMilliseconds`, the clock of LiveCharts' own
animation tests). The spec is loaded without its `test` blocks, every chart is resized to 900 x 600, and every chart
is measured once, in spec order.

- `settled` / `hover`: clock 0, animations off. Load, resize, measure. Then a pointer move with the hover pipeline on
  every chart (`hover`: at 450, 300; `settled`: only at the spec's `test.pointer`). Then one frame per chart.
- `anim`: clock 0, animations on. Load, resize, measure. Then for each frame time `t` (from, to, step):
  1. every event with `at <= t`, in order: clock = `at`; apply its operations one by one (an operation the oracle
     rejects is logged and skipped on both sides); a click is a hover at the point and the engine's pointer
     events (move, down, up) on the first chart; every chart measures once; a move is a hover on every chart; after
     a click, the first chart is hovered again at the point;
  2. clock = `t`; one frame per chart. A globe that is still rotating measures again after its frame.

- `steps`: clock 0, animations on. Load, resize, measure. The schedule (`steps` in the reference): step k runs at
  1000 ms, each later step `wait` ms (500 by default) after the previous one, and a frame is recorded every 50 ms
  until 1000 ms after the last step. At a step, with the clock frozen there:
  1. its pointer input, on its chart (`chart`: an id or an index, the first chart by default), one gesture at a time:
     a click is move, down, up; a move is a move; a drag is move, down, a move with the button down to each later
     point, up at the last one (`"button": "secondary"` presses the secondary button, which starts a zooming
     section); a wheel step zooms at a point (the view's `Wheel`: `Zoom` in or out by the sign of deltaY, when the
     zoom mode zooms); a pinch step zooms by a scale (`Zoom` with `DefinedByScaleFactor`, as the MAUI and WinUI views
     forward a pinch); a leave is `InvokePointerLeft`. A move, a down and an up run the chart's own handler
     (`InvokePointerMove` draws the crosshairs, `InvokePointerDown` raises `DataPointerDown`, a pressed move pans or
     grows a zooming section), then the pipeline that handler asked its throttler for, synchronously (the hover, or
     panning: both throttlers are pushed out to a day, as the update throttler is; the driver runs a pipeline only
     when the throttler was called), then the spec's pointer event (`Runtime.Pointer`, which runs the spec's `on`
     behaviors). A wheel, a pinch and a leave raise no spec event;
  2. its update operations (an operation the oracle rejects is logged and skipped on both sides);
  3. `"reattach": true`: every chart leaves the view and comes back (`Unload`, `Load`);
  4. every chart measures once.

  A zoom (wheel or pinch) debounces `FitAllOnZoom` for 300 ms of real time (`_zoommingDebouncer`, then a pool
  thread). The oracle gives each cartesian chart a debouncer whose timer waits a day
  (`Internals.PushOutZoomDebouncer`); 300 ms after a step that left a fit waiting, before that time's frame, the
  driver sets the clock there, runs the fit, and measures the charts whose update it requested (its own, and another
  chart's whose axis shares the limits), in spec order.

  The sample side of a step (`ref`) belongs to the spike's side-by-side test and is not run.

The animation suites' placeholders (`$ref…`, `$vm…`) are resolved once by the oracle, with a generator seeded by the
spec's text (`RefResolver.cs`, from the spike). The resolved operations are in the reference, so the Rust runner
replays them as they are.

## Text: one table, answered by both engines

Text layout must be deterministic and identical for both engines, independent of the machine's fonts.

- The engines ask a text backend five questions: the default family, whether a family exists, the metrics of a
  family/weight/slant at 2048 px, the advances of a string at 512 px (one per code point, kerning on the pair's
  first), and a string's width at a size. These are the questions the spike's browser engine asks the page
  (`JsTextBackend`, the `lvc_js_*` imports). The Rust slice already asks them through its host interface
  (`crates/livecharts-core/src/host.rs`).
- The oracle answers them from **font files** (Open Sans, `fonts/`), measured with real SkiaSharp 2.88.9 and
  HarfBuzzSharp 7.3.0.3 (`Shim/Painter/FontFiles.cs`). Every question and answer goes into `text.json`.
- The Rust conformance runner answers **only from that table**. A question the table does not have fails the
  suite, because it means the engines asked different questions, so they diverged.
- Production text comes from the host's backend (the browser's canvas, the OS font system). Conformance tests the
  engine's logic on fixed answers. It does not test font rendering.

Why this design. The other option was to port the text measurement to Rust and run it in both engines. That would
bundle a shaper in the engine and test the fonts instead of LiveCharts. The table keeps the engine free of font
code, and it makes a divergence visible as a missing question.

The table is one file for the whole corpus, not one per spec. Both engines cache text answers across charts, so
the set of questions a spec asks depends on what ran before it. Any answer in the table is the true answer for its
question.

## Storage: generated in CI, not committed

| | size |
|---|---:|
| all references (142 specs, 446 suites, 7,559 frames) | 81 MB raw (`perf/Lines.10k` alone is 38 MB) |
| compressed | 22 MB gzip -9, 8.5 MB zstd -19 |
| the PNGs (`--png`, settled and hover) | 12 MB |
| `manifest.tsv` (committed) | 26 KB |

The references are regenerated in CI: about 10 seconds after a 1 to 2 minute build. They are cached by a key made
of the LiveCharts pin, the oracle's sources, the fonts and the corpus. Committing them would add tens of MB of
binary history on every LiveCharts bump and every corpus change, with no review value: nobody reads floats in a
diff. The committed `references/manifest.tsv` gives reviewers the part they can read. A change to a spec's
references shows up as a changed line (frames, floats, hash) in the pull request. CI fails when the generated
manifest differs from the committed one, and uploads the new manifest and the references as artifacts.

## Determinism

- Three runs in a row give identical manifests. The references are produced on CI's `ubuntu-24.04` (x64). The
  committed manifest comes from there. Other platforms can differ in the last bits of `libm` functions.
- The references are produced by the JIT build. The NativeAOT build (`-p:OracleAot=true -r linux-x64`, used for
  the benchmark) gives the same manifest except one suite: `animation/General.DrawOnCanvas` anim, where 11 frames of
  a bounce easing differ in the last bits.
- `skip.tsv` lists the suites the driver cannot produce deterministically yet (none since step 12, whose chart
  targeting made dynamic/General.Scrollable's drags deterministic). They are recorded as skipped and reported as
  oracle errors, never as passes.
