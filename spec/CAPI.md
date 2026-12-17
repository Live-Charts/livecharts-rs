# A C API for the native engine: `lvc.h` (spike, 2026-12-13)

> Imported from the LiveCharts JSON spike, where this contract was designed and tested against LiveCharts (C#).
> In this repository, the header is `spec/include/lvc.h`; the native library that implements it, liblvc (`crates/livecharts-native`), is step 13 of PLAN.md ("The native library: liblvc" below). Other paths (the harness, `compare.py`, the Python, Rust and C checks, the
> .NET wasm build, `PLAN-2-3.md`) belong to the spike and are kept as history: they say how a rule was found.

**Question:** can the native engine (`lvcengine`, spec/PYTHON.md) have a clean, stable C API that any language can
bind to from the header alone?

**Answer: yes, for a 0.x API.** `lvc.h` declares 31 functions with opaque handles, UTF-8 strings with lengths,
status codes plus a per-thread last error, option structs with a size field, and written thread and lifetime
rules. It is implemented in the native project beside the old exports, which still work unchanged (Python parity
unchanged: files 252/252). Two programs checked it:
- **a C header test** (clang, C99 `-pedantic -Werror`; the header alone also compiles as C89 and C++). It loads a
  spec, renders a PNG, applies updates, gets events by callback and by polling, and checks the error paths:
  0 failures;
- **a Rust crate** written by an agent that read only `lvc.h` (plus SPEC.md / BUFFER.md), never the C# sources:
  bindgen bindings, a safe wrapper, a winit + softbuffer window
  (60 fps native paint, hover/tooltips, resize, HiDPI, live JSON updates) and a headless renderer whose 252 PNGs are
  **byte-identical to the Python native output on 251/252** (the other depends on the real time). It found 27 places
  where the header was unclear; the header and the implementation were fixed for them.

## Run

```bash
cd <the spike checkout>                    # history: these tools live in the spike, not here
spec/Python/build.sh                      # the engine (NativeAOT, ~30 s) -> spec/Python/lvc/native/
spec/C/run.sh                             # C header test: compile (C99/C89/C++) + run, prints PASSED

cd spec/Rust && export PATH=$HOME/.cargo/bin:$PATH
cargo build --release --examples && cargo test --release
cargo run --release --example window                                   # General.RealTime, live data every 500 ms
cargo run --release --example window -- ../samples/Bars.Basic.json --hover 300,300
cargo run --release --example window -- --measure 6 --scale 2          # fps + paint times at 2x
cargo run --release --example headless                                 # all samples vs the Python PNGs
```

## Files

| path | what |
|---|---|
| `spec/include/lvc.h` | **the API reference**: every function, struct and constant, commented; conventions, lifetimes and threads at the top |
| `spec/Python/native/CApi.cs` | its implementation (NativeAOT `[UnmanagedCallersOnly]` exports), on top of `LvcEngine.Engine` |
| `spec/Python/native/PaintTarget.cs` | the surface + kept frame of one chart, now shared by `CApi.cs` and the legacy `NativePaint.cs` |
| `spec/Python/native/NativeExports.cs` | the engine setup both APIs share (`InitEngine`); `lvc_native_init` unchanged |
| `spec/C/header_test.c`, `spec/C/run.sh` | the C header test |
| `spec/Rust/` | the Rust crate: bindings, safe wrapper, window demo, headless parity check (`spec/Rust/README.md`) |
| `spec/Rust/screenshots/` | screenshots of the Rust window |

The library is built as before: `spec/Python/build.sh` → `spec/Python/lvc/native/lvcengine.dylib` (8.17 MB, +68 KB
for the C API).

## The API at a glance

The header is the reference; this is the map.

| group | functions |
|---|---|
| versions | `lvc_api_version` (`(major << 16) \| minor`, compared with `LVC_API_VERSION`), `lvc_engine_version` (build string) |
| errors | `lvc_status` codes (`LVC_OK` = 0, `LVC_ERR_*` > 0), `lvc_status_name`, `lvc_last_error` (per thread) |
| init | `lvc_init_options_default`, `lvc_init` (text backend, pixel format, resource dir, event callback, log callback + level), `lvc_register_resource` (in-memory files) |
| documents | `lvc_load_options_default`, `lvc_document_load` (flags: no animations; base_dir; initial size + scale), `lvc_document_destroy`, `lvc_document_chart_count`, `lvc_document_chart`, `lvc_document_find_chart`, `lvc_chart_spec_id`, `lvc_document_apply` (update ops → result JSON) |
| size, clock, frames | `lvc_chart_resize` (logical size + scale), `lvc_set_clock` (`LVC_CLOCK_REAL`), `lvc_chart_measure`, `lvc_chart_is_measured`, `lvc_chart_pending`, `lvc_chart_zoom_fit`, `lvc_chart_attach` (API 0.2), `lvc_chart_frame` (changed?), `lvc_chart_buffer` (buffer v2 floats), `lvc_chart_settle` (headless: until idle) |
| native painting | `lvc_chart_paint` (changed?), `lvc_chart_pixels` (`lvc_pixels`: data, width, height, stride, format), `lvc_chart_save_png`, `lvc_chart_encode_png` |
| input | `lvc_chart_pointer` (move/down/up/leave/wheel, button, wheel delta) |
| events | `lvc_set_event_callback`, `lvc_dispatch_events`, `lvc_poll_event` (`lvc_event`) |
| host functions | `lvc_register_function` (`"@name"` in a spec → a host callback, `lvc_function_fn` → `lvc_value`) |
| debug (unstable) | `lvc_debug_chart_stats` (`lvc_debug_stats`: measures, frames, paints, times), `lvc_debug_hover`, `lvc_debug_pointer_event`, `lvc_debug_update_requests` (the conformance driver's input) |

A window host does `lvc_init` → `lvc_document_load` → `lvc_document_chart` → `lvc_chart_resize(w, h, dpr)`, then per
display frame `lvc_chart_paint` and, when it changed, shows `lvc_chart_pixels`; mouse input goes to
`lvc_chart_pointer`, data changes to `lvc_document_apply`. A headless host loads with `LVC_LOAD_NO_ANIMATIONS`, then
`lvc_chart_settle` → `lvc_chart_paint` → `lvc_chart_save_png`. A host with its own graphics library calls
`lvc_chart_frame` and replays `lvc_chart_buffer` (spec/BUFFER.md) instead of painting natively.

## Design decisions

**Opaque handles, validated.** `lvc_document*` and `lvc_chart*` are tagged integers (engine id + 1, shifted, with a
2-bit kind tag), never pointers to memory. Each call looks them up, so a destroyed handle, a chart passed as a
document, or garbage gives `LVC_ERR_INVALID_HANDLE` instead of a crash. The engine never reuses ids, so a stale handle
can never reach another object. A document owns its charts; there is no chart destroy.

**Status + per-thread last error.** Every function that can fail returns an `int32_t` status; `lvc_last_error()` is
cleared at the start of each such call and set on failure, per thread (`[ThreadStatic]`), so a host with several
threads never reads another thread's error. Errors are also sent to the log callback. Out-parameters are written only
on `LVC_OK`. The few functions that cannot fail (versions, status names, option defaults) return values directly.

**UTF-8 with lengths in, UTF-8 + length + NUL out.** Inputs are `(const char*, size_t)` and are decoded strictly
(invalid UTF-8 is an error, not U+FFFD). Outputs carry their byte length and a NUL terminator, so C can print them and
Rust/Go/C# can slice them. The legacy exports were UTF-16; the C API converts at the boundary.

**One lifetime rule plus listed exceptions.** "Valid until the next call into the library from the same thread" covers
the transient outputs (last error, apply result, polled event, encoded PNG): they live in per-thread buffers. Longer
lifetimes are spelled out per function: static strings, the spec id (document lifetime), the frame buffer (until that
chart records again), the pixels (until that chart's pixel size changes). The host never frees library memory and the
library never keeps host memory past a call (spec text, ops, paths are copied).

**Option structs with `struct_size`, filled by a function.** `lvc_init_options` / `lvc_load_options` start with
`struct_size`; `lvc_*_options_default` fills them (no macros, no designated initializers, C89-friendly). The library
reads only the fields the caller's size covers, so fields can be added at the end in a minor version. A zero
`struct_size` (an uninitialized struct) is rejected. No struct is passed by value; `lvc_pixels`, `lvc_event` and
`lvc_debug_stats` are output structs written through pointers.

**Per-chart frames.** The engine records every chart into one shared buffer (`lvc_buffer`, valid until any chart's
next frame). The C API copies each new frame into that chart's own storage (the `PaintTarget` that native painting
already kept), so `lvc_chart_buffer` belongs to the chart and survives other charts' frames. The copy is one memcpy of
the frame (a few hundred KB at most), only when a frame changed.

**Size and scale together.** `lvc_chart_resize(chart, width, height, scale)` sets the logical size (the engine's
layout) and the device pixel ratio (painting only). The pixel size is derived (`round(width × scale)`, at least 1,
at most 16384 per side), so `lvc_chart_paint` takes no size and a DPR change without a size change only repaints.

**Paint = frame + "show the latest frame".** `lvc_chart_paint` records a frame like `lvc_chart_frame` and repaints
when the pixels do not show the chart's latest frame yet (new frame, new pixel size, new scale), tracked by a frame
version. The two output paths therefore compose: a host can call `lvc_chart_frame`/`lvc_chart_settle` and paint
later. Painting stays the reference path (a fresh `SKCanvas` per frame, the platform color type by default), so the
pixels are byte-identical to the Python output and the .NET references.

**Pixel format option.** `LVC_PIXEL_NATIVE` (default) is the only byte-identical format (RGBA on macOS, BGRA on
Windows/Linux; spec/PYTHON.md explains why). A host whose surface wants the other order can ask for `LVC_PIXEL_BGRA`
or `LVC_PIXEL_RGBA` at init and skip a swizzle; the pixels are then visually equal but not byte-identical.

**The clock is global, so it is a global call.** LiveCharts' animation clock is process-wide
(`CoreMotionCanvas.DebugElapsedMilliseconds`). The task suggested "frame(time or the real clock)"; a per-frame time
argument would pretend the clock is per chart while silently changing it for all charts. So there is one
`lvc_set_clock(ms | LVC_CLOCK_REAL)` and `lvc_chart_frame` renders at the current clock. `lvc_chart_measure` is public
because controlled-clock rendering (frame-by-frame export) needs it.

**`lvc_chart_settle` is public.** Every headless host needs "wait until the chart is final", and doing it from
outside needs a "has it measured yet?" signal that only the debug counters give. The engine-side settle is the exact
procedure of Python's `lvc.settle` (frames every 5 ms until a measure ran and nothing changed for 150 ms), so hosts in
any language get the same final frames as the Python output.

**Events: queued from any thread, delivered on the host's.** LiveCharts measures on worker threads and raises events
there. The C API never calls host code from those threads: the engine's event sink only enqueues (a lock-free queue,
capped at 4096 with drop-oldest and a warning). Delivery happens on the calling thread, at the end of the calls that
change or advance a chart (load, apply, pointer, frame, paint, settle) and in `lvc_dispatch_events`, in callback mode;
or one by one through `lvc_poll_event` in poll mode (no callback). Callbacks may call back into the library (even
destroy the document); events raised meanwhile are delivered after the callback returns, never recursively, and the
outer call's last error is preserved. This is what the browser host and the Python package already did by hand;
now it is part of the API.

**Log callback.** It receives the init summary (info), every error (with its status name) and dropped-event warnings,
on the host's thread, filtered by `log_level`.

**Text backend option.** Only `LVC_TEXT_SKIA` exists natively (SkiaSharp 2.88.9 + HarfBuzz inside the library, the
system fonts). The browser backend calls page imports and cannot work natively; a host-provided text backend (a table
of callbacks: family lookup, metrics, shaping) is possible but is a large surface, so the option exists and other
values return `LVC_ERR_UNSUPPORTED`.

**What stays internal.** Dropped from the public API: `lvc_alloc`/`lvc_free` (the C API copies inputs; hosts never
allocate library memory), `lvc_text`/`lvc_text_length` (replaced by results and `lvc_last_error`), `lvc_paint_buffer`
(painting an arbitrary host buffer: test tooling), `lvc_paint_frame` (= `lvc_chart_buffer`), `lvc_native_version`.
Behind `lvc_debug_`: `lvc_measure_ms`, `lvc_measure_count`, `lvc_measures`, `lvc_paint_ms` → one
`lvc_debug_chart_stats`. `lvc_text_calls` (browser text backend only) is gone.

**Old and new side by side.** The new exports have distinct names (`lvc_chart_spec_id`, not the legacy `lvc_chart_id`;
`lvc_document_chart`, not `lvc_chart`...), so the legacy ABI is untouched and still exported. The two cannot be mixed in
one process: whichever initializes first owns the engine (`lvc_init` after the legacy `lvc_native_init`/`lvc_load`
returns `LVC_ERR_ALREADY_INITIALIZED`), and handles of one are not valid in the other.

## Host functions (designed in step 3 of PLAN.md, implemented by liblvc in step 13)

A spec can name a function where it takes a template: `"labeler": "@kilo"` (spec/SPEC.md 4a, tier 3). The header
declares the C side as a **proposal** (API 0.2): no library implements it yet; the Rust engine implements the same
contract in `livecharts_core::functions`, and the native library (step 13) will forward it.

```c
static lvc_status kilo(void* user_data, const char* args_json, size_t args_length, lvc_value* out_result)
{
    double v = parse_value(args_json, args_length);  /* {"value": 1250} */
    int n = snprintf(buffer, sizeof buffer, "%g k", v / 1000);
    out_result->kind = LVC_VALUE_TEXT;
    out_result->text = buffer;                       /* copied by the library before kilo returns to it */
    out_result->text_length = (size_t)n;
    return LVC_OK;
}

lvc_register_function("kilo", 4, kilo, NULL);       /* before lvc_document_load */
```

Decisions:
- **Bound at load.** A spec binds its `@name` functions when it loads; an unregistered name fails
  `lvc_document_load` with `LVC_ERR_SPEC` and a message that names it (the same rule as the Rust core, tested by
  `host_function_labeler` in `crates/livecharts-core/src/lib.rs`). Registering again, or removing (`fn = NULL`),
  changes later loads only, so a loaded document never calls a function that was swapped under it; the cost is that
  `user_data` must outlive the documents that bound it.
- **Arguments as JSON.** The names a template in that place sees, as one JSON object: `{"value": 1250}` for an axis
  labeler, dates and time spans as `{"$date": ticks}` / `{"$span": ticks}`; points will add `index`, `model`... A
  JSON object needs no new struct per context and every language parses it; labels are few (tens per measure), so the
  cost does not matter. The Rust API reads names directly (`args.get("model.name")`), without JSON.
- **Result as a small tagged struct** (`lvc_value`: null, number or text). A number is formatted by the engine as an
  expression's result is (`double.ToString()`, invariant), so a host does not have to copy .NET's formatting. Text
  is copied before the callback's call returns, so a host can reuse one buffer.
- **Errors leave the label empty.** A non-`LVC_OK` return is what an exception in a C# labeler is: LiveCharts'
  `TryGetLabelOrLogError` draws an empty label and logs; the engine does the same, with the host's message.
- **Threads.** Labels are formatted while a chart measures. The Rust engine measures inside the host's calls
  (`lvc_chart_measure`, `lvc_chart_frame`, `lvc_chart_paint`, `lvc_chart_settle`, `lvc_document_apply`), so the
  callback runs on the calling thread. This is an exception to THREADS 3 of the .NET-based library (measures on
  worker threads), which would need to marshal the call or measure on the caller to implement it.
- **Re-entry is an error, never a crash.** A callback runs in the middle of an engine call, so it must not call
  back into the engine. If it does, the call fails with `LVC_ERR_BUSY` (proposed status 12) and does nothing; the
  interrupted call finishes normally. In the Rust core the engine is a value (`Engine`) and a host function gets only
  its immutable arguments, so a Rust caller cannot re-enter it at all (an engine call holds `&mut Engine`). The FFI
  edge keeps one engine per thread behind a single entry point (`livecharts_core::with` takes it with
  `try_borrow_mut` and returns "the engine is busy" when it is already taken), instead of a second `RefCell` borrow,
  which panics (and in a wasm build, which cannot unwind, traps the instance; see Panics below). Tested by
  `host_function_reentry_is_an_error` (crates/livecharts-core/src/lib.rs: load, charts, measure, reset and
  registering a function from inside a host function each return the error, and the label still draws). The same
  rule will cover event handlers that run inside an engine call. The function registry belongs to the engine, so a
  callback registers functions after the engine call returns, for later loads.

## Panics: no panic crosses the API (the Rust engine)

A panic is a bug in the engine (or in a host function it called), never a result the host should act on, but it
must not take the host down with it: no panic crosses the exports. The C API's status for it is
`LVC_ERR_INTERNAL` (what an exception inside the .NET engine returns today) with `lvc_last_error` = "the engine
panicked: <message>"; the spike's `lvc_*` wasm exports return their usual error status: -1 with the message as
`lvc_text`, `{"ok":false,"error":"the engine panicked: ..."}` for `lvc_apply`, a null pointer for the pointer
exports.

- **Native (unwinding).** `livecharts_core::with`, the single entry of the edge's engine, runs every engine call
  under `catch_unwind`, and every export runs its own code under it too (`guard` in crates/livecharts-wasm). Catching
  needs `panic = "unwind"`: the tests, the conformance runner (profile `bench-native`) and the exports built as a
  native library (`cargo build --profile native -p livecharts-wasm`, opt-level 3; CI builds it) unwind. The release
  profile aborts, for wasm. The process's panic hook still runs (by default it prints the panic to stderr); a host
  that does not want that installs its own.
- **The engine after a panic: the documents are dropped, the engine keeps working.** A panic can leave a chart half
  updated (a measure stopped in the middle), so the engine drops every document and chart, not only the one in the
  call; it keeps the host, the host functions, the clock and its handle counters. A handle of a dropped document or
  chart then fails like any unknown handle (handles are never reused), and the next load works and gets a new handle.
  Tested by `a_panic_is_an_error_and_drops_the_documents` (crates/livecharts-core/src/lib.rs: a host function that
  panics while the chart measures) and `an_engine_panic_is_the_exports_error` (crates/livecharts-wasm). The
  alternative, a poisoned engine that refuses every call until a reset, was not chosen: the host would need a reset
  call it does not have today, and dropping the documents gives the same safety (nothing half updated is used again).
- **wasm (no unwinding).** wasm32-unknown-unknown cannot unwind on stable Rust, so a panic traps the instance. Before
  the trap, a panic hook (installed by the first export call) writes "the engine panicked: <message> (at
  <file:line:col>)" into a static buffer (1,024 UTF-16 units, no allocation: the panic may have come from the
  allocator), which `lvc_panic_text`, `lvc_panic_length` (-1 when nothing was recorded) and `lvc_panic_capacity`
  read. The JS glue (crates/livecharts-wasm/web/lvc-rust-glue.js) calls every export through a guard that catches the
  `WebAssembly.RuntimeError`: the export returns its error status with that message (plus "the engine stopped; reload
  the page") as `lvc_text`, `printErr` gets it once, and the instance is dead: every later call returns the same
  error without entering it, because a trapped instance's state (a half-updated chart, a held borrow) cannot be
  trusted. A trap that is not a panic (out of memory, a stack overflow) reports "the engine trapped: <the
  RuntimeError's message>". Recovering means a new instance (a page reload; the glue could re-instantiate, but the
  page would have to load its documents again). Tested in CI by `test-glue/trap.mjs`, which loads a build with the
  test-only `lvc_test_panic` export (feature `panic-test`) through the glue in node.

