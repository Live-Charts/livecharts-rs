# Plan: porting the LiveCharts core to Rust

This is the roadmap of livecharts-rs, an experiment (see [README.md](README.md)). The port goes in steps. Each step
is one pull request, or a few. The pull requests are **stacked**: each one's base is the previous one's branch, so a
reviewer sees only that step's change. Nothing is merged until it is reviewed.

## Rules for every step

- **Judged by tests only.** A step is done when the specs it lists pass the conformance runner. Passing means the
  Rust engine's drawing commands equal the oracle's references float for float, for the settled frame and for every
  animation frame (`corpus/`, `references/`). A spec that the engine cannot load yet fails with an explicit "not
  ported yet". The runner tracks it as *expected unsupported*, so progress shows in every pull request.
- **No regressions.** A spec that passed before a step must still pass after it. A spec that the runner lists as
  expected unsupported but that now passes must be moved out of that list in the same pull request. Then the table
  shows the gain.
- **Port, don't redesign.** The Rust code follows the C# code: the same float types, the same operation order and
  the same quirks. Implicit .NET behavior is reproduced too (`HashSet` enumeration order, numeric formatting).
  A redesign would lose the 1:1 mapping that makes parity checkable. Optimizations come after parity, as their own
  pull requests, with the same tests.
- **Port from the C# sources** of the pinned LiveCharts commit (`external/LiveCharts2`). The FerroUI project has
  an independent MIT port (`ferroui-livecharts`). It may be read as a reference, with attribution in NOTICE. It is
  not copied.
- **Memory and speed are reported, not only correctness.** Every pull request shows the time to first chart, the
  time per frame, allocations, peak memory and the wasm size. Each is compared with .NET (the oracle on the same
  specs) and with the base branch, behind a noise gate.
- **Commits**: one concept per commit (`feat(scope): …`, `fix(scope): …`, `test(scope): …`, `ci: …`, `docs: …`).
  Generated or reference files go in their own commit, marked as generated. Pushed branches are never force-pushed:
  fixes are new commits.
- **Every pull request description follows the template** (`.github/pull_request_template.md`). It has three
  tables: conformance before and after, performance, and memory and size. CI posts the same tables as a comment.
- **Bumping LiveCharts** (the submodule) is its own pull request. It regenerates the references and shows which
  frames changed, before any Rust change.

## Foundation (stacked pull requests 1 to 3)

