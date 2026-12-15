# LiveCharts JSON spec (draft)

> Imported from the LiveCharts JSON spike, where this contract was designed and tested against LiveCharts (C#).
> In this repository, the spec loader and the shim are in `oracle/` (pull request 2); the corpus is in `corpus/`. Other paths (the harness, `compare.py`, the Python, Rust and C checks, the
> .NET wasm build, `PLAN-2-3.md`) belong to the spike and are kept as history: they say how a rule was found.

A language-neutral description of a LiveCharts chart, so hosts without .NET (JS, Python, Java...) can drive
the same engine. **Acceptance test:** every sample in `samples/` renders pixel-identical from its JSON spec
(`corpus/samples/<Group>.<Name>.json`) and from the real XAML sample (`python3 spec/compare.py`).

Code: `oracle/LiveChartsSpec` (loader), `spec/Harness` (Avalonia headless renderer + test hooks).

**Schemas** (JSON Schema draft 2020-12, generated, do not edit): `schema/livecharts.schema.json` (a chart or a
layout of charts), `schema/livecharts.ops.schema.json` (update operations), `schema/livecharts.events.schema.json`
(event messages). They are generated from the type catalog (`LiveChartsSpec/Catalog.cs`) and the LiveCharts types
themselves (`dotnet SnapshotTests.dll schema spec/schema`): every settable property of a type is a key with the JSON
shape its C# type takes (paints, colors, paddings, points, templates for delegates, enums by camelCase name);
unknown keys are rejected, as the loader rejects them. `python3 spec/tools/validate.py` validates every spec file (and the
operations inside their test blocks); `python3 spec/tools/schema_negative.py` checks that broken specs are rejected.

## 1. Principle: mirror the LiveCharts object model

- A JSON object is a LiveCharts object; its keys are the **C# property names in camelCase**
  (`dataLabelsPaint`, `minLimit`, `geometrySize`). The loader sets them through a generated accessor table
  (section 8, no runtime reflection), unknown keys are errors.
  So anything a sample sets in XAML/C# is expressible without inventing names, and the C# docs document the spec.
- `"type"` picks the class. Names follow the XAML classes without the `Xaml` prefix, camelCase:
  `XamlColumnSeries` → `"column"`, `XamlLineSeries` → `"line"`, `XamlAxis` → `"axis"`, `XamlDrawnLabelVisual`
  → `"label"`, with the same default visual (column → RoundedRectangleGeometry...).
- The root is the chart: `{"chart": "cartesian" | "pie" | "polar", "series": [...], "xAxes": [...], ...}`.
  Several charts: `{"layout": {"rows": ["*", "100"], "columns": [...]}, "charts": [{..., "row": 1}], "sharedAxes": [["idA","idB"]]}`.
- `"id"` names an object so updates, events and links can address it.
- Host-control properties (background, margin) are allowed on the chart; the host converts them.

## 2. Values

| C# | JSON |
|---|---|
| colors (SKColor, LvcColor) | `"#rgb"`, `"#argb"`, `"#rrggbb"`, `"#aarrggbb"` (alpha first, as XAML) |
| Paint | `"#hex"` (solid) or `{"type": "solid" \| "linearGradient" \| "radialGradient", ...}` (`type` required); other keys are Paint properties (`strokeThickness`, `pathEffect`, `fontFamily`...) |
| gradients | `{"type": "linearGradient", "stops": ["#a", "#b"], "start": [0, 0.5], "end": [1, 0.5], "positions": [...], "tileMode": "clamp"}`; radial: `"center"`, `"radius"` |
| path effects | `{"type": "dash", "array": [30, 20], "phase": 0}` |
| `null` | no paint / no value (`"fill": null` = `Fill="{x:Null}"`); `NaN` in C# → `null` |
| Padding / Margin | `15`, `[x, y]`, `[left, top, right, bottom]` |
| points / sizes | `[x, y]` |
| enums | name, case-insensitive; flags `"a\|b"` |
| DateTime / TimeSpan | ISO-8601 string / `"d.hh:mm:ss"` or milliseconds |
| shared values | `"resources": {"accent": "#f00"}` then `"$accent"` anywhere; `"$theme.<property>"` = a value of the chart's theme (template items) |
| rotation sentinels | `"tangent"` / `"cotangent"` (`LiveCharts.TangentAngle` / `CotangentAngle`) where a rotation is expected |
| per-type defaults (XAML styles) | `"defaults": {"axis": {...}, "line": {...}, "series": {...}}` |

## 3. Data

`"values"` on a series. The model type comes from `"modelType"` or the values:
numbers → double (`double?` with nulls = gaps); `[x, y]` → ObservablePoint; objects by keys
(`weight` → WeightedPoint, `dateTime` → DateTimePoint, `high`+`date` → FinancialPoint, `x`/`y` → ObservablePoint,
only `value` → ObservableValue); any other object → **SpecModel** (a field bag, the stand-in for custom classes).
Built-in model names for `"modelType"`: `number point weightedPoint dateTimePoint timeSpanPoint financialPoint
financialPointI errorPoint errorValue errorDateTimePoint boxValue polarPoint rangeValue observableValue object`.
Items are numbers, `[x, y]` / `[x, y, weight]` points, or objects with **named fields** (no constructor order):
box `{"max", "thirdQuartile", "firstQuartile", "min", "median"}`, error `{"y", "yError"}` (symmetric) or
`{"y", "yErrorI", "yErrorJ"}`, `{"x", "y", "xError", "yError"}`, `{"dateTime", "y", ...}`, financial
`{"date", "high", "open", "close", "low"}`, polar `{"angle", "radius"}`, range `{"low", "high"}`.

`"mapping": {"x": "=index", "y": "=model.value"}` replaces a Mapping lambda / global `HasMap` (keys: `x y weight`,
`high open close low`, or raw slots `primary secondary tertiary quaternary quinary senary`; null y = gap).
SpecModel without mapping maps `x = index, y = model.value`.

## 4. Code → templates and expressions

Lambdas become strings:
- **Template**: text with `{expr}` / `{expr:format}`: `"{value:N2} $"`, `"{model.name}"`, `"{series}\n{stacked.share:P2}"`.
  Formats are a spec-defined subset of .NET's format strings, invariant culture (section 4a); expressions are
  frozen; logic beyond a one-line formula goes to host functions (`"@name"`, section 4a).
- **Expression** (string starting with `=`): `"=index * 0.1"`, returns a value of the delegate's type.
- Expression language: literals, names, member access, calls (`abs round floor ceil sqrt pow log sin cos min max
  sign if format upper lower string isNull now date`), `- !`, `* / %`, `+ -` (text join if either side is text),
  comparisons, `&& ||`, `c ? a : b` (section 4a.4).
- Names for chart points: `value secondary tertiary quaternary quinary index series model stacked point visual`;
  labelers: `value` (the argument: double, DateTime or TimeSpan); mappings: `model index`.

`"pointStyle": {"fill": "{model.color}", "rotation": "=model.angle"}` = a PointMeasured callback that sets
properties on `point.Context.Visual` (color strings become cached solid paints, `"null"` clears).

## 4a. Formatting and logic: three tiers (decided)

Labels, tooltips and computed values come from three tiers, and there is no fourth one. Every engine (the C# oracle,
the Rust engine, any later one) implements the first two the same way, and the conformance tests check that.

1. **Templates** (`"{value}/{stacked.total}\n{stacked.share:P2}"`). Pure data, portable. They are the default for
   agents and for most charts. The format codes are a **spec-defined subset** of .NET's, in the invariant culture
   (the contract below, final since step 3 of PLAN.md). Inside the subset an engine writes exactly what .NET writes;
   a format outside it fails the load with a message that names it, never a silent fallback. A `{expr:format}`
   whose value is not a number, a date or a time span ignores the format, as .NET does for text.
2. **Expressions** (`=…`, section 4), **frozen**: the operators, `? :` and the fixed function list below. Never loops,
   variables or user-defined functions. The rule: if it does not fit in a one-line formula, it is a host function.
3. **Host functions** (`"@name"`). The spec names a function that the host registers in its own language (JS,
   Python, Rust, C#). The engine calls it per label (later: per point) with the names a template in that place
   sees (`value` for labelers; `index`, `model`... for points) and draws the text it returns (a number is written
   as an expression's result would be). A spec that uses `@name` needs a host that registered it before the spec
   loads; otherwise the load fails with an error that names the function. A name is ASCII letters, digits and `_`,
   not starting with a digit. A function that fails leaves that label empty (LiveCharts' `TryGetLabelOrLogError`).
   A function runs inside an engine call, so it must not call back into the engine: such a call returns an error
   ("the engine is busy") and does nothing, never a crash.
   The Rust engine: `engine.functions.register(name, |args| ...)` on an `Engine` value (or
   `livecharts_core::api::register_function` at the FFI edge), where `args.get("value")` reads a name and the
   function returns an expression value (`Val`). The function gets only its arguments, never the engine. The C API: `lvc_register_function`, a
   proposal (spec/CAPI.md, "Host functions"). The C# oracle has no host functions: it rejects every `@name`.

### 4a.1 Numbers

| format | text (invariant culture) |
|---|---|
| empty, `G`, `R` (`g`, `r`) | `double.ToString()`: the shortest text that reads back as the same double; scientific when the decimal exponent is ≥ 17 or ≤ −5 (`1E+17`, `1.5E-07`, two exponent digits at least; `e` for `g` and `r`); no precision allowed |
| `N[d]` | grouped by 3 with `,`, `d` decimals (default 2), `-` before a negative |
| `F[d]` | fixed point, `d` decimals (default 2), no grouping |
| `P[d]` | the value × 100 as `N[d]`, then `" %"` (`-12.50 %`) |
| `C[d]` | `¤` (the invariant currency symbol) then `N[d]`; a negative is `(¤1,234.50)` |
| `D[d]` | defined for doubles that hold an integer (|v| < 9.2e18): the digits zero-padded to `d`, `-` before a negative. Any other double is an error (.NET has no `D` for doubles; the spec defines it as `((long)v).ToString("D" + d)`) |

`d` is 0 to 99 (one or two digits); the letters may be lower case. Any other letter (`E`, `X`, `G5`...) is an error.

Rounding of `N F P C`: the **exact** decimal value of the double, rounded **half to even** at the requested digit
(`0.125` `N2` → `0.12`, `2.5` `F0` → `2`, `1.005` `N2` → `1.00` because the double is 1.00499...). A negative that
rounds to zero keeps its sign (`-0.001` `N2` → `-0.00`, `-0.0` `F0` → `-0`), as .NET Core 3.0+ does.

**Custom patterns** (any other text): one section of `0` (digit or zero), `#` (digit if significant), `.` (the
first is the decimal point), `,` (grouping between digits; trailing commas before the point or the end divide by
1000 each), `%` (× 100, written `%`), quoted text (`'…'` or `"…"`), `\x` (a literal x); any other character is
literal. Not in the subset (errors): sections `;`, exponents `E`/`e`, per mille `‰`, an unterminated quote, a
trailing `\`. Rounding: the double is first taken to **15 significant digits**, then rounded **half away from zero**
at the pattern's last digit (`0.125` `0.00` → `0.13`, unlike `N2`; `123456789012345678` `0` → `123456789012346000`).
The sign: `-` is written before the first character of the output, and only when the output is not empty; a value
that shows only zeros keeps `-` (`-0.4` `0` → `-0`, `-0.4` `#` → empty, `-0.4` `#.#` → `-.4`).

NaN and infinities, in every format: `NaN`, `Infinity`, `-Infinity`.

### 4a.2 Dates (`DateTime`, ticks of 100 ns since 0001-01-01)

| standard | pattern |
|---|---|
| empty, `G` | `MM/dd/yyyy HH:mm:ss` |
| `d` | `MM/dd/yyyy` |
| `D` | `dddd, dd MMMM yyyy` |
| `t` | `HH:mm` |
| `T` | `HH:mm:ss` |
| `g` | `MM/dd/yyyy HH:mm` |

Any other single character is an error (no `M`, `s`, `u`, `y`, `o`...). Custom patterns (two characters or more):
`d` `dd` (day), `ddd` `dddd` (`Fri`, `Friday`), `M` `MM` `MMM` `MMMM` (`Jan`, `January`), `y` `yy` `yyy` `yyyy`
`yyyyy`, `H` `HH` `h` `hh`, `m` `mm`, `s` `ss`, `t` `tt` (`A`/`P`, `AM`/`PM`), `f`… (1 to 7 fraction digits) and
`F`… (the same without trailing zeros; with nothing to write, a `.` right before it is dropped too), quoted text,
`\x`, and any character that is not a letter. Errors: any other letter (`K`, `z`, `g`...), a longer run (`HHH`,
`ddddd`), `%`, an unterminated quote, a trailing `\`. Names are English (invariant).

### 4a.3 Time spans (`TimeSpan`, ticks)

Empty and `c`: `[-][d.]hh:mm:ss[.fffffff]`. Custom patterns: `d` to `dddddddd` (days, zero-padded), `h` `hh`, `m`
`mm`, `s` `ss`, `f`… and `F`… (1 to 7), quoted text and `\x`; every other character must be quoted or escaped
(`hh\:mm\:ss`), as in .NET. Errors: any other single-character format (`g`, `G`, `T`, `h`...), any other unescaped
character, a longer run, `%`.

### 4a.4 Expressions (frozen)

Values: numbers (double), text, true/false, null, dates and time spans (from the chart). Operators by precedence:
`c ? a : b` (right-associative), `||`, `&&`, one comparison (`< <= > >= == !=`, not chained), `+ -`, `* / %`, unary
`- !`, then literals (`1.5`, `1e3`, `'text'`, `"text"` with `\n \t \'` `\"` escapes, `true`, `false`, `null`),
names with member access (`model.name`, `model.tags.1`), calls and parentheses.
- Numbers: every operand goes through `Num`: null → NaN, true → 1, text → `double.Parse` (invariant: `" 12.5 "`,
  `"1,000"`, `"1e3"`, `"Infinity"` parse; anything else is an error), a date or a time span is its ticks. `/` and
  `%` follow IEEE (`1/0` = Infinity, `-7 % 3` = -1).
- `+` joins text when either side is text (`null` joins as empty, a number as `double.ToString()`, `true` as
  `True`, a date as its `G` text); otherwise it adds numbers.
- `==`/`!=`: as text when either side is text; null equals only null; otherwise as numbers (NaN ≠ NaN).
- Truth (`!`, `&&`, `||`, `?`, `if`): null false, text non-empty, a number ≠ 0, a bool itself. `&&` and `||` give
  true or false.
- Functions (a call with another name or another argument count fails the load): `abs(x)`, `round(x)` and
  `round(x, d)` (`Math.Round`: half to even; with `d` (0 to 15) the value is scaled by 10^d first, so
  `round(2.675, 2)` = 2.68 and `round(1.005, 2)` = 1; any other `d` is an error), `floor(x)`, `ceil(x)`, `sqrt(x)`,
  `pow(x, y)`, `log(x)` (natural), `log(x, base)`, `sin(x)`, `cos(x)`, `min(a, b)`, `max(a, b)` (NaN wins), `sign(x)`
  (-1, 0, 1; NaN is an error), `if(c, a, b)`, `format(v, f)` (the tier 1 formats; a literal `f` is checked at load;
  text or null ignores `f`), `upper(v)`, `lower(v)` (invariant), `string(v)`, `isNull(v)`, `now()` (the clock as a
  date, below), `date(v)` (ticks to a date; a date stays one; outside 0001 to 9999 is an error).
- An expression's result is used as it is where the property takes a value; where text is needed, `ToString()`
  (numbers as `double.ToString()`, `True`/`False`).

`now()` is the local wall clock while the clock is real. While a host controls the clock (`lvc_set_clock(ms)`), it is
the Unix epoch (1970-01-01T00:00:00) plus `ms` milliseconds, so a spec that shows it is reproducible: the conformance
driver always controls the clock (General.RealTime's tooltip title reads it).

### 4a.5 The formatting conformance table

`conformance/formatting.tsv`, generated by `oracle formats` (oracle/Oracle/FormatTable.cs) from the C# loader, holds
every format code above crossed with values (zero, -0, negative, large, small, rounding edges, NaN, infinities),
the date and time span patterns, error rows (formats and expressions outside the subset), and expression and
template rows. Every engine must give the same result on every row: the Rust check is `cargo test` (formats.rs) and
`conformance run --formats`, which CI reports beside the suites.

Culture: invariant by default. A spec-level `"culture"` setting, with the culture data delegated to the platform
(browser `Intl`, the OS) so that the engines carry no locale tables, is **proposed, not decided**.

## 5. Test-only block (ignored by real hosts)

`"test": {"inject": true}` — samples with unseeded random / date-dependent data: the harness copies the values
the real sample rendered into the spec's series (by chart and series order) before rendering. The spec must still
carry representative literal values so it stands alone.
`"test": {"pointer": [x, y]}` — move the pointer there on both (tooltips, crosshairs, hover states).
`"test": {"crop": true}` — the sample view has more than the chart (buttons, text): the ref is cropped to the
bounds of its chart(s) and the spec renders at that size; `pointer` is then relative to the chart.

## 5a. Update API (`LiveChartsSpec/Runtime.cs`)

After the first render, the host changes the chart with JSON operations addressed by `"id"` (a JSON array
applies several in order; `"if": false` skips one, for host-evaluated conditions):

| op | fields | does |
|---|---|---|
| `set` | `target`, `path` (`"values"`, `"fill"`, `"xAxes.0.minLimit"`), `value` | sets any property at any depth (numbers index lists) |
| `append` / `insert` | `target`, (`index`), `values: [...]` | adds items to a series' values |
| `remove` | `target`, `index` (negative = from the end), `count` | removes items |
| `replace` | `target`, `index`, `value` | puts a new item at `index` |
| `update` | `target`, `index` or `key`, `fields: {...}` | changes fields of an item in place (the point animates) |
| `clear` | `target` | removes every item |
| `addSeries` / `removeSeries` | `target` = chart id, `value` = series spec / `series` = id or index | |
| `command` | `target`, `name`, `args` | engine commands, a fixed list: `rotateTo` (map: `{"longitude", "latitude", "durationMs"?}`, animated), `pixelsToData` / `dataToPixels` (cartesian: `{"point": [x, y], "xAxis"?, "yAxis"?}`, returns `[x, y]`) |
| `style` | `target`, `index`, `set` | visual properties of one point (`fill`, `stroke`...), `null` restores the series paint |

**Keyed series** (`"key": "name"` on the series): `set` of `values` reuses the item with the same key and updates its
fields, so points keep their identity and animate to their new place (racing bars), as re-sorting the same
objects does in C#.

## 5b. Event channel

The engine emits JSON messages `{"event": ..., "chart": id, ...}`:
- `pointerDown` / `pointerMove` / `pointerUp` — when the host forwards input (`Runtime.Pointer(chart, kind, x, y, pressed)`,
  the same call that drives the engine): `pointer [x,y]`, `pressed`, `data [x,y]` (cartesian: pixels → data),
  `points` (the points under it). A host handler gets everything it needs without calling back.
- `dataPointerDown`, `hoveredPointsChanged` (+`previous`), `updateStarted` — the core chart events.
- `propertyChanged` — for `"watch": [{"target": id, "properties": ["minLimit", "maxLimit"]}]` (axis limits after zoom/pan...).
A point is `{"series": id-or-null, "seriesName", "index", "value", "secondary", "model"}`.

**Delivery (the Rust engine).** Events never call into the host mid-call. The engine queues them per document and runs
the spec's own handlers (5d) when the chart call that raised them reaches a point where LiveCharts' handler would run:
after a pointer handler, between the hover states and the tooltip (`hoveredPointsChanged`), at the end of a measure
(`updateStarted`). The host then drains them, oldest first (`Engine::events`; the wasm export `lvc_events`; lvc.h's
`lvc_poll_event`), after the call returns; at most 4,096 wait, the oldest are dropped. One difference from C#: an
operation a handler runs that requests an update requests a new one, instead of joining the update of the call that
raised the event.

**Dynamic tests** (`corpus/dynamic/*.json`, `LVC_SPEC_DIR=dynamic python3 spec/compare.py`): the real sample and the
spec run side by side; the spec side only uses the update API and events, as a real host would.
`"test": {"steps": [...], "on": {...}, "crop": true, "inject": true}`:
- a step: `{"ref": {"invoke": "AddItem"} | {"set": "Prop", "value": v}, "spec": [ops], "click"|"move": [x,y], "drag": [[x1,y1],[x2,y2],...], "wheel": [x,y,deltaY] | [[x,y,deltaY],...], "pinch": [x,y,scale] | [[x,y,scale],...], "leave": true, "button": "secondary", "chart": id | index, "wait": ms, "reattach": true}`;
  the pointer input goes to the step's `chart` (the first chart by default), in this order: the click, the move, the
  drag (a pressed move to each point after the first), the wheel steps (deltaY < 0 zooms in, > 0 out, one step each),
  the pinch steps (the scale since the previous step: above 1 zooms in) and the leave; `"button": "secondary"`
  presses the secondary button for the click and the drag (a zooming section, `zoomMode`);
  `reattach` takes every chart out of the view and puts it back (Unload, then Load: the chart disposes its canvas and
  measures again, as when a tab is switched; the host form is `detach` then `attach`);
- event handlers are the spec's own `"on"` (section 5d), run by the engine; the test only drives input;
- `"$ref.c.s"` / `"$ref.c.s.i"` = series values / one item of the real sample after the step's ref action;
  `"$vm.Name"` = a view-model property (random colors...). The op shape is the spec's; only data the sample
  generated randomly comes from the real sample.
- `"crop": true` compares only the charts' area (views with buttons); pointer positions are then chart-relative.

## 5c. Animations (the acceptance test includes them)

LiveCharts' main feature is animation, so "same output" means **every frame**, not only the final one.
`Harness/Animation.cs` runs the real sample and the spec with animations on and LiveCharts' animation clock
under control (`CoreMotionCanvas.DebugElapsedMilliseconds`, the clock the CoreTests animation baselines use):
both open with the clock frozen at 0, then the clock advances (every 50 or 100 ms) and both windows are captured at
the same animation time; frames are compared exactly. Outputs: `<name>.anim.json` (diff per frame) and
`<name>.film.png` (ref row, spec row, diff row).

- `LVC_ANIM=1 python3 spec/compare.py` — the intro animation of every spec (frames 0..1200 ms).
- `LVC_SPEC_DIR=animation python3 spec/compare.py` — `corpus/animation/*.json`, with
  `"test": {"animation": {"frames": {...}, "setup": [ref actions], "events": [{"at": ms, "ref": ..., "spec": [ops]}], "follow": bool}}`.
  An event's data change happens at a fixed animation time on both sides (the clock stays frozen while they re-measure),
  so overlapping, interrupted transitions are compared too.
- **follow** (default on for `LVC_ANIM=1`): data the real sample changes by itself (random timers) is mirrored to the
  spec as in-place `update`/`replace` operations at the same animation time, and pending measures on both sides are
  flushed before the clock advances (LiveCharts throttles measures in real time).
- `"setup"` runs ref actions right after the sample view is created (stop its timers: `IsReading = false`), and
  `$changed.c.s` / `$changedItem.c.s` find the item a ref action replaced (by identity, values may be equal).
- Ref action `{"button": "Name"}` (Animation and Steps): clicks a named button of the real view, for samples whose
  handlers live in code-behind instead of a view-model command (Maps/OrthographicWorld: `CoreChart.RotateTo`).
- An event's `"move": [x, y]` moves the pointer on both windows after the ref action and the ops (chart-relative with
  `crop`), so tooltips and hover states animate on the same clock (General/Tooltips).
- follow re-checks the real sample's data after capturing a frame: a sample timer can fire on the dispatcher between
  the mirror and the capture (Maps/World randomizes every 500 ms of real time; 1 to 3 isolated frames per run differed
  by a whole set of land colors). When the data moved, the change is mirrored again and both frames are recaptured,
  still at clock t.

What this found and fixed in the spec:
- **Identity.** A custom data item (`SpecModel`) must be a chart entity (`IChartEntity`, as `ObservableValue`):
  LiveCharts ties a visual to its entity, so re-sorted items slide to their new places (racing bars). With a plain
  model + Mapping, visuals stay at their index and the data jumps between them — final frames were identical,
  every transition frame was not.
- **Engine commands animate.** `RotateTo` on a globe is an animated command, not a final state: the spec form is the
  host sending it (`{"op": "command", "target": "map", "name": "rotateTo", "args": {"longitude": lon, "latitude": lat}}`),
  not setting the end `center`.
- **Replace vs set.** Replacing one item (`replace`) and replacing the whole values (`set`) end the same but animate
  differently; a host must use the operation that matches what changed.

## 5d. Behaviors (events in the spec)

Interactions that are part of the chart travel in the JSON, so every host (JS, Python...) runs them the same way, with
no host code: `"on"` maps an event (`pointerDown`, `pointerMove`, `pointerUp`, `dataPointerDown`, `hoveredPointsChanged`,
`updateStarted`, `propertyChanged`), optionally `event@chartId`, to update operations the engine runs when it emits it.
Values starting with `=` are expressions (section 4), all evaluated before the operations run; they see `event` (the
payload, section 5b), `ids` (objects by id: `ids.thumb.xj`), `state`, and `item` in an operation with
`"forEach": "=event.points"`. `"if"` skips an operation. `"state"` holds named values behaviors read (`state.isBig`) and
change with `{"op": "state", "set": {...}}` — enough for toggles and counters; anything beyond event → operations stays
host code (the host receives the same events). **Boundary (decided):** the spec describes the chart and its own
interactions; timers, conditions, loops, randomness, data fetching and application logic belong to the host language,
which changes the chart by sending update operations. The schema will not grow language features.

```json
"on": {"pointerDown": [{"op": "append", "target": "points", "values": [["=event.data.0", "=event.data.1"]]}]}
```
(Events/AddPointOnClick.) Linked charts (General/Scrollable: `pointerMove@scroll` moves the thumb and the main axis
limits), per-point styling from hover and clicks (Events/Tutorial: `forEach` + `style`), and toggles (General/DrawOnCanvas):

```json
"state": {"isBig": false},
"on": {"pointerDown": [
  {"op": "set", "target": "circle", "path": "radius", "value": "=state.isBig ? 20 : 70"},
  {"op": "state", "set": {"isBig": "=!state.isBig"}}]}
```
**Animatable variables and element animations**: a `drawnGeometry` declares `"vars": {"radius": 20}` (animatable numbers
its draw commands read by name, what a C# geometry's own `[MotionProperty]` floats are); any drawn element takes
`"animation": {"duration": 800, "easing": "bounceOut"}` (= `element.Animate(new Animation(...))`); behaviors change a
variable with `set` on the element's id. All four interactive samples run from their JSON alone and match the real sample
frame by frame (`corpus/dynamic`, `corpus/animation/General.DrawOnCanvas.json`).

## 6. Rules for extending the spec

1. **Generic, never sample-specific.** No sample names in code; each new concept must make sense for any chart.
2. **New types** go in a new file `LiveChartsSpec/Ext.<Area>.cs` that registers factories in `Registry.Types`
   from a `[ModuleInitializer]`. Edits to the core files (Spec, Registry, Data, Templates, Expr) must be small,
   additive, and keep the build green (others build the same sources). No reflection in loader code: use
   `Reflect` (section 8), list a new type in the `Catalog` (or `TableGen.ExtraRoots`) and run `gentable`.
3. **Document every new concept** in section 7 below: JSON shape, meaning, the C# it replaces, samples using it.
4. Prefer, in order: plain properties → templates/expressions → declarative structures → a documented escape hatch.
5. Dynamic behaviour (timers, buttons, streaming): render the initial state for now and record what the sample does
   in `spec/inventory/updates.md` (the update API and event channel are designed separately).
6. Target `SAME` (0 differing pixels). Anything else goes in `spec/STATUS.md` with the cause.

## 7. Extensions

(Each porter appends here.)

### 7.p1 Geometries, animation, range/date data (porter p1)

**Series geometries** (`LiveChartsSpec/Ext.Geometries.cs`). `"geometry"` on a series picks the point visual:
- `"geometry": "star"` — a built-in geometry by name (`StarGeometry`, `DiamondGeometry`...).
- SVG path: plain series properties, `"geometry": "variableSVGPath", "geometrySvg": "M12 3 L..."` (C#:
  `x:TypeArguments="x:Double, draw:VariableSVGPathGeometry" GeometrySvg="{Binding Path}"`, or a class deriving
  `BaseSVGPathGeometry` with a fixed path — same pixels). `SVGPoints.*` constants are written out literally.
- Procedural: `"geometry": {"draw": [commands]}` replaces a C# class deriving `BoundedDrawnGeometry` that draws on
  the SkiaSharp canvas. Commands draw with the paint the series assigns (fill/stroke/geometryFill...):
  `{"rect": [x, y, w, h]}`, `{"line": [x1, y1, x2, y2]}`, `{"circle": [cx, cy, r]}`, `{"oval": [x, y, w, h]}`,
  `{"path": "M...", "bounds": [x, y, w, h], "fit": false}` (an SVG path placed in a box, default the visual's
  bounds, as BaseSVGPathGeometry places it), `{"for": "i", "from": e, "to": e, "step": e, "draw": [...]}` (repeats
  while i < to, or > to for a negative step). Arguments are numbers or expressions (section 4 language, the
  leading `=` optional): names `x y width height` (the visual's bounds) and loop variables.
  ```json
  "geometry": {"draw": [
    {"rect": ["x", "y", "width", "height"]},
    {"line": ["x", "y", "x + width", "y + height"]},
    {"line": ["x + width", "y", "x", "y + height"]}]}
  "geometry": {"draw": [{"for": "i", "from": "y", "to": "y + height", "step": 5,
                          "draw": [{"line": ["x", "i", "x + width", "i"]}]}]}
  ```
  The loader builds the series with the generic `DrawnGeometry` visual; the program travels as the series'
  `GeometrySvg` (the visual implements `IVariableSvgPath`), so every visual the series creates gets it, legend and
  tooltip miniatures included. Samples: Lines/Custom, StepLines/Custom, Bars/Custom (also fits Scatter/Custom and
  the CustomSkiaShape of General/VisualElements: three `circle` commands).

**Per-point styling**: `"pointStyle"` (section 4) covers PointMeasured callbacks that set visual properties,
e.g. `"pointStyle": {"rotateTransform": "=model.rotation"}` (Lines/CustomPoints), `{"fill": "{model.color}"}` (Bars/Race).

**Easing names** (`Ext.Animation.cs`): any `Func<float, float>` easing property (`easingFunction` on charts and
series...) takes a name of `EasingFunctions`, camelCase: `"bounceOut"`, `"cubicInOut"`, `"lineal"`; builders with
arguments: `"customElasticOut(1.5, 0.6)"`, `"cubicBezier(0.25, 0.1, 0.25, 1)"` (= `EasingFunctions.Build<Name>(args)`).
A string starting with `=` is an expression of the time (`value`).

**`"pointAnimation"`** on a series: `{"duration": 3000, "easing": "customElasticOut(1.5, 0.6)", "delay": "=index / count"}`
— the transition each point visual uses. Replaces a PointMeasured callback calling
`point.Context.Visual.SetTransition(new Animation(easing, duration))`. `duration`: ms or TimeSpan string;
`delay` (optional): expression over the point (formatter names plus `count` = number of values) giving the fraction
of the duration the point waits: eased time = `easing((t - delay) / (1 - delay))`, 0 before. Sample: Bars/DelayedAnimation.
(Not verifiable by the pixel test, which disables animations.)

**Extension hook for series keys**: `Registry.SeriesKeys["name"] = (series, json, ctx) => ...` — Ext files add
series-level keys that are not properties (like `pointStyle`), called after properties and values are set.

**Range data**: objects with exactly `low` and `high` infer `RangeValue` (rangeLine, rangeColumn, rangeRow):
`{"low": 8, "high": 16}`. Formatters read `tertiary` (low) and `value` (high):
`"yToolTipLabelFormatter": "{tertiary:0}°C → {value:0}°C"`. Samples: Lines/Range, Bars/Waterfall, Bars/Gantt.

**Dates as numbers**: an ISO date string where the model expects a number is its ticks (the LiveCharts date
convention, the one DateTimeAxis reads): `{"low": "2026-06-01", "high": "2026-06-06"}` = `new RangeValue(d1.Ticks, d2.Ticks)`.
Expression function `date(ticks)` turns ticks back into a DateTime for formats: `"from {date(tertiary):MMM dd} to {date(value):MMM dd}"`.
Sample: Bars/Gantt.

**Stacked series**: `stackedArea`, `stackedStepArea`, `stackedColumn` with `"stackGroup": n`; formatters read
`stacked.share`, `stacked.total`... (`"{value:N} ({stacked.share:P})"`). Samples: StackedArea/*, StackedBars/*.

**`"drawMarginFrame"`** (`Ext.Frame.cs`): `{"type": "drawMarginFrame", "fill": "#32dcdcdc", "stroke": "#64b4b4b4"}`
= `DrawMarginFrame="{lvc:Frame ...}"`. Samples: Lines/Area, Lines/Padding, StepLines/Area.

**Test harness additions**: `"test": {"crop": true}` (section 5) for views with buttons around the chart
(…/AutoUpdate, …/Properties). With `"test": {"inject": true}` and `"key": "name"` on a series, injected items are
merged with the spec item of the same key, so fields the real model only exposes as objects (a paint → `"color"`)
survive the injection.

### 7.p2 Pies, gauges, polar, financial/error/box/heat data, treemap, sankey, custom labels (porter p2)

**Gauges** (`LiveChartsSpec/Ext.Gauges.cs`), named after the XAML gauge classes; every other key is a
PieSeries property, and the pie chart's `minValue`/`maxValue`/`maxAngle`/`initialRotation` shape the gauge:
- `{"type": "gauge", "gaugeValue": 30, ...}` = `XamlGaugeSeries`: one ring of a solid gauge, a
  `PieSeries<ObservableValue>(isGauge: true)` whose values hold `gaugeValue` in its own slot (its position among
  the chart's non-fill pie series) and null in the others. The slots are assigned once the chart's series are set
  (`Spec.AfterApply` hook below), as `XamlGeneration.SetupGaugeSeries` does on every measure.
- `{"type": "gaugeBackground", ...}` = `XamlGaugeBackgroundSeries`: the track behind the rings,
  `PieSeries<ObservableValue>(isGauge: true, isGaugeFill: true)`, `zIndex` -1, fill series, not in the legend,
  a 0 per ring. Omit it for no track (Gauge5); `"fill": null` keeps it but paints nothing.
- `{"type": "angularGauge", "gaugeValue": 60, ...}` = `XamlAngularGaugeSeries`: one colored section, values
  `[gaugeValue]`, `hoverPushout` 0, not hoverable, no data labels, no animation, `isRelativeToMinValue`.
- `{"type": "needle", "value": 45, "width": 20}` = `XamlNeedle` (`NeedleVisual`) and
  `{"type": "angularTicks", "labelsSize": 16, "outerOffset": 65, "ticksLength": 20, ...}` = `XamlAngularTicks`
  (`AngularTicksVisual`), both in the chart's `visualElements`.
**`gaugeValue` is live**: `{"op": "set", "target": "south", "path": "gaugeValue", "value": 70}` changes a ring's (or an
angular section's) value in place, so it animates; the host never needs the ring's slot. Rings added or removed at
runtime (`addSeries` / `removeSeries`) re-slot the others. Checked by `spec/consistency/Gauge.*.json` (a gauge changed
at runtime renders exactly like the gauge built that way; AotCheck renders both) and by the Gauge5 animation test.
The public C# equivalent of the solid/angular sets is `GaugeGenerator.BuildSolidGauge(...)` /
`BuildAngularGaugeSections(...)` with `GaugeItem`s (same series flags and values). `"defaults": {"gauge": {...}}`
shares settings between rings. Samples: Pies/Gauge1..5, Pies/AngularGauge.
```json
"series": [
  {"type": "gauge", "name": "Vanesa", "gaugeValue": 30, "innerRadius": 20, "dataLabelsPosition": "start"},
  {"type": "gauge", "name": "Charles", "gaugeValue": 50, "innerRadius": 20, "dataLabelsPosition": "start"},
  {"type": "gaugeBackground", "innerRadius": 20}]
```

**Custom data labels** (`Ext.Labels.cs`): `"dataLabel": {"draw": [commands], <LabelGeometry properties>}` on any
series replaces a C# class deriving `LabelGeometry` that overrides `Draw` (a series declared with a third type
argument, `XamlPieSeries<double, DoughnutGeometry, SvgLabel>`). The series is built with that third argument
(`DrawnLabelGeometry`); the commands are the drawing commands of 7.p1 and see `x y` (the label's anchor),
`width height` (0), `text`, `textSize`. The other keys (`"translateTransform": [-25, -25]`...) are set on every
label when its point is measured (what the sample's PointMeasured handler does). Per-series content (an icon
path, a caption) is written in that series' own `labelGeometry`. Sample: Pies/Icons (SVG icon + caption):
```json
"dataLabel": {"translateTransform": [-25, -25], "draw": [
  {"path": "M21.25 11.031h...", "bounds": ["x", "y", 50, 50], "paint": "#F5F5F5"},
  {"text": "Chrome", "at": ["x", "y - 10"], "paint": "#F5F5F5", "size": 16, "bold": true}]}
```
Two additions to the drawing commands of 7.p1 (`Ext.Geometries.cs`), usable by procedural geometries too:
- `"paint"` on any command: draw it with its own paint instead of the series paint (what a C# `Draw` override
  does with `new SKPaint {...}`): `"#rrggbb"` (fill) or `{"color", "style": "fill" | "stroke", "strokeThickness"}`.
- `{"text": "Chrome", "at": [x, y], "size"?: 16, "bold"?: true}`: text at a baseline point; `{..}` parts are
  templates over the command names (`"{text}"` = the label's text).

**Treemap and sankey** (`Ext.Hierarchy.cs`): `"chart": "treemap"` (TreemapChart) and `"chart": "sankey"`
(SankeyChart) hosts.
- Treemap: `{"type": "treemap", "modelType": "treemapNode", "values": [{"name": "Asia", "children":
  [{"value": 1400, "name": "China"}, ...]}]}` — `TreemapNode` objects (an inner node's value 0 = the sum of its
  leaves). Sample: Treemaps/Basic.
- `{"type": "sankey", "values": [{"name": "Bills"}, ...], "links": [{"source": "Bills", "target": "Savings",
  "weight": 80}], "nodeWidth": 14, ...}` = `XamlSankeySeries` (`SankeySeries<SankeyNode>`). C# links hold the node
  objects; in JSON a link's `source`/`target` name a node by its `"id"` when it has one, else by its `"name"`
  (duplicate names need ids). Sample: Sankeys/Basic.
- `"modelType"` names added: `treemapNode`, `sankeyNode` (`Data.Models` lets Ext files register model names).

**Heat legend**: `"legend": {"type": "heatLegend", "badgePadding": [30, 20, 8, 20]}` = `<draw:SKHeatLegend .../>`.
`"heatMap": ["#FFF176", "#2F4F4F", "#0000FF"]` on a heat series = `{lvc:ColorArray ...}` (LvcColor[]). Sample: Heat/Basic.

**Data notes** (no new concept, how the samples map): pie series from a `SeriesSource` + template are one
`"pie"` series per item, `SeriesName` → `"name"`; nested pies are series with `null` in the other rings' slots
(`[null, null, 43]`). `LiveCharts.TangentAngle` / `CotangentAngle` are `"tangent"` / `"cotangent"` (section 2). Polar points: `"modelType": "polarPoint"` with `{"angle", "radius"}`.
Box and error points use named fields (section 3).

**Loader changes** (core files, small):
- `Spec.Convert`: a JSON object for a type with no parameterless constructor (ErrorPoint, ErrorDateTimePoint) fills
  the constructor whose parameter names are all keys, then sets the remaining keys as properties (so injected
  objects and named-field items work for these models).
- `Spec.AfterApply` (list of `(chartView, ctx)` callbacks run at the end of `Spec.Apply`): for extension types
  that depend on the whole chart (gauge slots). Note: series added later through the runtime (`addSeries`) do not
  re-run it.
- `Registry.LabelType` (spec → label type or null): lets an Ext pick the series' third generic argument.
- Templates: `series` is null (not an error) for the empty points LiveCharts creates for null values (pie outer
  labels measure every point, empty ones included).
- Harness `SpecView`: chart kinds `treemap`, `sankey`.

### 7.p3 Axes, sections, visual elements, visual states, tooltip/legend templates, maps (porter p3)

**Scaled axes** (`Ext.Axes.cs`), named and shaped as the XAML classes (the generated `Interval` /
`DateFormatter` / `TimeFormatter` / `LogBase` properties are not C# properties of the axes, so the factory takes
them); every other key is an Axis property:
- `{"type": "dateTimeAxis", "interval": "1.00:00:00", "dateFormatter": "{value:MMMM dd}"}` = `XamlDateTimeAxis`
  (`new DateTimeAxis(interval, formatter)`: UnitWidth and MinStep = interval ticks; `value` is the label's DateTime).
  Defaults as XAML: 1 day, `"{value:d}"`.
- `{"type": "timeSpanAxis", "interval": "0:0:0.001", "timeFormatter": "{value:fff}ms"}` = `XamlTimeSpanAxis`
  (defaults 1 ms, `"{value:fff}ms"`).
- `{"type": "logarithmicAxis", "logBase": 10}` = `XamlLogarithmicAxis`. The data side of a log scale is a mapping:
  `"mapping": {"x": "=model.x", "y": "=log(model.y, 10)"}` (= the sample's global `HasMap<LogarithmicPoint>`).
Samples: Axes/DateTimeScaled, Axes/TimeSpanScaled, Axes/Logarithmic, General/RealTime.
Other axis samples need no new concept: crosshairs (`crosshairPaint`, `crosshairLabelsBackground`, ...),
`customSeparators`, styles (`separatorsPaint` with `pathEffect`, `subseparatorsPaint`, `zeroPaint`, `ticksPaint`),
`labelsRotation`, `matchAxesScreenDataRatio`, several Y axes + `scalesYAt`, `sharedAxes` (Axes/Shared).
XAML `{lvc:SolidColorPaint FontFamily=..., FontWeight=...}` keeps only the family (the markup extension replaces the
weighted typeface with `SKTypeface.FromFamilyName(family)`), so the spec writes `"fontFamily"` alone.

**Visual states** (`Ext.VisualStates.cs`): `"visualStates"` on a series = XAML `AdditionalVisualStates`
(`ChartPointState` + `Set`) plus the PointMeasured code that calls `VisualStates.SetState/ClearState`:
```json
"visualStates": {
  "Danger":      {"when": "=value > 5", "set": {"fill": "#f00"}},
  "LabelDanger": {"when": "=value > 5", "element": "label", "set": {"paint": "#f00", "textSize": 30}},
  "Hover":       {"set": {"dropShadow": {"type": "dropShadow", "dx": 4, "dy": 4, "sigmaX": 16, "sigmaY": 16, "color": "#00f"}}}
}
```
`set`: property → value on the element, converted to that property's type (the setters are built when the first
point is measured, when the visual/label types are known). `when` (optional): expression over the point, the state is
set while true and cleared otherwise, on every measure; without it the state is activated by the engine (the
built-in `"Hover"` state, which a user state replaces, as in XAML) or by the host. `element`: `"visual"` (default)
or `"label"`. `{"type": "dropShadow", "dx", "dy", "sigmaX", "sigmaY", "color"}` = `LvcDropShadow` (`{lvc:Shadow '4, 16, #00f'}`).
Sample: General/ConditionalDraw.

**Drawn elements and visual elements** (`Ext.Visuals.cs`). Drawn elements mirror the SkiaSharpView classes
(type = class name camelCased, keys = properties): any `*Geometry` class (`rectangleGeometry`, `circleGeometry`,
`diamondGeometry`, `labelGeometry`, `variableSVGPathGeometry` with `"svgPath"`...), `drawnGeometry` (the 7.p1
drawing commands, `"draw": [...]`), layouts `stackLayout` / `absoluteLayout` (`"children": [...]`), `tableLayout`
(`"cells": [{"row", "column", "content", "horizontalAlign"?, "verticalAlign"?}]`) and `container`
(`"content"`, `"geometry": {"fill", "stroke"}` = the container's shape).
A visual element (a C# class deriving `Visual` that returns a `DrawnElement` and places it in `Measure`):
```json
"visualElements": [
  {"type": "visual", "x": 100, "y": 100, "element": {"type": "rectangleGeometry", "width": 40, "height": 40, "fill": "#f00"}},
  {"type": "visual", "x": 5, "y": 5, "locationUnit": "chartValues", "element": {...}},
  {"type": "visual", "x": 400, "y": 100, "element": {"type": "tableLayout", "cells": [{"row": 0, "column": 0, "content": {"type": "labelGeometry", "text": "A"}}]}}
]
```
`x`/`y` (optional) are applied on every measure, in pixels (default) or chart values (`"locationUnit": "chartValues"`,
scaled with `scalesXAt`/`scalesYAt` = `ScaleDataToPixels`); `zIndex` as Visual. Maps: `{"type": "geoVisual",
"longitude": -74, "latitude": 40.71, "visual": {visual}}` = `GeoVisualElement`. A geometry drawn straight on the
canvas from UpdateStarted (General/DrawOnCanvas, a `MotionGeometry` at data (5, 5)) is the same visual with
`locationUnit: chartValues`. Samples: General/VisualElements, General/DrawOnCanvas, Maps/MarkersOnMap.

**Tooltip and legend templates** (`Ext.Visuals.cs`): `"tooltip": {"type": "tooltip", ...}` and
`"legend": {"type": "legend", ...}` replace C# classes deriving `SKDefaultTooltip` / `SKDefaultLegend` that override
`GetLayout`/`Initialize`. `"layout"`: the outer stackLayout; `"item"`: a drawn element built once per found point
(tooltip) or per series shown in the legend. Inside `item`, string properties are templates and `"=..."` values
expressions, evaluated per item (tooltip: the formatter names `value model series index...`; legend: `series` =
name, `visible`, `index`); `{"type": "miniature", ...}` = `series.GetMiniatureGeometry(point)` with the given
properties set. A paint written `"$theme.tooltipTextPaint"` is that property of the chart's theme. Tooltip keys:
`wedge`, `wedgeThickness`, `fill`, `stroke` (the popup shape), `easing`, `animationsSpeed`.
```json
"tooltip": {"type": "tooltip", "wedge": 5, "wedgeThickness": 2, "stroke": {"type": "solid", "color": "#64b4b4b4", "strokeThickness": 3},
  "layout": {"type": "stackLayout", "orientation": "vertical"},
  "item": {"type": "stackLayout", "orientation": "horizontal", "children": [
    {"type": "miniature"},
    {"type": "labelGeometry", "text": "{value:C2}", "paint": "$theme.tooltipTextPaint", "textSize": 15},
    {"type": "variableSVGPathGeometry", "svgPath": "{model.geometry}", "fill": "$theme.tooltipTextPaint", "width": 30, "height": 30}]}}
"legend": {"type": "legend", "layout": {...}, "item": {"type": "stackLayout", "opacity": "=visible ? 1 : 0.5",
  "children": [{"type": "miniature", "height": 40}, {"type": "labelGeometry", "text": "{series}", "textSize": 20}]}}
```
Samples: General/TemplatedTooltips, General/TemplatedLegends.

**Maps** (`Ext.Maps.cs`; harness chart kind `"chart": "map"` = GeoMap, its keys are GeoMap properties:
`mapProjection`, `minLatitude`..., `title`, `legend` with p2's `heatLegend`):
- `{"type": "heatLand", "name": "...", "lands": [{"name": "bra", "value": 13}], "heatMap": [...], "colorStops": [...]}`
  = `HeatLandSeries` (a land's name is the map feature's shortName).
- `"activeMap": {"type": "geoJson", "source": "assets/mexico-states.geojson"}` (a resource path relative to the
  spec; the host resolves it through `SpecResources.Open`) or `{"type": "geoJson", "data": {...geojson}}`
  = `Maps.GetMapFromStreamReader(...)`. No activeMap = the built-in world map.
- `"center": [-95, 35]` (maps): where the globe looks, the end state of the `rotateTo` command.
Samples: Maps/World, OrthographicWorld, RotatingOrthographic, CustomMap, MarkersOnMap, Test/ChangeSeriesInstance, Test/Dispose.

**Loader changes** (core files, small):
- `Spec.ChartKeys["name"] = (chartView, json, ctx) => ...`: chart-level keys that are not chart properties
  (the chart twin of `Registry.SeriesKeys`); used by the map `center`.
- `Registry.ApplyTypeDefaults` (public wrapper of the `"defaults"` logic) for extension factories.
- Resources (`"$name"`) now resolve inside paint objects (`{"type": "solid", "color": "$blue"}`) and gradient stops.
- Margins/paddings accept `null` entries = Auto (`"drawMargin": [70, null, null, null]` = `{lvc:Margin '70, Auto, Auto, Auto'}`).
- `"label"` removed from the meta keys: it is a real property (`RectangularSection.Label`), it was silently dropped.
- Expression function `now()` (DateTime.Now), for clock-relative formatters (General/RealTime: `"=(now() - value) /
  10000000 < 1 ? 'now' : format((now() - value) / 10000000, 'N0') + 's ago'"`).
- Harness: `map` chart kind; `inject` also captures/injects map `lands`; capture locks on the chart's SyncContext
  (data written from other threads); crop bounds are clipped to the window (charts that overflow it).

### 7.probe Property probe (every schema key, C# vs JSON)

`spec/PropertyProbe` renders every key of the schema three ways (base, C# object graph, JSON through the loader) and
classifies it; results in `spec/results/probe.json`, summary and lists in `spec/PROBE.md`. What it changed in the spec:
- **Gauges and sankey take every series key the schema lists.** `mapping`, `pointStyle`, `visualStates`, `pointAnimation`
  were in their schema but the Ext factories rejected them (or failed on `mapping`); they now go through
  `Registry.ApplySeriesKeys(series, model, json, ctx)` (skip `Registry.SeriesKeyNames` in `SetProperties`, as the
  generic series path does). Keys those factories fix by construction are no longer in their schema: gauges `values`
  (they come from `gaugeValue`), `geometry`, `dataLabel`, `modelType`; sankey `geometry`, `dataLabel`, `modelType`.
  The loader rejects `values`/`geometry`/`dataLabel` there (they were silently ignored); `modelType` stays a meta key.
- **`"label"` paint**: a `paint` on a drawn label visual (titles, `visualElements`) is routed through
  `DrawnLabelVisual.Paint`, as `new DrawnLabelVisual(new LabelGeometry { Paint = ... })` does; it was set on the
  geometry only, so the theme replaced it on measure (the label rendered with the theme color).
- **Color strings for color results**: a template/expression whose delegate returns `LvcColor`/`SKColor`
  (`nodeColorMapper`, `linkColorMapper`: `"='#ff0000'"`, `"{model.color}"`) and a `pointStyle` entry on a color
  property (`{"color": "#f00"}` on heat/colored geometries) parse the string as a color (they threw).
- Treemap/sankey charts: the in-memory chart's `width`/`height` (image size, a host concern) are no longer schema keys.

## 8. Reflection-free loader (NativeAOT)

The loader runs without runtime reflection, so it works under NativeAOT (wasm, native libraries). Every operation
that used reflection goes through one facade, `LiveChartsSpec/Reflect.cs`, answered by a generated table
(`LiveChartsSpec/Generated/*.g.cs`, do not edit):

| operation | before | now |
|---|---|---|
| set/get a property by name (case-insensitive, most derived first) | `GetProperty` + `SetValue`/`GetValue` | typed setters/getters per declared property (`Reflect.FindSetter/FindGetter`) |
| create an object / call a constructor (models, objects without `"type"`) | `Activator`, `GetConstructors` + `Invoke` | factories and constructor invokers (`Reflect.Create/Constructors`) |
| a series of (series, model, visual[, label]) | `MakeGenericType` | a table of closed series types (`Reflect.CreateSeries`) |
| values, mapping of a model type | `MakeGenericType(ObservableCollection<>)`, `MakeGenericMethod(Mappings.Build)` | `t.Model<TModel>()` (`Reflect.CreateValues/SetMapping`) |
| a template/expression for a delegate type | `MakeGenericMethod(Make1/Make2)` | a typed `Templates.Make1<ChartPoint<...>, string>` per delegate type (`Reflect.CompileTemplate`) |
| a JSON array for a collection property | `MakeGenericType(ObservableCollection<>/List<>)`, `Array.CreateInstance` | a typed list builder per collection type (`Reflect.List`) |
| enums, easing names, geometry names | `Enum.Parse(Type)`, `GetProperty` on `EasingFunctions`, `Assembly.GetTypes()` | names/values, getters and the geometry list in the table |
| model type of a series, `Runtime.ToJson` of an object | `GetGenericArguments`, `GetProperties` | recorded per type |

**Generator**: `dotnet SnapshotTests.dll gentable oracle/LiveChartsSpec/Generated [specDirs...]` (`LiveChartsSpec/TableGen.cs`;
like `schema`, it reflects over the LiveCharts types). Its roots are the same `Catalog` the JSON Schema comes from,
the model types, the chart views (interfaces and in-memory SK charts) and the few types the loader itself sets or
reads (`TableGen.ExtraRoots`), then their base types and the concrete types of their settable properties. One
accessor class per type definition: a generic definition is written once over its type parameters (with its
constraints), so all closed instantiations share it; a series class has a registrar that registers its whole base
chain and its `ChartPoint` type. Run it again after changing the catalog, LiveCharts or the spec files.

**Instantiation set** (generic series must be closed at compile time): every (series, model, visual, label) the
files of `corpus/samples`, `corpus/dynamic`, `corpus/animation` use (read as `Registry.Create` reads them), plus a default
set (`TableGen.DefaultSeries`): per series `double`, `double?`, `SpecModel` and the built-in models of its family
(xy series: ObservableValue, ObservablePoint, WeightedPoint, DateTimePoint, TimeSpanPoint, the error points; range
series: RangeValue; financial: FinancialPoint(I); box: BoxValue; heat: WeightedPoint; pie: ObservableValue; polar:
ObservablePolarPoint, ObservableValue, ObservablePoint; treemap: TreemapNode) with the XAML default visual; every
marker geometry for the marker series (line, stepLine, scatter, polarLine, stackedArea, stackedStepArea) with
`double`, `double?`, ObservablePoint, SpecModel; the procedural `DrawnGeometry` for every series; the
`DrawnLabelGeometry` label (`"dataLabel"`). Currently 692 closed series (53 from the spec files), 2725 types, 210 type
definitions; the generated code is ~430 KB and compiles in a few seconds. Value types stay value types (a `double`
series is `LineSeries<double, ...>`, not boxed).

**Profiles** (`gentable <dir> --profile <name> [specDirs...]`, `TableGen.Profiles`): every closed series costs wasm size
(~0.4–0.8 KB brotli each, PLAN-2-3.md "Size"), so a build can carry another instantiation set: `full` (the default set
above, `LiveChartsSpec/Generated`), `geometry` (full + every geometry the constraints accept on the non-marker series:
the `geometry`/`geometrySvg` keys PROBE.md lists as gaps; 1160 closed series), `specs` (only the combinations of the
spec files given: a site's own specs). The table records its profile (`ReflectTable.Profile`); a combination outside it
fails at load with a `SpecException` naming the combination and the profile. The browser engine picks a table with
`-p:LvcTable=<name>` (`spec/Wasm/tables/<name>`). Accessors of generic classes take the owner as `object`
(`R.P<object, T>` with a cast inside the lambda), so the delegate types are shared by all closed instantiations instead
of existing once per closed owner (−294 KB brotli of wasm at the same coverage; `LVC_TABLE_TYPED=1` generates the typed form).

**Switches**: `Reflect.AllowReflection` (default true) lets reflection answer what the table lacks (older hosts, the
generators); with it off, anything missing throws a `SpecException` naming it (a type, a series combination, a model,
a delegate or list type, an enum). The harness runs every suite with it off. A NativeAOT host removes the fallback
code entirely with the feature switch `<RuntimeHostConfigurationOption Include="LiveChartsSpec.Reflect.IsReflectionSupported"
Value="false" Trim="true" />` (it is also off whenever dynamic code is not supported). The loader project is built
with `IsAotCompatible` (trim/AOT analyzer clean).

**Host types**: LiveCharts and loader types must be in the table. A host's own types are not: a UI framework's chart
control gets the LiveCharts keys through the chart-view interfaces of the table (`ICartesianChartView`...), and the
host supplies accessors for its own keys and data classes with `Reflect.HostTypes` (the Avalonia harness does it with
reflection for Avalonia's base controls and the samples' classes; a NativeAOT host would register typed ones).

**Proof** (`spec/AotCheck`, NativeAOT osx-arm64): loads every spec into the in-memory SkiaSharpView charts
(`SKCartesianChart`, `SKPieChart`, `SKPolarChart`, `SKGeoMap`, `SKTreemapChart`, `SKSankeyChart`; 900x600,
`IsTesting`), applies the literal update operations of the test blocks through `Runtime`, and saves PNGs; the JIT
build and the NativeAOT build produce byte-identical PNGs, with zero trim/AOT warnings. A layout renders its first
chart; values that only the real sample knows (`inject`, `$ref`, pointer input) are not used.

