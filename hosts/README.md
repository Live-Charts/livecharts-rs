# Hosts on .NET

.NET hosts of the native library (`lvc.h`, `crates/livecharts-native`). An experiment (step 13 of `PLAN.md`): none
of these projects is packaged or published.

| project | what it is |
|---|---|
| `dotnet/LiveChartsRs.Native` | the .NET binding of `lvc.h` (net8.0, `LibraryImport`, AOT-compatible) |
| `dotnet/LiveChartsRs.Native.Conformance` | the corpus through the binding, bit for bit, plus the binding's own checks |
| `win2d/LiveChartsRs.Win2D` | a Win2D painter for buffer v2, a DirectWrite text host and a WinUI chart control |
| `win2d/LiveChartsRs.Win2D.Smoke` | a headless test of the painter on a software Direct3D device |
| `win2d/LiveChartsRs.Win2D.Sample` | a small WinUI 3 app on the control |

`dotnet-wasm` is a different experiment: LiveCharts (C#) itself as a wasm module behind the same exports as the
wasm build, for the comparison with it (`dotnet-wasm/README.md`).

CI: `.github/workflows/win2d.yml` (the binding on Windows and Linux, the Win2D projects on Windows).

## Building

The projects load `lvc` (`lvc.dll`, `liblvc.so`, `liblvc.dylib`) from their output folder; the build copies it
from `target/native/` (the `native` profile), or from `-p:LvcNativeDir=<folder>`. The binding does not need the
library's Skia painter (`--features skia`): the Win2D host paints the buffer itself.

```sh
cargo build -p livecharts-native --profile native
dotnet run --project hosts/dotnet/LiveChartsRs.Native.Conformance -c Release -- \
  --references artifacts/references --corpus corpus --world artifacts/references/world.geojson
```

The Win2D projects need Windows (they build on other systems with `-p:EnableWindowsTargeting=true`, except the
app's resources). The sample app is unpackaged, x64 or ARM64:

```sh
dotnet build hosts/win2d/LiveChartsRs.Win2D.Sample -c Release -p:Platform=x64 -p:WorldGeoJson=<world.geojson>
```

The world map is LiveCharts' GeoJSON, not part of this repository. `WorldGeoJson` defaults to the copy in the
`external/LiveCharts2` submodule; without it the map page says the map is missing.

## The binding (`LiveChartsRs.Native`)

A thin layer: `NativeMethods` declares every function of `lvc.h` (API 0.2) with blittable types, and the classes
over it only add what .NET needs.

- `Lvc.Initialize(LvcOptions)` checks the API version, installs the text host, the event and log callbacks. Every
  status other than `LVC_OK` throws `LvcException` with the status and `lvc_last_error`.
- `LvcDocument` owns an `lvc_document` through a `SafeHandle`; `LvcChart` is a view of a chart of its document
  (charts are owned by the document, so they are not disposable). After `Dispose`, every call throws
  `ObjectDisposedException` before reaching the library.
- Events arrive on `LvcDocument.EventRaised`, either from the library's callback or from `Lvc.PollEvents()`.
- Host functions (`Lvc.RegisterFunction`) and the text host (`ITextHost`) are called back through
  `UnmanagedCallersOnly` functions; an exception thrown by them becomes a failing status in the library, never an
  exception crossing native frames.
- `LvcChart.Buffer` is a `ReadOnlySpan<float>` over the library's frame (valid until the next call on the chart);
  `CopyBuffer` copies it.

## The Win2D host (`LiveChartsRs.Win2D`)

- **`Win2DBufferPainter`** replays a buffer v2 frame (`spec/BUFFER.md`) on a `CanvasDrawingSession`, in device
  pixels at a given scale: the matrix and save stack, clips as layers, paths rebuilt with SkPath's rules (`SkPath`, a
  port of the web package's painter), strokes (hairlines, caps, joins, dashes, the corner effect), gradients, the
  color filter, image filters (drop shadow, blur) through Win2D effects, and text as DirectWrite glyph runs at the
  positions the engine recorded, with font fallback. What Win2D cannot draw as Skia does (blend modes other than
  source-over, source, plus and clear; perspective) is approximated and counted (`Approximations`).
- **`DWriteTextHost`** is the engine's text host on DirectWrite: the default family (Segoe UI), font metrics from
  the face's design units, and advances from `CanvasTextAnalyzer` shaping at 512 px, mapped back to code points.
  `Win2DFonts` gives the painter the same faces.
- **`ChartView`** is a WinUI `UserControl` over a `CanvasControl`. The library runs on its real clock: the control
  calls `lvc_chart_frame` once per `CompositionTarget.Rendering` tick while the chart animates or has an update
  pending (the 50 ms throttle and the 300 ms zoom fit run inside it), and stops the loop when the chart is idle. It
  resizes the chart in DIPs with the XAML root's rasterization scale, paints at the control's DPI, and forwards the
  pointer (move, down, up, leave, the wheel, and the pinch from manipulation events).

## The smoke test (`LiveChartsRs.Win2D.Smoke`)

Records a list of corpus specs (settled, plus a hover on three) with a frozen clock, then paints each frame into a
`CanvasRenderTarget` on a software `CanvasDevice` at scale 1 and 2, twice. It fails when a frame is blank, when the
pixels or the buffers differ between the two runs, or (with `--references`) when a buffer differs from the
reference. With `--text table --fonts oracle/fonts` the text comes from the oracle's table and its Open Sans files,
so the PNGs can be compared with the oracle's (`references --png`): the report lists the differing pixels; it does
not gate. `--text dwrite` uses the DirectWrite text host, as an app does.

The Direct3D device needs a desktop session: run it from a console or a CI runner, not from a remote shell
without one (`DXGI_ERROR_NOT_CURRENTLY_AVAILABLE`).