| # | pull request | what |
|---|---|---|
| 1 | contracts | the JSON spec (`spec/SPEC.md`, including the formatting tiers), the JSON Schema and its validation test, the drawing-command buffer (`spec/BUFFER.md`), the C API (`spec/include/lvc.h`, `spec/CAPI.md`), and the conformance corpus (`corpus/`) |
| 2 | the oracle (C#) | LiveCharts pinned as a submodule. The spec loader, the recording SkiaSharp shim and the recompiled SkiaSharpView. A CLI `oracle` that writes, for every spec, the settled frame, every animation frame on the controlled clock, the text-measure table, and PNGs. CI builds it and verifies the references |
| 3 | Rust core foundation | the cargo workspace (core and wasm crates) with the spike's slice (cartesian line and column, bit-exact), the conformance runner, the benchmark and memory report, CI with the PR comment, and the PR template |

Step 0 is the slice that pull request 3 brings. Specs (18): `samples/Lines.Basic`, `samples/Bars.Basic`, `samples/Lines.AutoUpdate`, `samples/Bars.AutoUpdate`, `samples/Bars.Spacing`, `samples/Lines.Properties`, `samples/Lines.Straight`, `samples/General.MultiThreading`, `samples/General.MultiThreading2`, `samples/VisualTest.Tabs`, `samples/VisualTest.DataTemplate`, `dynamic/Lines.AutoUpdate`, `dynamic/Lines.Properties`, `animation/Lines.AutoUpdate`, `animation/Bars.AutoUpdate`, `animation/Lines.Properties`, `perf/Lines.10k`, `perf/Columns.1k`.

## Steps

The spec lists are a first assignment, by the features each spec uses. A step may move a spec to a later step when
it needs a feature of that step. The pull request says why. Every spec of the corpus is in exactly one step.
The spec names are `<folder>/<Group>.<Name>` under `corpus/`.

### 1. Cartesian series: scatter, step lines, areas, stacked, layered, visibility

The rest of the cartesian series family that the step's specs can check: `ScatterSeries` (including bubbles),
`StepLineSeries`, line areas, `StackedAreaSeries`, `StackedStepAreaSeries`, `StackedColumnSeries` with stack groups,
layered and background bars, delayed animations, null points, user-defined types and the mapping, series
visibility, and the draw margin frame.
Specs (23): `samples/Scatter.Basic`, `samples/Scatter.Bubbles`, `samples/Scatter.AutoUpdate`, `samples/StepLines.Basic`, `samples/StepLines.Area`, `samples/StepLines.AutoUpdate`, `samples/StepLines.Properties`, `samples/Lines.Area`, `samples/Lines.Padding`, `samples/Lines.XY`, `samples/General.NullPoints`, `samples/General.UserDefinedTypes`, `samples/General.Visibility`, `samples/StackedArea.Basic`, `samples/StackedArea.StepArea`, `samples/Bars.Layered`, `samples/Bars.WithBackground`, `samples/Bars.DelayedAnimation`, `animation/Scatter.AutoUpdate`, `animation/StepLines.AutoUpdate`, `animation/StepLines.Properties`, `animation/Bars.DelayedAnimation`, `animation/General.Visibility`.

samples/General.UserDefinedTypes passes its animation suite in step 1. Its settled suite hovers a point
(`test.pointer`), so it passes with step 4.

Moved out of step 1 to the step whose features they also need (each also needs the step 1 series):
samples/StackedBars.Groups to step 2 (rotated axis labels), samples/General.RealTime to step 3 (date-time
points and axis, and a `now()` expression), and samples/StackedBars.Basic, samples/Bars.Waterfall,
samples/Bars.Gantt and samples/Lines.Range to step 4 (each hovers a point with a templated tooltip; some also
need axis names, a date-time axis or a labeler template). The range series (`rangeLine`, `rangeColumn`,
`rangeRow`) and the row series (`RowSeries`, `StackedRowSeries`) move with the specs that use them, since no step 1
spec can check them bit-exact.

### 2. Cartesian axes: options, scales, sections, separators, paints

Axis positions and colors, custom separator intervals, the logarithmic scale, date-time and time-span axes, named
labels, rotated labels, axis names, sub-separators and ticks, sections (`RectangularSection`), and dashed strokes in
the recorder (resources: path effects).
Specs (14): `samples/StackedBars.Groups`, `samples/Axes.ColorsAndPosition`, `samples/Axes.CustomSeparatorsInterval`, `samples/Axes.DateTimeScaled`, `samples/Axes.TimeSpanScaled`, `samples/Axes.Logarithmic`, `samples/Axes.Style`, `samples/Axes.LabelsRotation`, `samples/Axes.NamedLabels`, `samples/General.Sections`, `samples/General.Sections2`, `samples/Design.StrokeDashArray`, `animation/Axes.ColorsAndPosition`, `animation/Axes.LabelsRotation`.

samples/Axes.LabelsRotation and samples/Axes.NamedLabels pass their animation suites in step 2. Their settled
suites hover a point (`test.pointer`), so they pass with step 4.

Moved out of step 2 to step 4, because both draw a legend in every frame (`legendPosition`): samples/Axes.Multiple
and samples/Design.LinearGradients. Multiple axes (`scalesXAt`/`scalesYAt`, the "axis" defaults) and linear
gradients (the shader resource) move with them, since no other step 2 spec can check them bit-exact.

Passing early: the settled and animation suites of samples/Axes.Paging, animation/Axes.Paging,
samples/Lines.Zoom, samples/StepLines.Zoom and samples/VisualTest.TwoChartsOneSeries (step 12), of
samples/Events.AddPointOnClick (step 8), the animation suite of samples/General.Tooltips and the settled suite of
animation/General.Tooltips (step 4) pass in step 2. They needed only axis updates, or chart keys that draw nothing
until the pointer moves (`zoomMode`, the tooltip paints and position). The specs stay in their steps for their
other suites.

### 3. Templates, expressions and the spec-defined formatting

The three decided tiers (SPEC.md, "Formatting and logic"): templates with the spec-defined format codes (`N`, `F`,
`P`, `C`, `D`, simple custom patterns, a fixed list of date patterns, invariant culture by default), frozen
expressions (`=…`), and the host-function hook (`@name`, error until a host registers it). This step also adds a
formatting conformance table: values crossed with format codes, with references from .NET, so every engine
implements the same subset.
Specs (3): `samples/Axes.LabelsFormat`, `samples/Axes.LabelsFormat2`, `samples/General.RealTime`.

The subset is now the contract in SPEC.md 4a (numbers, dates, time spans, the frozen expression functions with
their argument counts), the C# loader enforces it too (oracle/LiveChartsSpec/SpecFormat.cs), and
conformance/formatting.tsv (generated by `oracle formats`) checks every engine against it. samples/Axes.LabelsFormat
and samples/Axes.LabelsFormat2 pass their settled and animation suites in step 3 (they also needed the paint's
`fontFamily`); their hover suites hover a point (`test.pointer`), so they pass with step 4. samples/General.RealTime
passes its settled and animation suites (it also needed the axis `animationsSpeed`): its x axis draws no labels, so
`now()` is never evaluated there. Its hover suite stays skipped by the oracle (oracle/skip.tsv: the tooltip shows
`now()`); it moves to step 4, which needs the tooltip anyway and can make `now()` read the controlled clock (an
oracle change, so it adds references there). The C API for host functions is a proposal in `lvc.h`
(spec/CAPI.md, "Host functions"); the native library implements it in step 13.

### 4. Data labels, legends, tooltips, visual states

Data labels on every series kind so far, the legend and tooltip layouts (drawn templates: stack panels, labels,
geometries), the hover pipeline (`FindHoveredPointsBy`, tooltip throttling on the controlled clock), visual states
(hover styling) and crosshairs. The oracle's *hover* frames (pointer at the chart's center) start passing here.
The range series (`rangeLine`, `rangeColumn`, `rangeRow`) and the row series (`RowSeries`, `StackedRowSeries`)
come with their specs here, and so do multiple axes and linear gradients (moved from step 2 with their specs).
Specs (19): `samples/StackedBars.Basic`, `samples/Bars.Waterfall`, `samples/Bars.Gantt`, `samples/Lines.Range`, `samples/Axes.Multiple`, `samples/Design.LinearGradients`, `samples/Bars.RowsWithLabels`, `samples/Bars.Race`, `samples/General.Legends`, `samples/General.TemplatedLegends`, `samples/General.Tooltips`, `samples/General.ConditionalDraw`, `samples/General.MapPoints`, `samples/General.FirstChart`, `samples/Axes.Crosshairs`, `dynamic/Bars.Race`, `animation/Bars.Race`, `animation/General.Legends`, `animation/General.Tooltips`.

The step lands as two stacked pull requests. The first (4a) ports what draws without the pointer: the layouts
(stack, table, container), element paints and the full `BuildTransform`, the default legend (`SKDefaultLegend`) and
the spec's templated legend, the row, range bar and range line series, data labels on bars, multiple axes, keyed
series and linear gradients (the recorder now tracks the canvas matrix and clip, for the gradient's local clip
bounds). With it, samples/Axes.Multiple, samples/Design.LinearGradients, samples/Bars.RowsWithLabels,
samples/Bars.Race, samples/General.Legends, samples/General.TemplatedLegends, samples/General.MapPoints,
samples/General.FirstChart, dynamic/Bars.Race, animation/Bars.Race and animation/General.Legends pass their settled
and animation suites, and samples/StackedBars.Basic, samples/Bars.Waterfall, samples/Bars.Gantt and
samples/Lines.Range their animation suites (their settled suites hover a point). The second (4c) ports the hover
pipeline, the tooltips, visual states and crosshairs, and every hover suite.

