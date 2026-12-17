# Architecture

livecharts-rs ports LiveCharts (C#) to Rust and is checked against it float for float (PLAN.md, conformance/).
Steps 1 to 4 ported the cartesian chart 1:1, with LiveCharts' object graph kept as shared `Rc<RefCell<…>>` objects.
Step 4b redesigned the core once, the Rust way. The frames it records did not change: every suite that passed
before still passes, bit for bit. This document describes the design after 4b. Steps 5 to 13 port the rest of
LiveCharts onto it.

## The shape of it

```
host (wasm page, native app, the conformance runner)
  │  messages in: load, resize, measure, apply, pointer, detach/attach, clock, remove
  ▼
api (the FFI edge: one Engine per thread, try_borrow guard, catch_unwind)
  ▼
Engine ─ documents (handle table) ─ the spec ids of their objects
       ─ charts (handle table) ─ Chart ─ axes, series, sections, legend, tooltip, title, theme
       │                               └ ChartState ─ Scene ─ arenas: geometries, paints, segments, points
       │                                                    ─ text backend (caches), style paints, keys, time
       ─ host (Rc<dyn Host>: text measurement, clocks)   ─ host functions (Functions)
       ─ clock (motion::Clock)                           ─ recorder (buffer v2 frames)
       ─ maps (Rc<GeoMap>: the GeoJSON maps the host registered)
  ▲
  │  state out: frames, handles, events, errors
```

## Single ownership

`Engine` (crates/livecharts-core/src/engine.rs) is a plain value that owns everything. A Rust host holds one and
calls its methods. Documents and charts live in handle tables. A handle is never reused, so a handle kept after its
object was removed addresses nothing, never another object (spec/CAPI.md asks this of the C API's handles). A
removed chart frees its table entry, and with it everything the chart owns.

Each chart owns a `Scene` (scene.rs): the arenas of its geometries, paints, segments and points. The rest of the
engine holds small `Copy` ids (`GeomId`, `PaintId`, `SegmentId`, `PointId`) where the C# code holds references. An
id is a slot index plus the slot's generation. A freed slot gets a new generation, so a stale id never reads
another object: it panics, as an access to a disposed object would fail (and the panic boundary below turns that
into an error). Objects are boxed in their slots, so growing a table moves 16 bytes per object, not a 1 KB
geometry. A series owns its entities in its own arena (`EntityId`).

Every object is changed through `&mut`, and the borrow checker, not a runtime borrow, keeps the engine consistent:
no `RefCell` or `Cell` is left in the chart model.

**Lifetime is reachability**, as under the .NET garbage collector that LiveCharts relies on. A geometry removed from
its point can still be fading out in a paint; a hovered point outlives its series' removal. `Chart::trace` marks
what the chart reaches: the canvas zones and each paint's geometry set; every geometry's paints, children, content,
shape and segments; the series' paints, paths and points (their visuals, labels and segments); the axes' visuals,
paints and deleting lists; the sections, the title, the draw margin frame, the legend, the tooltip, the theme paints,
the hovered points and the style-paint cache. The scene frees the rest (`Scene::collect`, mark and sweep).

- **When it runs:** at the end of an engine call, when the scene allocated more objects since the last collection
  than were alive after it (at least 256). Drawn objects and points count apart. A chart that only animates never
  collects.
- **The first population** (a chart's load and first measure) becomes the baseline instead of being traced, because
  everything a fresh chart made is alive.
- **Removing a chart** drops its scene, and everything in it, at once.
- **GC stress** (`LVC_GC_STRESS=1`, `api::set_gc_stress`) collects after every engine call. CI runs the conformance
  suite a second time under it. Every suite passes, which shows the roots are complete for what the suites exercise.

### What is still shared, and why

`conformance ownership` counts these, and CI shows the counts in every pull request. After 4b: 52 `Rc`, 5 `RefCell`,
0 `Cell`, 0 `Weak`, 2 `thread_local!`. Step 10 adds the parsed map (60 `Rc`, the rest unchanged); step 11 the parsed
SVG paths and drawing programs (75 `Rc`, the rest unchanged); step 12 (shared axes, below) none. Every remaining `Rc` is an immutable value with several
owners, and its declaration says so:

| `Rc` of | shared by | why not a value |
|---|---|---|
| `dyn Host` | the engine and every chart's text backend | one host per engine; its methods take `&self` |
| `Typeface`, shaped advances, `BlobArray` | the text caches and the labels that drew them | interned or cached results, never changed |
| `Template`, labelers, named labels | an axis and the tooltips that read its labels | parsed once; cloned on every tooltip read otherwise |
| host functions (`dyn Fn`) | the registry and the specs bound to them | a spec keeps the function it loaded with |
| `str` in expression values | expression results | immutable strings |
| `SvgPath` (path data parsed once, its commands and its tight bounds) | a series' `geometrySvg` and every point visual and miniature it gives the path to; an element template's static `svgPath` and every element built from it | `Series.GeometrySvg` hands the same string to each visual, which parses it only when it changed; a copy per point would hold the commands and bounds again for every point (an SVG path is up to a few hundred floats) |
| `Program` (a parsed `"draw"` list: a DrawnGeometry's or a drawn label's commands) | a series' custom geometry or data label and every point visual or label it draws; an element template and the elements built from it | the oracle's `DrawProgram` is one parsed object that every geometry of the series runs; the program is never changed, and its paths are cached per frame by the program's hash |
| `GeoMap` (a parsed GeoJSON map) | the engine's map registry and every map chart that shows it | the world map is 178 KB of GeoJSON, 177 lands and 289 rings, read only; a copy per chart would parse it again, or clone it, for each one |

A map chart's drawing state stays its own: the geometry of each land contour, the heat paints and the globe's disc
are in its scene, indexed by the land's position in the shared map (`map::MapView`). Registering a name again
replaces the registry's map; the charts loaded with the old one keep it until they go.

The five `RefCell` uses and the two `thread_local!`s are at the FFI edge: the engine of `api` (lib.rs) and the
wasm exports' output buffers. Two process-wide statics remain, both read-only or pure:
the star's, the diamond's and the heart's path commands and tight bounds (`OnceLock`s, built once from constant SVG
text, the SVGPoints of StarGeometry, DiamondGeometry and HeartGeometry), and the last ExponentialOut input and value
(one `AtomicU64` caching a pure function, so any pair it holds is correct, from any thread).

A visual element (step 11) is owned by its chart (`Chart::visuals`, `visual::Visual`): its drawn element and its drawn
task are in the chart's scene, and the chart traces them; a replaced visual waits in `removed_visuals` for the next
measure's `CollectVisuals`, as a removed series does. The angular gauge's needle and ticks are `VisualKind` variants
with their own state (the ticks' geometries keyed by their text, in .NET `Dictionary` slot order). A DrawnGeometry's
variables are motion values in the geometry's state with their own transition table (C#'s `FloatMotionProperty`s
outside the geometry's `MotionProperties`: the chart animation a visual applies does not reset theirs). The update
API reaches a visual, or a drawn element inside one, by its id (`spec::Target::Visual`, `Target::Element` with the
element's generational id); replacing the visuals registers the ids again, so an id of a visual that left is "no
object with id", not a dangling pointer.

### Shared axes (step 12)

In LiveCharts, `SharedAxes.Set(a, b, ...)` makes each axis of a group hold the others (`CoreAxis.SharedWith`), so one
chart's code reads and writes another chart's axis objects: its measure reads their last own range
(`UnionSharedBounds`), a zoom, a pan, the zoom's fit, a zooming section and the screen data ratio set their limits
(`SetLimits`), and `GetLimits` reads all of them. The chart that measures a shared axis also joins a `HashSet` of the
group's charts (`SubscribeSharedEvents`, `_sharedEvents`) through which it shares its crosshairs and its pointer leave.
These are references across charts, and two charts that measure on different threads race on them (core issue 4 of
the spike). Here:

- **The document owns the groups** (`Document::groups`, `zoom::SharedGroup`): each group's engine-wide id and the
  charts subscribed to it, in the order they first measured one of its axes (the `HashSet`'s insertion order, which
  is how LiveCharts enumerates it). An axis owns only its membership, `Axis::shared` (the group's id and the axis'
  place in `SharedAxes.Set`'s list), set at load from the root's `"sharedAxes"`. An axis in two groups is a load
  error (in C# the last `Set` wins for `SharedWith`, but both groups' handlers stay subscribed).
- **The engine lends a chart the other charts' members, for one call.** `Engine::lend` walks the chart table once
  (`iter_mut`), takes the `&mut Chart` that runs and a `&mut Axis` of every axis of another chart in one of its
  groups (`zoom::Sibling`: the axis, its chart, its group and place), and hands both to the chart's step:
  `Chart::measure` (`UnionSharedBounds`, the screen data ratio), the pointer up (the pan bounce, a zooming section), a pan
  step, a zoom and the fit. The borrows are disjoint by construction; nothing is shared and nothing is a `RefCell`.
  The members of the group in the chart itself come from its own view. `SharedWith`'s order is the group's order
  without the axis. A chart without shared axes skips the walk.
- **Measures are sequential, in a defined order.** A host measures one chart after another (the conformance driver in
  spec order, as the oracle's driver). A chart's measure writes only its own axes: each shared axis keeps the range
  of its own chart's data (`Axis::own_data_bounds`, `own_visible_data_bounds`) and draws the union with the last own
  range of its partners (`zoom::union_shared_bounds`, LiveCharts #2492); when its own range changed, the charts that
  share its events get an update (`Chart::shared_range_changed`). So the chart that measures first reads its
  partners' range of their previous measure until it measures again. That is LiveCharts' output when the measures
  do not overlap, which is what the references record; the overlap, a race, is not reproduced.
- **Limits set through the properties** (`SetLimits` with `notify`: zoom, pan, fit, sections) request the update of
  the chart that owns each changed axis (`Sibling::changed`, then its `pending`), and a watched limit raises
  `propertyChanged` (`zoom::LimitChange`: the shared axes first, then the axis; `minLimit` then `maxLimit`), after the
  handler that changed it. The screen data ratio sets the fields without notifying, as LiveCharts does. An engine
  set does not move the user's pins (`user_min_limit`, `user_max_limit`, the outer rail of a zoom out, #2159).
- **Crosshairs and the pointer leave** reach the other charts after the chart's own handler: the engine reads the
  chart's group (`Chart::shared_events`) and runs `Chart::invalidate_crosshairs` or the leave (its event, its
  behaviors, then the points leaving) on the group's other charts, in the group's order. A detached chart drops its
  `shared_events`, as `Unload` does, but stays in the group's set, as it stays in the `HashSet`: a leave on a partner
  still reaches it.

### Zooming and panning as state (step 12)

LiveCharts runs a pan step on its panning throttler, the hover on its tooltip throttler and the zoom's fit on a
300 ms debouncer (`ActionDebouncer`), on timers. The port keeps them as requests the engine or the host acts on:

- **A pointer handler returns what it asked its throttlers for** (`chart::Pipelines`: a pan step, the hover), and
  `Engine::pointer` runs them after the handler, the pan step first, as the oracle's driver does. A pan that starts
  (a press moved more than 5 px on a chart that pans) closes the tooltip and cancels the pointer-driven hover until
  the pointer up (`_isTooltipCanceled`); a measure still draws an open tooltip.
- **The zoom's fit is state**: `Chart::fit_pending` holds the flags of the last zoom, and the host runs
  `Engine::zoom_fit` 300 ms after the last wheel or pinch (the wasm glue's timer; the conformance driver at the step's
  time plus 300 ms). A detach drops it, as `Unload` disposes the debouncer.
- **The zooming section** is a rectangle and its paint in the chart's scene (`SkiaSharpProvider`'s fill, z-index
  `int.MaxValue`, in the canvas' no-clip zone), created by the first section and traced while the chart has it; a
  detach drops it (the canvas forgets its paint) and the next section makes a new one.

## Messages in, state out

A host sends messages and reads state back. During an engine call, nothing calls into the engine:

- **Host functions** (`"@name"` in a spec) get only immutable inputs (`functions::Args`: the label's or point's
  names), never the engine.
- **The host** answers text measurement and clocks through `&self` methods.
- **For Rust callers, re-entrancy is impossible by construction:** an engine call holds `&mut Engine`, which a host
  closure cannot borrow again.
- **At the FFI edge**, `api::with` uses `try_borrow_mut`, so a nested call (a host function that calls an `lvc_*`
  export) gets "the engine is busy" instead of a second borrow. The step-3 re-entrancy tests check this.

### Events and behaviors (step 8)

LiveCharts raises its events (`DataPointerDown`, `HoveredPointsChanged`, `UpdateStarted`, a property's
`PropertyChanged`) synchronously, in the middle of the chart code, and the spec's behaviors (SPEC.md 5d: `"on"` maps an
event to update operations) are handlers of those events (`Runtime.Handle` in the oracle). The port keeps the messages
in, state out rule:

- **A chart only records its events.** `Chart::raise` pushes `{"event", "chart", ...}` (JSON, SPEC.md 5b) to the
  chart's `events` list; nothing is called. The payload is built from the chart's state at that moment (the points
  under the pointer, their models, the pixels-to-data conversion), so a handler needs nothing else.
- **The engine runs the handlers between the chart's steps**, never inside them. After the chart call that raised
  events returns, `Engine::dispatch` moves each event, in order, to the document's outbox and runs its handler's
  operations (`Behaviors::resolve` evaluates every `=expr` first, as `Runtime.Handle` does; `forEach` expands, `if`
  skips, `state` changes the behaviors' state, the rest are update operations on the document). Events the operations
  raise are handled the same way, up to `MAX_DEPTH` (4) levels, as the C# guard. `Behaviors` is a plain value owned
  by the document: no new `Rc`, `RefCell` or `Cell`.
- **Where LiveCharts raises an event mid-call, the call is split there.** `Chart.DrawToolTip` raises
  `HoveredPointsChanged` after the hover states changed and before the tooltip shows, and a handler can restyle the
  points the tooltip then reads; so the hover pipeline is `Chart::hover_enter` (states, the event) and
  `Chart::hover_show` (the tooltip), and the engine dispatches in between. A measure is `Chart::measure` (the layout),
  then the open tooltip's hover pipeline, then `Chart::measured` (`UpdateStarted`). A pointer leave is
  `Chart::pointer_leave` (its `HoveredPointsChanged`) and `Chart::pointer_left` (the points leave, the tooltip closes).
  The pointer handlers return before
  the hover they request, and the spec's pointer events (`pointerDown`, `pointerMove`, `pointerUp`) are raised last,
  as the oracle's `Runtime.Pointer` does after the chart's own handlers.
- **A forced update is state, not a call.** LiveCharts' `Update(Throttling = false)` measures at once on a worker
  thread; a globe's `RotateTo` asks for one, and so does every frame that leaves the canvas valid while the globe
  still rotates (`GeoMapChart.OnCanvasValidatedForRotation`). Here the chart marks its pending update as forced
  (`Chart::forced`, read with `Engine::forced`) and the host measures it right away: the wasm exports after the
  `lvc_apply` or `lvc_frame` that asked for it, the conformance runner after the frame, where the oracle's driver
  measures. The rotation itself is two motion properties of the map's own (`map::MapView`), read by its measure.
- **The host reads events after the call**: `Engine::events` (the wasm `lvc_events` export) drains the outbox. A host
  that never drains keeps the newest 4,096 (`EVENT_CAPACITY`, lvc.h's queue).

The one ordering difference from LiveCharts: a C# handler of `HoveredPointsChanged` or `UpdateStarted` runs while the
chart's call is on the stack, so an operation that requests an update joins that call's update; here it runs after
the chart's step, and requests a new one. The conformance suites drive both the same way, and every frame matches.

## Motion and the clock

The engine owns the clock (`motion::Clock`): a controlled time in milliseconds, or a stopwatch over the host's real
time. Each engine call reads it once (`motion::Time`) and hands it to every chart's scene; the arenas pass it to the
objects they lend out (`scene::Timed`). `Motion::get` and `Motion::set` (LiveCharts' MotionProperty) are pure
functions of the motion's state and that time; nothing reads a global per property. LiveCharts' per-property
semantics are unchanged: on the controlled clock every property read of a frame already saw the same millisecond.
The expressions' `now()` takes the same reading.

The C# `Animation` objects that an element's properties reference are the element's own small table
(`motion::Transitions`). Each property keeps a one-byte index into it, and each easing carries its parameters. When
every property gets the same transition, the table is reset to that one entry; a partial animate reuses a slot no
property points to. A table therefore never holds more entries than its object has properties, and it is freed with
the object. The interned, ever-growing easing table of step 1 is gone; the leak test's `stream/delays` case keeps
changing per-point delays and returns to its baseline. EaseOut's lookup table is built at compile time.

## Allocations

A frame reuses its buffers: a series keeps its measure buffers (fetched points, null-gap runs, the spline), the
canvas keeps its frame lists, and vector paths are written in place in the recording. Axis labels are measured
without building their blobs, and the default labeler formats on the stack. perf/Lines.10k allocates 6.7 KB per
frame (4.16 MB at step 4) and keeps 1.1 MB more between frames for those buffers.

## No panic crosses the API

- **Native:** `api::with` runs every engine call under `catch_unwind`. A panic comes back as the error "the engine
  panicked: <message> (every document was dropped; load again)". The engine drops every document and chart, because
  a panic can leave a chart half updated. It keeps the host, the host functions, the clock and the handle counters:
  old handles fail like any unknown handle, and the next load works. Every `lvc_*` export also guards its own code
  and returns its usual error status (-1 with the message in `lvc_text`, `{"ok":false,…}` for `lvc_apply`).
  Unwinding needs `panic = "unwind"`: the `native` profile builds the exports as a C library that way, while
  `release` (wasm) stays `abort` for size.
- **wasm32** cannot unwind on stable Rust. A panic hook writes the message into a fixed buffer, without allocating,
  before the trap (`lvc_panic_text`). The JS glue calls every export through a wrapper that catches the
  `WebAssembly.RuntimeError`, returns the export's error status with the recorded message, and marks the instance
  dead, so later calls fail the same way instead of entering a broken engine.

spec/CAPI.md describes the statuses.

## Where LiveCharts' quirks live

The port copies LiveCharts' quirks while the oracle encodes them (each is described where the code copies it, with
the C# names). 4b moved none of them out of the code that copies them. It moved these pieces of state, without
changing any output:

| quirk or state | before 4b | now |
|---|---|---|
| object identities for native objects (shaders, filters) | a thread-local id counter | a per-scene counter (`scene::Keys`); separator and point ids per axis and per series |
| "a gradient paint is alive" (recorder matrix tracking) | a thread-local count | a per-scene count, lowered when a collection frees the paint |
| PointStyles.s_paints, process-wide in the oracle | a thread-local cache | per chart (`Scene::style_paints`): its SKPaint takes its style at first use, so a color used as a fill in one chart and a stroke in another could differ; the oracle's specs only fill |
| ChartPoint.Empty | a new point per fetch | one per series, never changed |
| the spline's stack reads | once per window | once per point before the curve, the same values |
| a point's end of life | its last `Rc` dropping | the scene's next collection |
| `now()` under a controlled clock (epoch + clock, the oracle's `HostEngine.SetClock`) | `motion.rs` thread-locals | `motion::Time::now_ticks` |
| the real-time stopwatch | started at the process's first property read | started at an engine's first call |
| EaseOut's table | built lazily (as the C# `Lazy`) | built at compile time, bit for bit the same |

Step 8 copies these: an object twice in a series' values is one point, but the bounds count it at both positions
(`DataFactory.Fetch` is lazy, so the bounds see each position's coordinate; `Series::fetch_each`); setting a
chart's series collection restarts the series ids (`ResetNextSeriesId`: the themed colors start over), so a polar
chart's visuals collector keys series by a separate uid.

Quirks 4b left as they are: a reused `RectangleHoverArea` keeps its suggested location; a series removed while
hovered is found by index in the hover cleanup, so it can find a different series (the point id itself stays
valid); the rest are listed in the pull requests of steps 1 to 4.

## Chart kinds on the new architecture

Step 5 ported the pie chart, the first chart kind after 4b, step 6 the polar chart, step 7 the financial, box,
heat and error series and step 9 the treemap and sankey charts, without new shared state (the ownership counts did
not change); step 10 the map, whose only shared state is the parsed map above. How they fit:

- **A chart kind is an enum of per-kind state on the same `Chart`.** `Chart::kind` is a `ChartKind`: a cartesian
  chart's axes, sections and draw margin frame (`CartesianView`), IPieChartView's properties and PieChartEngine's
  bounds (`pie::PieView`), IPolarChartView's properties and axes (`polar::PolarView`), nothing (`Treemap`,
  `Sankey`: their engines keep no state between measures), or GeoMapChart's (`map::MapView`, boxed: the map, its
  projection and bounds, its paints, its heat land series and geo visuals, a land geometry per contour, the
  rotation, the hovered land and the land tooltip). A map keeps its series apart from `Chart::series`: a heat land
  series is not a `Series` (no points, no visuals of its own; it gives lands new solid paints on every measure). A
  measure takes the kind's state out of the chart while it runs (an empty cartesian view takes its place, without
  allocating), so the kind's measure borrows it next to the rest of the chart. Each kind finds its hovered points
  with its own rules (a map: the land under the pointer, `LandAreaGeometry`'s path hit test).
- **A series kind is a `SeriesKind` and its properties.** The cartesian series keep theirs in the series' fields;
  `Series::props` is a `KindProps` enum that boxes the others: `pie::PieProps` (the gauge flags, the radii, the
  push-outs, the polar label position, the gauge ring's entity) and `polar::PolarProps` (closed or not, the axes it
  scales at, the label position, the tooltip formatters), `financial::FinancialProps` (the up and down paints, OHLC
  or candlesticks), `heat::HeatProps` (the heat map, the color stops, the weight bounds, the cells' paint),
  `treemap::TreemapProps` and `sankey::SankeyProps` (the layout settings, the links, the per-node visuals). The
  error bars' settings (`ShowError`, `ErrorPaint`) box into the cartesian variant itself, set only when a spec names
  them. A cartesian series carries 16 bytes for them. The box series reuses the series' stroke, fill, padding and
  maximum bar width, as `CoreBoxSeries` declares the same properties. The stackers are keyed like C#'s
  `$"{SeriesProperties}.{stackGroup}"`, so pies, gauge rings and gauge backgrounds never share one.
- **A point keeps what only some models have in a box.** The values past the tertiary one (a candle's close and low,
  a box's first quartile, min and median), the point's error and its two error bars are a `PointMore` behind one
  pointer, allocated only for the models and series that use them.
- **A geometry kind's own properties are boxed in its geometry.** A label's state, a layout's state, the pop-up
  settings, the doughnut's seven motion properties, a candle's or a box's four values and a heat cell's color are
  one `KindState` enum behind one pointer, so a geometry carries 16 bytes for them, not six fields. The motion properties join the geometry's transitions table like the
  others (a label's background is one of them).
- **The order .NET collects visuals in is kept.** A polar chart makes new default axes on every measure; the old
  ones leave the UI when the visuals are collected, in `_everMeasuredElements`' `HashSet` order (`polar::PolarView`
  keeps it as a `NetMap`), because the order they free their canvas slots in decides the next draw order.
- **Data that is a graph stays in the entities arena.** A treemap node's children and a sankey link's ends are
  entity ids; the series' per-node maps are keyed by them. The collector traces from the values through the children
  and from the links and maps to the nodes they hold, which is what keeps them reachable in .NET (a sankey node
  removed from the values lives on in its links).
- **A hover area is an enum** (`hover::Area`: rectangle or semicircle) that fits in the rectangle's 28 bytes, so the
  cartesian points did not grow.
- **What the C# computes lazily across series is computed before the series loop.** SeriesContext measures the outer
  labels' space in the first series' Invalidate, reading every visible series. A series being measured cannot read
  the others (it is borrowed), so the chart computes it first, from the same stackers: the same value, read earlier.
- **The oracle's gauge slots** (Ext.Gauges' AfterApply) are spec loading: `spec::assign_gauge_slots` runs after a
  load, an `addSeries` and a `removeSeries`.

## How the redesign is checked

- **Conformance:** every suite outside conformance/expected-unsupported.tsv passes, bit for bit, with and without GC
  stress, and so does the formatting table.
- **The leak test** (`conformance leak`): each benchmarked spec is loaded, updated and removed repeatedly on one
  engine, and fifteen long-lived charts keep changing (data, series, pointer, per-point delays, a pie, a gauge, a
  polar chart, candlesticks with error bars, a heat map, behaviors, series instances, a reattached chart, a treemap,
  a globe, a sankey). The live heap must return to its baseline, byte for byte.
  conformance/expected-leaks.tsv is empty.
- **The report's fourth table** shows the ownership counts and the leak test, base vs head.
- **Unit tests** cover the arenas, the collector's trigger, the clock, the transitions table, the handle tables,
  re-entrancy and the panic boundary. A node test (crates/livecharts-wasm/test-glue) traps the wasm engine through
  the glue.