## Events in the Rust engine's wasm exports (step 8)

The Rust engine does not implement `lvc.h` yet (PLAN.md step 13); its wasm build keeps the spike's `lvc_*` exports.
Step 8 adds events to them without changing `lvc.h`, whose event design they follow (queued per document, delivered
on the host's thread after the call, capped at 4096 with drop-oldest):

- `lvc_pointer(chart, kind, x, y, value)` runs the chart's own handler (0 move, 1 down, 2 up, 3 leave), the hover it
  requests, and the spec's pointer events with their behaviors (SPEC.md 5b, 5d), before it returns. The wheel (4) and
  panning were "not ported yet" until step 12 (below). The JS glue now schedules the update throttle after it, since
  a behavior can change the data.
- `lvc_events(document)` (new) drains the document's events: the text buffer (`lvc_text`) holds a JSON array of
  them, oldest first, and the call returns its length (-1 and the error for an unknown document).
- `lvc_apply` returns the last operation's result: `{"ok": true, "result": [x, y]}` for a `pixelsToData` or
  `dataToPixels` command, `null` otherwise.

The C header test is unchanged: `lvc.h` did not change.

## Maps in the Rust engine's wasm exports (step 10)

`lvc.h` already has what maps need: `lvc_register_resource` makes a GeoJSON file available under the path a spec's
`activeMap` source names, and a library built from LiveCharts carries the world map, as LiveCharts embeds it. The
Rust engine's wasm build does not embed it (it would add about 40 KB brotli to every page, PLAN.md step 10); it uses
the spike's existing export instead:

- `lvc_file(path, path_length, content, content_length)` (UTF-16, as the other exports) registers a GeoJSON map
  under `path`; `world` is the map a map chart shows when its spec names none. It now parses the file (it was a
  no-op): 0, or -1 with the error in `lvc_text` when the file is not a GeoJSON feature collection. Registering a
  path again replaces the map; charts already loaded keep theirs.
- The glue fetches `world.geojson` (next to the wasm, `Module.locateFile`) in the background once the engine is
  ready and registers it as `world`; `Module.lvcWorldMap()` resolves when it is registered, and a page that loads a
  map right away awaits it. A map spec loaded before that fails: "the world map is not registered".
- A globe's `rotateTo` and every frame that leaves its canvas valid while it rotates ask for a forced update
  (LiveCharts' `Update(Throttling = false)`, which skips the throttle): `lvc_apply` and `lvc_frame` measure such a
  chart before they return, instead of after the glue's 50 ms timer.

The C header test is unchanged: `lvc.h` did not change.

## Zoom and pan in the Rust engine's wasm exports (step 12)

`lvc.h` already had the wheel and the buttons; step 12 adds the pinch, and says what the input does:

- `LVC_POINTER_PINCH` (5, new in `lvc.h`): a pinch step, as the MAUI and WinUI views forward it to LiveCharts: x, y
  its center, `wheel_delta` its scale (> 1 zooms in, < 1 zooms out, around the middle of the visible range: LiveCharts
  does not use the center). `lvc_chart_pointer`'s comment now also says what the secondary button (a zooming
  section), a drag (a pan, then the bounce on UP), the zoom's fit and shared axes do.
- `lvc_pointer(chart, kind, x, y, value)` takes the same kinds; `value` is the button of a down or an up (2 =
  secondary), a wheel's deltaY or a pinch's scale.
- The zoom's fit (`CartesianChartEngine`'s 300 ms debouncer, `FitAllOnZoom`) is the host's timer, as the update
  throttle is: `lvc_zoom_fit(chart)` (new) runs it, and the charts whose limits it changed get an update pending. The
  glue restarts a chart's 300 ms timer on every wheel or pinch call and schedules the updates after the fit. The
  native library will run it on its own thread, like an update.