4c: a pointer move runs `Chart.DrawToolTip` (the oracle's `Internals.MovePointer`): the hover areas of every series
kind so far, `FindHoveredPointsBy` with the finding strategies, the series' visual states (`OnPointerEnter`,
`OnPointerLeft`, the theme's Hover states and the spec's `visualStates`, with per-element drop shadows) and the
default tooltip (`SKDefaultTooltip`, `GetTooltipLocation`). The expressions' `now()` reads the controlled clock, in
the oracle and in the engine, so samples/General.RealTime's hover suite leaves `oracle/skip.tsv` and passes. Every
step 4 spec passes, and so does every hover suite of the cartesian specs that load (the specs of the later steps
included), and the settled suites that hover a point (samples/Axes.LabelsRotation, samples/Axes.NamedLabels,
samples/General.UserDefinedTypes, samples/Axes.LabelsFormat, samples/Axes.LabelsFormat2). The crosshair keys load, but no reference draws a
crosshair: only a measure after a pointer move draws one (`InvalidateCrosshair`), and the driver never measures
then. A measure that would draw one fails as not ported yet, until a spec checks it (step 12, with the pointer
events). Step 8 gave the oracle a suite that forwards pointer input through the chart's own handlers, and the
crosshairs were ported there.

Deferred, with reason: samples/General.TemplatedTooltips moves to step 11. Its tooltip template draws a
`variableSVGPathGeometry`, and an SVG path geometry needs the `SKPath.GetTightBounds` port of step 11.

### 4b. Rust-native architecture

Steps 1 to 4 port LiveCharts 1:1, so every line can be checked against the C#. After step 4 the core has the
cartesian chart, its axes, the formatting and the hover pipeline: enough of LiveCharts' structure to redesign it
once, before the other chart kinds are ported onto it. This step is the planned exception to "port, don't
redesign": the core is redesigned **subsystem by subsystem, one pull request each, and every pull request keeps
100% of the suites that passed before it** (the conformance runner is the safety net, as for the port). LiveCharts'
quirks stay as long as the oracle encodes them: the output does not change, only how the engine produces it.

- **Single ownership.** One `Engine` owns everything in arenas (slot maps) addressed by integer ids: charts,
  series, axes, geometries, paints. No `Rc`, no `RefCell`, no reference cycles; the borrow checker, not a runtime
  borrow, keeps the engine consistent.
- **Data-oriented animations.** The clock is read once per frame and the animated properties of a frame are advanced
  together, instead of one clock read per property read (LiveCharts' `Motion` getters).
- **Messages in, state out.** Hosts send messages (load, apply, pointer, resize, clock) and read state (frames,
  events, results); nothing calls back into the engine while it runs.
- **Fewer allocations per frame.** Reuse the buffers a frame needs (the paths, the text blobs, the recorder's
  scratch space). The Lines.10k benchmark (perf folder) shows the per-frame allocations as the cost to cut.

It also absorbs three safety items:
- the **re-entrancy guard** (step 3 adds the first one: an engine call from inside a host function returns "the
  engine is busy" instead of panicking; single ownership makes it structural);
- a **leak test in CI**: create, update and remove charts repeatedly, and check that memory returns to the
  baseline;
- **no panic crosses the C API**: every native export catches panics (`catch_unwind`) and returns an error status
  instead of aborting the host.

Steps 5 to 13 are then ported onto the new architecture, still checked float for float against the oracle.

Delivery: one stacked pull request per subsystem, each keeping every suite that passed before it.
- **4b1, the measurements first.** The leak test (`conformance leak`, conformance/README.md) and the ownership counts
  (`conformance ownership`), both in CI and in the report's fourth table, so every later pull request shows that it
  reduces or keeps memory. Baseline after step 4 (core + wasm): 274 `Rc`, 80 `RefCell`, 113 `Cell`, 1 `Weak`,
  13 `thread_local!` blocks; every benchmarked spec leaks when its document is removed (`Rc` cycles between paints
  and their geometries, and a table slot per load), listed in conformance/expected-leaks.tsv; the long-lived charts
  (data, series and pointer streams) return to their baseline once the chart forgets removed series.
- **4b2, the drawing layer.** Geometries, paints and segments in arenas addressed by ids.
- **4b3, series, points and visuals.**
- **4b4, charts and axes, and the engine as a value.** The thread-local engine and its `RefCell` become an explicit
  `Engine`, with a thin global only at the FFI edge. Done: `Engine` owns the documents and charts (handle tables,
  handles never reused), the host, the host functions and the recorder; each chart's scene owns its text backend;
  the host's clocks are read once per engine call; `api` is one engine per thread behind `with`. The
  expected-leaks list is empty. Left for 4b5: the motion clock and the custom easings (thread-locals in motion.rs).
- **4b5, motion and the clock.** One clock read per frame; the bounded easing table. Done: the engine owns the clock
  (`motion::Clock`, kept across `reset` like the host) and reads it once per call; every chart's scene gets that
  reading (`motion::Time`), the arenas hand it to the objects they lend out, and `MotionProperty` get/set and the
  expressions' `now()` take it as an argument. Custom easings carry their parameters (EaseOut's table is built at
  compile time), and the C# `Animation` objects an element's properties reference are the element's own table
  (`motion::Transitions`, one byte per property), so nothing outside the visuals keeps an easing; the leak test's
  `stream/delays` case checks it. Where the clock's quirks now live: `now()` under a controlled clock (the Unix
  epoch plus the clock, the oracle's `HostEngine.SetClock`) is `Time::now_ticks`; the real-time stopwatch starts at
  an engine's first call (it started at the process's first property read). Tried and dropped: checking a
  property's progress before its transition (no measurable gain once the transition is read by reference). Left:
  the `api` engine and the wasm exports (one thread-local each, at the FFI edge).
- **4b6, allocations and speed.** Buffer reuse; the step-4a regression. Done: a series keeps its measure buffers
  (the fetched points, the null-gap runs, the spline), the canvas its frame lists, and the vector paths are written
  in place in the recording; the star's commands are built once; axis labels are measured without building their
  blobs (`text::blob_size`), shaped tokens are looked up without a key, and the default labeler formats on the
  stack; the last ExponentialOut value is remembered (one atomic word, a cache of a pure function). Lines.10k
  allocates 6.7 KB per frame instead of 4.16 MB and keeps 1.1 MB more between frames (the buffers); its intro frame
  is a quarter faster than step 3's, its frame as fast. No quirk moved. Left: an axis' separator keys and
  orphan-separator list, and the label geometries a measure creates.