The C header test now also compiles the header as C89 and uses the pointer kinds (`contracts.yml`).

## Thread model

From the header (THREADS):
1. Versions, status names, option defaults and `lvc_last_error`: any thread, any time.
2. Everything else: not thread-safe; calls must not overlap. One thread is simplest; several are fine with one lock
   around the calls (the engine has no thread affinity).
3. Chart measures run on the engine's worker threads (the update throttler, ~50 ms after a change); they never call
   host code. (liblvc, step 13, has no threads: measures run inside the calls, see the header's THREADS 3.)
4. Events and logs arrive only on the calling thread, inside `lvc_dispatch_events`, `lvc_poll_event`, and at the end
   of `lvc_document_load`, `lvc_document_apply`, `lvc_chart_pointer`, `lvc_chart_frame`, `lvc_chart_paint`,
   `lvc_chart_settle` (logs also inside failing calls and `lvc_init`).
5. Callbacks may re-enter the library (not `lvc_init`); no recursive delivery.
6. Pixels may be read by another thread while no `lvc_chart_paint` of that chart runs.
7. One engine per process, process-wide clock, no shutdown (NativeAOT libraries cannot be unloaded).

## Checks

### C header test (`spec/C/run.sh`)

`clang -std=c99 -pedantic -Wall -Wextra -Werror` on `header_test.c` (includes `lvc.h` only); the header alone also
compiles with `-std=c89 -pedantic` and as C++11. The program:
- reads the versions before init; a call before init gives `LVC_ERR_NOT_INITIALIZED` with a message;
- inits with an event callback and a log callback (info): the second `lvc_init` fails;
- error paths: bad JSON and an unknown chart kind (`LVC_ERR_SPEC`, the message names the problem), NULL out-param,
  invalid UTF-8, a bogus handle, a chart passed as a document, an index out of range, an unknown chart id, scale 0,
  PNG before painting, an update with an unknown target (`LVC_ERR_UPDATE`), a bad pointer kind, handles after destroy;
- checks `lvc_chart_is_measured` (0 after load, 1 after settle) and that a pointer move before the first layout is
  ignored, and that an array update names its failing op (`op 1: ...`);
- loads `Events.AddPointOnClick.json`, resizes to 600×400 at scale 2, settles, checks the buffer header
  (Begin 2 600 400), paints (1200×800 pixels), checks that an idle repaint reports no change, writes the PNG and
  encodes one in memory;
- applies `append` + the `pixelsToData` command and gets `[x, y]` back;
- clicks: `pointerMove`, `dataPointerDown`, `pointerDown` arrive through the callback with the right document; switches
  to poll mode and polls the next click's events; controls the clock; reads the debug stats; destroys.

Result: `PASSED: 0 failure(s)`.

### Rust (`spec/Rust/`, details in `spec/Rust/README.md`)

Written by a separate agent that was given `lvc.h`, SPEC.md, BUFFER.md and the samples, and told not to read the
engine, the C# exports, the Python wrapper or the C test. Unclear points were settled by calling the library
(`examples/probe.rs`, one experiment per process).

- **Bindings:** bindgen 0.72 in `build.rs`, on `lvc.h` (libclang from the Xcode command line tools), with bindgen's
  layout tests for the structs. The library is linked by path with an rpath.
- **Safe wrapper** (`src/lib.rs`): `Engine::init(options) -> Result<&'static Engine>` (not `Send`/`Sync`, so every call
  stays on the thread that initialized it), `Document` (destroyed on `Drop`, owns its charts), `Chart` reachable only
  through its document; `paint`/`frame`/`settle` take `&mut Chart` and `pixels()`/`buffer()` borrow `&Chart`, so the
  borrow checker enforces the header's pixel and buffer lifetimes. `Result<T, Error { status, message }>`. Events by
  closure (the C callback queues, the closure runs after the call returns; panics never cross FFI) or by polling.
  `tests/wrapper.rs` checks the contract against the real library.
- **Window demo** (`examples/window.rs`, winit 0.30 + softbuffer): native paint every frame, premultiplied pixels
  composited over white into softbuffer's 0RGB; mouse move/down/up/leave/wheel; resize; HiDPI through winit's scale
  factor (`lvc_chart_resize(w, h, scale)`); a 500 ms timer sending `append` + `remove` ops (General.RealTime gets "now"
  dates and moving `customSeparators`). Flags: `--measure N`, `--screenshot PATH`, `--hover X,Y`, `--scale S`,
  `--size WxH`, `--update MS`, `--poll`, `--events`.
- **Headless** (`examples/headless.rs`): every `corpus/samples/*.json`, the `render_png.py` protocol (no animations,
  900×600, `test` keys stripped, static pass with `test.pointer`, hover pass at the center), PNGs compared byte for byte
  with `spec/Python/out/render/png`.

| result | value |
|---|---|
| parity, headless vs Python native (after the header fixes) | **251/252 PNG files byte-identical**; the other is General.RealTime c0.hover (331 px: the tooltip shows a time relative to now). The agent's own first run: 249/252, the 2 extra being Axes.Shared hover, the known intermittent race (identical on 3 reruns) |
| headless time | 111 specs in 91 s (~0.8 s per spec, mostly settle's 150 ms quiet periods; 4 settles per single-chart spec) |
| demo binary (release, without the engine) | 1,332,272 B; 1,105,504 B `strip -x`; 1,006,080 B `strip` (engine: lvcengine 8.17 MB + libSkiaSharp 7.04 MB + libHarfBuzzSharp 1.37 MB) |
| startup to first presented frame | median of 3: 138.5 ms from process launch (General.RealTime), 129.3 ms (Bars.Basic); `lvc_init` done ~4 ms after `main`, document loaded at ~25 ms, the rest is window creation, the ~50 ms first-layout throttle and the first paint; the first presented frame is already laid out |
| fps, General.RealTime live + hovered, 900×600 | 60.1 presented fps, `lvc_chart_paint` median 0.63 ms / max 3.35 ms (rerun after the fixes: 0.57 / 1.90 ms) |
| fps, same at `--scale 2` (1800×1200) | 60.1 fps, paint median 1.23 ms / max 4.93 ms |
| Maps.World after its intro | 2 presented fps (only changed frames are presented; the loop ticks at 60 Hz), paint 2.0 ms median |

The test display is 1920×1080 at scale factor 1, so HiDPI was exercised with `--scale 2` (the engine frame
`realtime-hidpi.png` is 1800×1200), not on a Retina screen.

**Screenshots** (`spec/Rust/screenshots/`): the `*-window.png` files are real window captures
(`screencapture -x -o -l<CGWindowID>`, the window number read through the Objective-C runtime); the same names without
`-window` are the engine's frame (`lvc_chart_save_png`).

| file | shows |
|---|---|
| `realtime-window.png` | General.RealTime with live data |
| `realtime-hover-window.png` | its tooltip on the line |
| `bars-intro-animation-window.png` | Bars.Basic caught mid-intro animation |
| `bars-tooltip-window.png` | a bar tooltip |
| `map-hover-window.png` | Maps.World, hover tooltip ("Czechia") |
| `resized-640x400-numbers-feed-window.png` | a 640×400 window with a numbers feed |
| `realtime-hidpi.png` | the 1800×1200 frame at scale 2 (its `-window` capture is that frame shown in a 1x window) |

## What the Rust check found in the header

The header was enough: the crate was written without the C# sources. But the agent listed 27 places where it had to
experiment. All are now answered in `lvc.h`. The ones that showed a real bug or a missing feature were fixed in the
implementation too (the C test grew checks for them):

| # | finding | resolution |
|---|---|---|
| 1 | a callback that calls `lvc_document_apply` overwrote the outer apply's `*out_result` (and it was cut to the outer length) | **fixed**: a call delivers its events *before* writing its out-values; the header says so |
| 13 | `lvc_chart_pointer` MOVE/DOWN before the chart's first layout failed with `LVC_ERR_INTERNAL` ("Index was outside the bounds of the array"), with side effects. Every window gets it when the mouse is over it at startup. No API said whether a chart was laid out | **fixed**: such input is ignored (`LVC_OK`, no event); **new** `lvc_chart_is_measured`; settle and the demo use it instead of the debug counters |
| 14 | the first layout ran at 900×600 when the host resized after ~50 ms (two layouts; a hover in between got 900×600 data) | **new** `width`/`height`/`scale` at the end of `lvc_load_options` (applied inside the load, before the throttled first layout); the old struct size still works (defaults), which also exercises `struct_size` |
| 23 | a failing op of an array did not say which one, so the host could not tell how many were applied | **fixed**: `"op <i>: "` prefix (the C API applies the array's ops one by one, as the engine's runtime does) |
| 6 | `resource_dir` NULL with a nonzero length was accepted | **fixed**: `LVC_ERR_INVALID_ARGUMENT`, as for every string; missing folders are documented as not checked |
| 2 | what "the next call" means for transient outputs | the next status-returning call on that thread; THREADS-1 functions invalidate nothing |
| 3 | are option strings copied? | yes, every input string; may be freed after the call |
| 4 | `struct_size` behavior | < 8 rejected, missing fields take defaults, extra bytes ignored |
| 5 | a failed `lvc_init` (bad options) can be retried, and its errors are not logged, contradicting THREADS 4 | documented (no log callback is installed yet) |
| 7, 8, 12 | `destroy(NULL)` before init, the log format, `lvc_debug_stats` has no `struct_size` | documented |
| 9 | the macros have no C type (bindgen guesses `u32`/`i32`; every binding casts) | documented per group; `LVC_API_VERSION` is now `uint32_t`; typed enums left for 1.0 (below) |
| 10, 11 | linking (no `lib` prefix, `@rpath` install name, the two Skia dylibs next to it); `spec/CAPI.md` did not exist yet | "Linking" section in the header; this file |
| 15, 16, 17 | pixel-size rounding (half away from zero of the float product), layout size vs the Begin op's `ceil`, the 16384 limit | documented |
| 18, 19 | `propertyChanged` has no `"chart"`; map events have another shape | documented as exceptions (changing them is the loader's/engine's job, out of scope) |
| 20 | pointer events do not carry the button | documented (engine limitation) |
| 21 | event order and timing | documented: a call's own events before it returns, worker-thread events at the next call, the per-kind order |
| 22 | the default chart id (`chart0`) is a valid op target | documented |
| 24, 25 | `lvc_chart_settle` with a frozen clock always times out; any negative clock means real time | documented (settle is real-clock only; use measure + frame) |
| 26, 27 | relative PNG paths resolve against the current directory; one wheel call = one step (trackpads accumulate); NaN positions rejected except for LEAVE | documented |

Things the agent confirmed as specified: the per-thread last error, no thread affinity (calls from a second thread
worked), destroying the document inside its own event callback, invalid/wrong-kind handles, RGBA native pixels with
stride = width × 4 on macOS, and a second poll invalidating the first event's JSON.

## Python and the wasm build

- **Python** still uses the legacy exports (`lvc_native_init`, `lvc_load`, `lvc_paint`...): moving it to `lvc.h` is
  possible (ctypes + UTF-8) but not needed to judge the API. The native project changed (`PaintTarget` extracted from
  `NativePaint.cs`, `InitEngine` shared, `CApi.cs` added), so the parity was rerun on macOS:
  - after the first C API build: **engine 245/252, painter 252/252, files 252/252, real 245/252, avalonia 31/85**, the
    same as before; 251/252 PNG files byte-identical to the run before the change, the other being General.RealTime
    c0.hover, one of the 7 frames that already differed from the references (it depends on the real time);
  - after the header fixes (final build): 245/248, 248/248, 248/248, 245/248, 31/85: Axes.Shared hit its known
    intermittent "The axis is not ready to be scaled" race in that run (14% of runs on macOS, spec/PYTHON.md); run
    alone right after, it rendered with files 4/4 and the same 4 engine misses as always.
- **wasm:** unaffected and not rebuilt. Nothing in `spec/Wasm/LvcEngine`, the shim, the loader or LiveChartsCore
  changed; the new code is in `spec/Python/native`, which no wasm project references.

## The native library: liblvc (step 13)

`crates/livecharts-native` implements every function of `lvc.h` on the Rust engine (`livecharts_core::Engine`), as
`liblvc.so` / `liblvc.dylib` / `lvc.dll` and `liblvc.a` / `lvc.lib`, built with the `native` profile (`panic =
"unwind"`). The painter is a separate crate, `crates/livecharts-skia` (skia-safe 0.159.0, Skia's prebuilt binaries), a
port of the oracle's `BufferPainter`, behind the library's `skia` feature: without it the four painting functions
return `LVC_ERR_UNSUPPORTED` and the library has no C++ dependency. Building, linking and a minimal C program:
`crates/livecharts-native/README.md`.

**The header, API 0.2.** What the implementation needed, each a documented change (`spec/include/lvc.h`):
- Library names and linking (`liblvc`, `@rpath/liblvc.dylib`, `LVC_STATIC` for the static library).
- THREADS 3-5: no worker threads; measures run inside the calls (listed), so do host functions and the text host;
  a call from those two returns `LVC_ERR_BUSY` (no longer a proposal). Event and log callbacks may still re-enter.
- Text: `LVC_TEXT_BUILTIN` (0, the default; `LVC_TEXT_SKIA` stays as an alias) is the bundled Open Sans, measured
  as Skia + HarfBuzz measure it; `LVC_TEXT_HOST` (1) with `lvc_text_host` (a trailing member of
  `lvc_init_options`, so `struct_size` keeps old callers working): the four questions the wasm build asks a
  browser and the oracle's table records (default family, family exists, metrics at 2048 px, advances at 512 px).
- `lvc_chart_pending` (`LVC_PENDING_UPDATE` / `FORCED` / `ZOOM_FIT`), `lvc_chart_zoom_fit`, `lvc_chart_attach`: on a
  frozen clock the library's timers stop and the host runs them; this is what lets a C host replay the corpus
  exactly as the Rust runner does (and what a host with its own frame loop needs).
- `lvc_register_resource` takes GeoJSON maps only, and "world" is not embedded: the host registers LiveCharts'
  world map (a map spec without `activeMap` fails to load otherwise).
- `LVC_ERR_INTERNAL` says what a panic does; the painter's text (Open Sans) and surface (transparent) are stated;
  a failing host function is logged as `@name: <message>`.
- Debug: `lvc_debug_hover`, `lvc_debug_pointer_event` and `lvc_debug_update_requests`, the conformance driver's input
  (the oracle's internals).

**Decisions.**
- **One engine, one lock.** The engine lives in a process-wide `Mutex` at the FFI edge (`edge.rs`); the core keeps
  no new `Rc`/`RefCell`/thread-local state. Calls from several threads are serialized (THREADS 2 asks hosts not to
  overlap them anyway). A thread-local flag set while the engine runs turns re-entry from a host function or the
  text host into `LVC_ERR_BUSY` before the lock is taken (no deadlock, no second borrow).
- **Callbacks after the call.** Logs and events are queued while the engine runs and delivered when the export is
  about to return, outside the lock, never recursively; the last error and the out-values are written after the
  delivery, so a callback cannot overwrite them.
- **Handles** are the engine's indices, tagged (document / chart) and never reused: a destroyed or dropped handle
  is `LVC_ERR_INVALID_HANDLE`, a chart passed as a document too.
- **Panics.** Every export catches unwinding; a panic inside the engine drops every document (engine and edge) and
  returns `LVC_ERR_INTERNAL`; the next load works (tested from C).
- **The real clock** is the library's: the 50 ms update throttle and the 300 ms zoom fit are checked in
  `lvc_chart_frame` / `paint` / `settle`, forced updates are measured after the frame or the update that asked.
- **Maps from disk.** An `activeMap` source that is not registered is read from the load's `base_dir`, else
  `resource_dir`, else the current directory, and registered for that call only.
- **Built-in text** is rustybuzz on the oracle's font files with HarfBuzz's 16.16 scaling at 512 px reproduced, and
  metrics from the `hhea` / `OS/2` tables scaled to 2048: all 2022 answers of the oracle's table are equal
  (`tests/builtin_text.rs`), so specs that use Open Sans lay out as in the references on every platform without a
  font system.

**Checks** (`.github/workflows/native.yml`, Linux, macOS and Windows): the corpus through the C API
(`tests/c/conformance.c`: 446 of 446 suites bit-exact, text from the oracle's table through `lvc_text_host`), the
API contract (`tests/c/api.c`: statuses, handles, events, host functions, re-entry, a panic), every declared function
exported, the header as C89/C99/C++, a static link, and the painter's PNGs against the oracle's (a report: Skia m88
in SkiaSharp 2.88 and the Skia of skia-safe 0.159 antialias differently; most differing pixels are off by one).

## The .NET binding and the Win2D host (step 13)

`hosts/dotnet/LiveChartsRs.Native` binds `lvc.h` for .NET (`LibraryImport`, blittable structs, function pointers for
the callbacks, AOT-compatible); `hosts/win2d` paints buffer v2 with Win2D and answers the text host with DirectWrite
(`hosts/README.md`). The header needed no change: the binding uses API 0.2 as it is.

- **The corpus through the binding** (`LiveChartsRs.Native.Conformance`, a port of `tests/c/conformance.c`): 446 of
  446 suites bit for bit on Windows and Linux, with the oracle's text table as an `ITextHost`.
- **The text host from managed code.** The four callbacks are `UnmanagedCallersOnly` functions; a managed exception
  in them is caught and returned as a failing status (the library then fails the call that asked), never unwound
  through native frames. Host functions work the same way and report the exception's message.
- **The real clock in a UI host.** `ChartView` calls `lvc_chart_frame` once per composition frame and reads
  `lvc_chart_pending` to stop its loop when the chart is idle: the header's frame-loop rules were enough to drive
  the throttle and the zoom fit without host timers.

## Before calling it stable (1.0)

- **Typed constants.** C enums (or typed macros that bindgen evaluates) so bindings need no casts; parameters stay
  `int32_t` for a fixed ABI.
- **Readiness and events.** A "measured"/"ready" event so hosts need not poll `lvc_chart_is_measured`; `"chart"` on
  every event (including `propertyChanged`); the button on pointer events; one point shape for maps and the other
  charts; an event filter (every measure raises `updateStarted`, every move `pointerMove`).
- **Threading.** Today the host serializes everything. A stable API should say whether different documents may be
  used from different threads at once (they share the engine's statics, the recorder and the clock, so not yet), and
  the Axes.Shared race (spec/PYTHON.md) must be fixed in LiveChartsCore before shared axes are reliable.
- **Text and fonts.** A way to register font files (reproducible output across machines) and, if needed, a host text
  backend (the `LVC_TEXT_*` slot exists).
- **Shutdown and multiple engines.** No `lvc_shutdown`, one engine per process; a library meant to be embedded in
  plugins needs at least a documented answer for unload.
- **Clock per document** (or per chart), so a frozen-clock export can run while other charts animate.
- **Python on the new API** (ctypes over `lvc.h`), so there is one ABI to keep, then drop the legacy exports.
- **Platforms.** Build and run the C test and the Rust crate on Windows and Linux (the engine already builds there,
  spec/PYTHON.md); the header's `__declspec(dllimport)` path and the BGRA native format are untested from C/Rust.
- **ABI review and tests**: a test suite in C covering every function and error code (the header test covers most),
  symbol visibility (the legacy `lvc_*` exports share the prefix), versioned symbol names or a function table if
  minor versions must be detectable at run time, and the IVT/assembly-name hack (`LiveChartsCore.SkiaSharpView.Eto`)
  replaced.