- **4b7, the panic boundary, then ARCHITECTURE.md.** Done: no panic crosses the API. Natively, every engine call
  runs under `catch_unwind` at the edge, and a panic is the error "the engine panicked" (the documents are dropped,
  the host, functions, clock and handle counters kept); the `native` profile unwinds, `release` (wasm) aborts. On
  wasm32 (no unwinding on stable Rust) a panic hook records the message before the trap, and the glue turns the trap
  into the exports' error status and marks the instance dead. ARCHITECTURE.md describes the design after 4b: single
  ownership (the engine, per-chart scenes, ids, collection by reachability), messages in and state out, motion and
  the clock, allocations, the panic boundary, and where LiveCharts' quirks and state now live.

After 4b (core + wasm): 52 `Rc` (immutable shared values only, each justified where it is declared), 5 `RefCell` and
2 `thread_local!` (the FFI edge), no `Cell`, `Weak`, `Arc` or `Mutex`; the leak test's 88 cases return to their
baseline and the expected-leaks list is empty; every suite that passed after step 4 passes, with and without GC
stress.

### 5. Pies and gauges

`PieChart` and `PieSeries`: doughnuts, push-out, nested pies, the nightingale rose, outer labels, radial gradients,
and gauges (`gauge`, `gaugeBackground`, `gaugeValue` with live rings).
Specs (18): `samples/Pies.Basic`, `samples/Pies.Doughnut`, `samples/Pies.AutoUpdate`, `samples/Pies.Custom`, `samples/Pies.Nested`, `samples/Pies.NightingaleRose`, `samples/Pies.OutLabels`, `samples/Pies.Pushout`, `samples/Pies.Gauge1`, `samples/Pies.Gauge2`, `samples/Pies.Gauge3`, `samples/Pies.Gauge4`, `samples/Pies.Gauge5`, `samples/Design.RadialGradients`, `samples/General.ChartToImage`, `dynamic/Pies.AutoUpdate`, `animation/Pies.AutoUpdate`, `animation/Pies.Gauge5`.

Done, the first step on the architecture of 4b (ARCHITECTURE.md, "Chart kinds on the new architecture"): the pie
chart (`PieChartEngine.Measure`, `FindHoveredPointsBy`, the pie tooltip location), `CorePieSeries` with
`DoughnutGeometry` (the classic and the rounded paths, the push-out), `SemicircleHoverArea`, the outer labels'
space, the polar label positions, the pie and gauge theme rules, `RadialGradientPaint`, the oracle's gauges (rings
in their slots, a live `gaugeValue`) and the `update` operation. All 18 specs pass their settled, hover and
animation suites, with and without GC stress; the leak test runs them and two more long-lived charts (`stream/pie`,
`stream/gauge`), and every case returns to its baseline. Nothing was deferred.

### 6. Polar charts

`PolarChart`, polar axes (angle and radius), `PolarLineSeries` with areas, rotated labels.
Specs (3): `samples/Polar.Basic`, `samples/Polar.Coordinates`, `samples/Polar.RadialArea`.

Done: the polar chart (`PolarChartEngine.Measure` with its default axes and the visuals collector's order,
`FitToBounds`, `FindHoveredPointsBy`), `PolarScaler`, `CorePolarAxis` (circle and radial separators, rotated and
tangent labels with their background, the polar ticks), `CorePolarLineSeries` (closed and open lines, areas, the
spline in pixels with LiveCharts' sign, geometries, data labels at the polar positions, hover, the polar tooltip
texts), the polar point model and the polar theme rules. First, the per-kind state became enums (`ChartKind`,
`KindProps`, `KindState`; ARCHITECTURE.md, "Chart kinds on the new architecture"), in their own commits with no
output change: a series is 1472 -> 1328 bytes, a geometry 624 -> 584, a chart 2112 -> 1984. All 3 specs pass their
settled, hover and animation suites, with and without GC stress, and so do the suites of step 8's reattach test
(its third chart is polar; it stays listed under step 8, which covers its events). The leak test runs them and one
more long-lived chart (`stream/polar`); every case returns to its baseline. The ownership counts did not change.
Nothing was deferred.

### 7. Financial, box, heat and error series

Candlesticks and OHLC, box series, heat series with their legend, error series.
Specs (5): `samples/Financial.BasicCandlesticks`, `samples/Financial.BasicOhlc`, `samples/Box.Basic`, `samples/Heat.Basic`, `samples/Error.Basic`.

Done: `CoreFinancialSeries` (candlesticks and OHLC, with `CandlestickGeometry` and `OhlcGeometry`, the up and down
paints, `DataFactory.GetFinancialBounds`), `CoreBoxSeries` (`BoxGeometry`, `BoxMeasureHelper`, the box positions in
`SeriesContext`), `CoreHeatSeries` (`ColoredRectangleGeometry`, the cell steps, the weight bounds, `HeatFunctions`'
color stops and interpolation), `SKHeatLegend` (with `CoreAbsoluteLayout` and its linear gradient), the error bars of
the column, line and scatter series (`ErrorVisual`, the error paint, the errors in the cartesian bounds), the five new
models (`FinancialPoint`, `BoxValue`, `ErrorValue`, `ErrorPoint`, `ErrorDateTimePoint`), their theme rules, tooltip
texts and hover anchors. The new kinds are variants of the per-kind enums (ARCHITECTURE.md, "Chart kinds on the new
architecture"); a geometry did not grow, a point grew by its 8-byte box for the values past the tertiary one. All 5
specs pass their settled, hover and animation suites, with and without GC stress. The leak test runs them and two
more long-lived charts (`stream/financial`: candles and error columns appended and removed while hovered on a
scrolling date axis, a box series added and removed; `stream/heat`), and every case returns to its baseline. The
financial stream first grew 544 bytes once, cycles after the warm-up, then stayed flat for 60 cycles: an axis
paint's geometry set churned its hash index until it grew one size. Once it has removed an entry, a `NetMap` now
keeps room for twice its peak, so its size follows the peak alone (a series is 1328 -> 1336 bytes). The ownership counts did not change. Data labels
on the new kinds stay unported (no spec covers them). Nothing was deferred.

### 8. Updates, events and behaviors (the dynamic suites)

The complete update API (SPEC.md 5a: every operation, on every object kind), the event channel (5b), behaviors in
the spec (5d: event → operations, `forEach`, `if`, `state`), pointer input as a host forwards it (move, down, up),
changing a series instance, dispose and reattach.
Specs (5): `samples/Events.AddPointOnClick`, `samples/Events.Tutorial`, `samples/VisualTest.ReattachVisual`, `dynamic/Events.AddPointOnClick`, `dynamic/Events.Tutorial`.

Done: the oracle got a fourth suite, `steps` (oracle/README.md): a dynamic test's steps as a host forwards them, with
pointer input through the chart's own handlers (`InvokePointerMove`, `InvokePointerDown`, `InvokePointerUp`) instead
of the hover pipeline alone, so crosshairs and `DataPointerDown` are checked for the first time. The corpus gained
pointer steps over samples/Axes.Crosshairs and a steps test for samples/VisualTest.ReattachVisual (two reattaches of
its three charts, and new series instances on each, the operation of Test.ChangeSeriesInstance). The references
only gained suites: 13 steps suites, 12 with frames (1,088 frames; dynamic/General.Scrollable's needs panning and
is skipped by the oracle), and no existing reference changed. The engine got the update API's remaining operations
(`update` by key, `style`, `command` with `pixelsToData` and `dataToPixels`, `set` of a chart's series collection,
`state`), the event channel (`pointerDown`, `pointerMove`, `pointerUp` with the points under the pointer and the data
coordinates, `dataPointerDown`, `hoveredPointsChanged`, `updateStarted`, `propertyChanged` for watched properties),
behaviors (`on`, `forEach`, `if`, `state`, expressions evaluated first, the depth guard), the chart's pointer
handlers (crosshairs: `CoreAxis.InvalidateCrosshair` with the snap to the closest point; the column series'
exact-match hit test), and dispose and reattach (`Chart.Unload`: the canvas disposed, the virtual axes and crosshairs
dropped; `Chart.Load`). The events run their behaviors between the chart's steps, never inside them (ARCHITECTURE.md,
"Events and behaviors"). All five specs pass every suite they have, with and without GC stress; so do the steps
suites of every other spec that has one, including samples/Axes.Crosshairs and samples/Bars.Race (whose duplicated
items made the port copy LiveCharts' lazy bounds). The leak test runs the steps suites and three more long-lived
charts (`stream/behaviors`, `stream/instances`, `stream/reattach`); every case returns to its baseline. The ownership
counts did not change; a chart is 2040 -> 2072 bytes (the events it raised, the pointer state), a series 1336 ->
1344 (its uid) and an axis 832 -> 856 (its crosshair geometries). The wheel, panning and zooming sections stay step
12.

Deferred, with reason: samples/Test.ChangeSeriesInstance, animation/Test.ChangeSeriesInstance and samples/Test.Dispose
move to step 10. Each has a fourth chart that is a map (`GeoMap`), so none of them loads before maps are ported; their
cartesian, pie and polar charts are what samples/VisualTest.ReattachVisual's steps now check.

### 9. Treemap and sankey

`TreemapChart` and `SankeyChart` with their layouts and labels.
Specs (2): `samples/Treemaps.Basic`, `samples/Sankeys.Basic`.

Done: `TreemapChartEngine` (the series squarified side by side by their total weights, each series' area its own
treemap), `CoreTreemapSeries` and `TreemapLayout` (the squarified layout with its float and double steps, the padding
inset, the leaves' points, hover areas and labels, a label hidden when it does not fit, the parents' labels faded
out), `SankeyChartEngine`, `CoreSankeySeries` and `SankeyLayout.Compute` (the columns by longest path, the 32
relaxation passes with the collision passes, the ribbons' offsets, the label space reserved left and right, the
`auto`, `inside` and `outside` label positions), `SankeyRibbonGeometry` (a new geometry kind, `Kind::Ribbon`), the
`TreemapNode` and `SankeyNode` models, the sankey theme rule, the node tooltips (`name: value`) and the oracle's
sankey loading (`values` named by `id` or name, `links` by those names, its error messages). The layouts sort with
.NET's `List.Sort`, which is unstable: `netsort.rs` ports its introsort, so equal keys end where .NET puts them. The
nodes are entities, the series' per-node visuals, labels and points are `NetMap`s keyed by them (the order .NET's
`Dictionary` enumerates them in decides which visual a reused canvas slot gets), and the collector marks the nodes
those maps and the links hold, as .NET keeps them reachable. The oracle's semantics stay: a sankey's values are a
`List` (adding or removing a node does not update the chart) and the nodes are plain objects (an `update` of their
fields is seen at the next measure). Both specs pass their settled, hover and animation suites, with and without GC
stress. The leak test runs them and two more long-lived charts (`stream/treemap`: nodes replaced, turned from parents
into leaves and back, a series added and removed, all while hovered; `stream/sankey`: a node replaced and renamed, a
series with links added, one of its linked nodes removed, then the series removed); every case returns to its
baseline. The ownership counts and the sizes of a chart, a series, a geometry and a point did not change.
`ColoredRoundedRectangleGeometry` is drawn as the rounded rectangle it is while its color stays `LvcColor.Empty`,
which only color mappers change (not ported). Not ported, each a load error that says so: the sankey's
`bipartiteArc` layout, `"linkFill": null` (the ribbons then clone the fill's paint), `mapping`, `pointStyle`,
`visualStates` and `pointAnimation` on these series, and a sankey whose links make a cycle. No spec covers them.
Nothing was deferred.

### 10. Maps

`GeoMap`: GeoJSON parsing, projections (Mercator, orthographic), the built-in world map (or a host-provided one),
heat lands, markers on maps, globe rotation (`rotateTo`, one measure per validated frame).
Specs (11): `samples/Maps.World`, `samples/Maps.CustomMap`, `samples/Maps.MarkersOnMap`, `samples/Maps.OrthographicWorld`, `samples/Maps.RotatingOrthographic`, `animation/Maps.World`, `animation/Maps.OrthographicWorld`, `animation/Maps.RotatingOrthographic`, `samples/Test.ChangeSeriesInstance`, `samples/Test.Dispose`, `animation/Test.ChangeSeriesInstance` (from step 8: a map is one of their charts).

Done: first the oracle. A map forces its updates (`Update` with `Throttling = false`: `CenterLongitude`,
`CenterLatitude`, `RotateTo`, and every validated frame while the globe rotates), which skip the throttle and measure
at once on a pool thread, at whatever the controlled clock is then: the seven globe suites were skipped as
non-deterministic. The driver now gives a map an update throttler that does nothing (`Internals.DropForcedUpdates`)
and measures where the forced update would, after every frame that leaves the canvas valid while a `RotateTo` is in
flight. The references only gained suites (the seven, 135 frames, and four text shapes of the hovered globe's tooltip); no
existing reference changed. Then the engine:
`GeoMapChart.Measure` (a new chart kind, `ChartKind::Map`), `MapLayer.AddFile` (GeoJSON: the Polygon and MultiPolygon
features, the names lowercased, a repeated short name suffixed with the feature's index, the rings sorted by the
hypotenuse of their bounds; the coordinates parse to the doubles `JsonElement.GetDouble` gives), `Maps.BuildProjector`
with the control-coordinates, Mercator and orthographic projectors, `MapFactory.GenerateLands` (a `LandAreaGeometry`
per contour, a new geometry kind `Kind::Land` drawn from a per-frame cached path; the globe's disc; the orthographic
clipping to the horizon with its bisected horizon points and 3° arcs), `CoreHeatLandSeries` (a new solid paint per
colored land per measure, `ClearHeat`, the departed series deleted before the others measure), the heat legend of a
map (`EnumerateHeatLegendSources`), `GeoVisualElement` with a visual's drawn element (`translateTransform` joined the
element templates), the land hover (`FindLandAt` with the recording shim's winding hit test, `hoveredPointsChanged`
with the land, `SKDefaultGeoTooltip` with `TextInfo.ToTitleCase`, its placement flip and clamps), the globe's
rotation (`RotationTracker`, `RotateTo` with the shortest longitude and `QuadraticInOut`, the `center` key) and a
translucent background (`OnBeginDraw`'s SrcIn rectangle; a map's background is transparent). The maps come from the
host: `Engine::register_map` (the wasm `lvc_file`, the C API's `lvc_register_resource`) parses a GeoJSON file once
into an immutable `GeoMap` that every chart showing it shares (`Rc`, ARCHITECTURE.md). The world map is not in the
wasm: it ships next to it as `world.geojson`, which the glue fetches in the background and registers as `world`
(embedding it would add 40.7 KB brotli to every page; the measurements are in the pull request). A forced update is
state (`Engine::forced`): the wasm exports measure it before `lvc_apply` or `lvc_frame` returns, the runner after the
frame. All 11 specs pass every suite they have, with and without GC stress: 33 suites, 816 frames. The leak test
runs them and one more long-lived chart (`stream/map`: a globe's lands set, its markers replaced, a rotation run to
its end, the pointer over the lands); every case returns to its baseline. The ownership counts gained the shared map
(52 -> 60 `Rc`, the rest unchanged); a chart is 2072 -> 2080 bytes (the forced flag), a series, a geometry and a
point did not change. Ported without a spec that covers them: a click on a land (`dataPointerDown` with the land),
the pointer leaving a map, `GetPointsAt` on a map, `stroke`, `fill` and the default projection; not ported, each a
load error that says so: zoom and pan (`interactionMode`, step 12), `set activeMap` at run time, and plain visual
elements on a map (step 11). Nothing was deferred.

### 11. Visual elements, drawn and custom geometries, SVG paths

Visual elements (`visualElements`: drawn geometries, labels, needles, angular ticks), drawing on the canvas
(`drawnTasks`), custom point geometries on every series, and SVG path geometries. The `SKPath.GetTightBounds` port
(SkPathOps' `TightBounds`, about 1,900 lines of C# in the oracle's shim) lands here. The spike's slice computes the
bounds of only one path (the star marker).
Specs (12): `samples/General.VisualElements`, `samples/General.DrawOnCanvas`, `samples/General.TemplatedTooltips`, `samples/Bars.Custom`, `samples/Lines.Custom`, `samples/Lines.CustomPoints`, `samples/Scatter.Custom`, `samples/StepLines.Custom`, `samples/Pies.Icons`, `samples/Pies.AngularGauge`, `animation/General.DrawOnCanvas`, `animation/Pies.AngularGauge`.

Done: first the oracle. Its shim's `SKPath.GetTightBounds` (SkPathOps' `TightBounds`) has a table command
(`tightbounds`) that writes the bounds of 1,623 paths (every SVG path of the corpus, LiveCharts' `SVGPoints`,
hand-written cases for the parser's and the edge builder's branches, and seeded random paths: 330 of them invalid) to `conformance/tightbounds.tsv`; CI regenerates it and compares, and
the runner checks the Rust port against it bit for bit. No reference changed. Then the engine: an SVG path parser
(`path.rs`, `SKPath.ParseSvgPathData`'s grammar) and the `TightBounds` port (`pathops.rs`: the cubic and conic
extrema, the quad and cubic chopping, in the same float steps), an `SvgPath` value (the text, its commands and its
bounds, parsed once and shared, `Rc`); the SVG geometries (`VariableSVGPathGeometry`, `Kind::Svg`; the star, diamond
and heart as `OnceLock`ed constant shapes; `Svg.Draw`'s fit and scale) and the spec's `DrawnGeometry` (`program.rs`:
the oracle's `DrawProgram` with its rect, line, circle, oval, path, text and `for` commands, own paints and the legacy
`DrawText`; `Kind::Drawn` with its variables in their own transition table); custom point geometries on lines, step
lines, columns and scatters (`geometry`, `geometrySvg`: `Series.GeometrySvg` reparses only a changed path), drawn data
labels (`dataLabel`), `pointStyle`'s rotation, opacity and stroke thickness; element templates with absolute and table
layouts, containers, every geometry, `drawnGeometry`, `svgPath`, `animation` and `id`; visual elements on cartesian
and pie charts (`visual::Visual`: `Visual.Invalidate`'s zone by z-index and chart animation, after the sections or
before the series, `CollectVisuals`; the spec's `visual` in pixels or chart values; `set` of a drawn element's
variable or of a chart's `visualElements`); template tooltips (the oracle's `SpecTooltip`: a layout, an item per point,
the popup's fill, stroke and wedge, `bounceOut`); and the angular gauge (`angularGauge` sections, `NeedleVisual` and
`AngularTicksVisual` with `NeedleGeometry` and `ArcGeometry`, their theme rules and `defaults`). All 12 specs pass every
suite they have (36 suites), with and without GC stress. The leak test runs them and two more long-lived charts
(`stream/visuals`: a drawn element's variable set, the visual elements replaced, custom-geometry points appended and
removed under a template tooltip; `stream/angular`: the needle, a section and the max value changed, ticks added and
removed); every case returns to its baseline. The ownership counts gained the shared SVG paths and programs (60 -> 75
`Rc`, the rest unchanged; ARCHITECTURE.md); a chart is 2080 -> 2032 bytes (the legend template boxed), a series 1344 ->
1368 (its marker kind, `geometrySvg` and drawn data label), a geometry and a point did not change. The tight-bounds
port and the parser cost 11.8 KB brotli of wasm (9.2 KB the port, 2.7 KB the parser). Not ported, each a load error
that says so: `drawnTasks` outside a visual element, a visual's own easing or speed, visual pointer events, plain visual
elements on a map. No spec covers them. Nothing was deferred.

### 12. Pointer interaction, zoom and pan

Zoom and pan modes (wheel, drag, pinch as a host forwards them), paging, shared axes between charts, match-scale,
scrollable charts (a chart driving another one's section). The conformance driver gains wheel and drag events.
Specs (9): `samples/Lines.Zoom`, `samples/StepLines.Zoom`, `samples/Axes.Paging`, `samples/Axes.Shared`, `samples/Axes.MatchScale`, `samples/VisualTest.TwoChartsOneSeries`, `samples/General.Scrollable`, `dynamic/General.Scrollable`, `animation/Axes.Paging`.

Done: first the oracle and the corpus. The oracle's steps driver targets a step's chart (`"chart"`: an id or an
index), forwards the secondary button, the wheel, a pinch (`Pinch` on the host view: `Zoom` with a scale factor, as
the MAUI and WinUI views) and a leave, and runs the zoom's debounced fit itself, 300 ms after the step that left it
waiting (the debouncer is pushed out to a day, its action taken and run at that time; then the charts whose update
throttler was called are measured, in spec order). Seven of the step's specs got a `test.steps` (wheel zooms in and
out, drags that pan and bounce, zooming sections, pinches, leaves, on either chart of a pair) and
the dynamic scrollable pair a third step; its steps suite, skipped by the oracle until now, is deterministic and
recorded (`oracle/skip.tsv` is empty). Eight steps references were added and the text-shape table gained the shapes they use (834 -> 2,019 entries,
none changed); no other reference changed. Then the
engine: `CartesianChartEngine`'s `Zoom` (`ZoomAxis`: the pivot in value space, the scale-factor branch, `MinDelta`,
the zoom-out rail of the user's pins), `Pan` and `PanAxis` with the threshold and the geometry offset, the bounce on
pointer up, the zooming section, `FitAllOnZoom` as state the host runs (`Engine::zoom_fit`), the pan that cancels the
tooltip, `drawMargin`, `matchAxesScreenDataRatio` (`DrawMarginDefined`), `zoomingSpeed`, `minZoomDelta`,
`bouncingDistance`, a section's limits through the update API and `ids` in behaviors (an axis' limits, a section's
`xi`..`yj`). Shared axes are the document's groups, lent to a chart for one call (ARCHITECTURE.md, "Shared axes").
`Engine::pointer` takes the wheel (4), the pinch (5) and a down's or an up's button; the wasm build adds
`lvc_zoom_fit` and the glue its 300 ms timer; `lvc.h` adds `LVC_POINTER_PINCH` and says what zoom and pan input does
(`spec/CAPI.md`). All 9 specs pass every suite they have (35 suites, the 12 that were not ported and the 9 steps
suites among them), with and without GC stress: 446 of 446 suites, 142 full specs. The leak test runs them and two
long-lived cases (`stream/shared`: two charts sharing axes zoom, pan, draw sections, pinch, fit and leave while one is
detached and attached; `stream/scrollable`: the navigator pair, behaviors reading `ids`); every case returns to its
baseline. The ownership counts did not change (75 `Rc`, 5 `RefCell`, 2 `thread_local!`); a chart is 2032 -> 2112
bytes (pointer, zoom and shared-axes state), an axis 856 -> 920 (its pins, zoom delta, bouncing distance and group), a
document 88 -> 112 (its groups). The wasm grew 9.7 KB brotli (310.2 -> 320.0 KB), the glue 0.2 KB. Not ported, each a
load error that says so: an axis in two `sharedAxes` groups, `matchAxesScreenDataRatio` with more than one axis per
direction (LiveCharts throws), `ids` reading anything but an axis' limits and a section's limits. No spec covers them.
Nothing was deferred.

### 13. Hosts

Each host is its own pull request. Each one is checked by running the conformance corpus through it.
- **The wasm package** (`crates/livecharts-wasm`): the JS API (`load`, `apply`, events, `setClock`, the update
  throttle), the Canvas 2D painter for buffer v2, the browser text backend (`measureText`), size budgets in CI
  (raw and brotli).
  Done: `packages/livecharts-web` (npm-ready, not published). The JS API (`createEngine`, `load` with the world map
  fetched lazily as a separate asset, `apply`, events drained after every call into subscribers or polled,
  `setClock`, `pointer` with the wheel and the pinch, `resize`, `mount` on a canvas at `devicePixelRatio`), a
  scheduler on animation frames (the 50 ms update throttle, the draw loop, the zoom's 300 ms fit), the panic flow
  (a trap marks the instance dead, the `error` event, `restart()` re-instantiates from the compiled module and
  registers the maps again), TypeScript definitions, the spike's Canvas 2D painter and browser text backend, a demo
  page. The wasm exports gained `lvc_detach`, `lvc_attach` and `lvc_zoom_fit_pending`, and, behind the `conformance`
  feature, the driver's own (`lvc_test_reset`, `lvc_test_hover`, `lvc_test_pointer_event`, `lvc_test_tight_bounds`).
  A new workflow (`.github/workflows/wasm.yml`) runs the whole corpus through the wasm build and the package in Node
  with the oracle's text table: 446 of 446 suites, 7,559 frames, bit for bit. The tight-bounds table through the
  wasm build: 1,604 of 1,623 rows; 19 random arc paths differ by 1 to 54 ulp, because the wasm build's f32 sin, cos,
  tan and atan2 are Rust's libm, not glibc (listed in `test/tightbounds-wasm.tsv`; no corpus path among them). It
  also runs unit tests of the API, a Chromium smoke test (cartesian, pie, polar, the world map, a hover, a wheel
  zoom; screenshots uploaded) and size budgets: the wasm 336,000 bytes brotli (320,525 today), the JS 36,000
  (33,901), the world map 40,000 (38,517). Left: deterministic sin, cos, tan and atan2 shared by the oracle's shim
  and the engine, so the tight-bounds table is the same on every platform.
- **The native library** implementing `lvc.h` (`spec/CAPI.md`), with a Skia painter. A C header test runs the
  corpus through it. Done as an experiment: `crates/livecharts-native` (liblvc, every function of `lvc.h`, API 0.2)
  and `crates/livecharts-skia` (the painter, skia-safe), checked by `.github/workflows/native.yml` on Linux, macOS
  and Windows: the 446 suites bit-exact through the C API, the API contract and a panic from C, the painted PNGs
  against the oracle's (spec/CAPI.md, "The native library: liblvc").
- **The Win2D/WinUI host**: a painter for buffer v2 on Win2D. It reuses the native library.
  Done as an experiment (`hosts/`, `hosts/README.md`): a .NET binding of `lvc.h` (`hosts/dotnet/LiveChartsRs.Native`,
  `LibraryImport`, safe handles, events by callback or polling, host functions, the text host, exceptions for the
  statuses), a Win2D painter for buffer v2 with a DirectWrite text host and a WinUI control on a `CanvasControl`
  (the real clock, `lvc_chart_frame` per composition frame, the pointer, the wheel and the pinch), and a small WinUI
  sample app. `.github/workflows/win2d.yml`: the corpus through the binding on Windows and Linux (446 of 446 suites,
  7,559 frames, bit for bit, with the oracle's text table as the text host, plus the binding's own checks), a
  headless smoke test that paints 21 frames on a software Direct3D device at scale 1 and 2 (not blank, stable, the
  buffers equal to the references with the table; the PNGs diffed against the oracle's, reported, not gated), and a
  build of the sample app. `lvc.h` needed no change. Left: the painter is not pixel-exact with SkiaSharp (Direct2D
  antialiases and renders text differently); the sample app is built in CI but only run locally.

### 14. Bindings (paused)

Python and Rust bindings over the native library (`lvc.h`). **Paused by the user**: nothing in this step starts
until the user resumes it.

### 15. Decide: is a second LiveCharts worth maintaining?

The port shows that a Rust LiveCharts core is possible. This step decides whether it is worth keeping: two
codebases (C# LiveCharts, the reference, and this Rust core for the JSON/buffer hosts) cost more than one. It
starts after step 13 and ends with a written decision, made with data:

- **The sync cost.** Port the next 3 to 5 real changes merged into C# LiveCharts (fixes or features), each as its
  own pull request here, after moving the pinned submodule. Record the effort for each: the time, the size of the
  diff, the suites it touched, and anything the conformance suite missed. A low cost per change makes two codebases
  cheap; days per change do not.
- **The demand.** Publish the wasm package (step 13) as an npm preview, and the native library where it fits, and
  record whether developers outside .NET use them.
- **A runtime comparison, on the same specs and the same machines.** For each engine: the shipped size (raw and
  brotli), the cold first chart, the first chart, the per-frame and intro-frame times, the allocations per frame,
  the retained memory and the peak memory.
  - .NET with JIT (the reference).
  - .NET NativeAOT, as a native library (the spike's `lvcengine`, implementing `lvc.h`).
  - .NET NativeAOT-LLVM, as wasm (experimental and not officially supported; Windows-only builds in the spike).
  - .NET on the supported wasm runtime (Mono, interpreted and AOT), as Blazor ships it.
  - This Rust core, native and wasm.
- **The comparison is not like for like, and the decision must say so.** The Rust core is not a 1:1 port: step 4b
  redesigned it (single ownership, arenas, data-oriented motion, reused buffers) and fixed memory problems that C#
  LiveCharts still has. For example, after 4b the 10k-point line chart allocates about 6.6 KB per frame in Rust and
  about 680 KB in .NET. To separate the language from the design, report both:
  - the Rust numbers before 4b (the 1:1 port, from the step 4 pull requests) next to .NET: the language and runtime
    difference;
  - the numbers after 4b: the language plus the redesign.

  Where a 4b fix can be backported to C# LiveCharts without changing its public API (buffer reuse in the series
  measures, the path building, label formatting without temporary strings), list it. Those backports would improve
  C# LiveCharts whatever the decision, and measuring .NET again with them applied makes the comparison fair.
- **The .NET roadmap.** If supported .NET wasm comes close to the Rust core's size and startup, the main technical
  reason for the Rust core shrinks to reach (hosts that won't ship a .NET runtime).

The outcome is one of two:
- **Keep both:** C# LiveCharts stays the reference, and the Rust core follows it, checked by the conformance suite,
  for the JSON/buffer hosts (web, native, Win2D, and later the bindings).
- **Back to one:** C# LiveCharts only, keeping what this experiment found: the bug fixes, the allocation
  improvements, the JSON spec and the conformance suite.

## Later, not scheduled

- Text shaping beyond the conformance table: RTL and font fallback through the host's text backend.
- Large data through level of detail (the cost follows the chart's width, not the point count).
- Size work on the wasm (feature profiles), once the port is complete.
