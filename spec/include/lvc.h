/*
 * lvc.h - the C API of the native LiveCharts engine (liblvc: .so / .dylib, lvc.dll; static: liblvc.a, lvc.lib).
 *
 * The engine loads a chart described as JSON (the LiveCharts JSON spec, spec/SPEC.md), animates it, takes pointer
 * input and update operations, raises events, and gives each frame either as pixels (it paints them itself with
 * Skia, in builds with the painter) or as a drawing-command buffer (spec/BUFFER.md) for hosts that paint with their
 * own graphics library.
 *
 * API version 0.2 (no stability promise until 1.0, see spec/CAPI.md). C99 (stdint.h, stddef.h); no struct is
 * passed or returned by value.
 *
 * ---------------------------------------------------------------------------------------------------------------
 * CONVENTIONS
 * ---------------------------------------------------------------------------------------------------------------
 *
 * Status.   Most functions return lvc_status: LVC_OK (0) or an error code (> 0). After an error,
 *           lvc_last_error() describes it. Out-parameters are written only when the call returns LVC_OK, unless a
 *           function says otherwise. Errors are also sent to the log callback (lvc_init_options.on_log) at
 *           LVC_LOG_ERROR, as "<status name>: <lvc_last_error text>".
 *
 * Constants. The LVC_* values are plain macros. Their C type is the parameter or field they go to: int32_t for
 *           statuses, pointer kinds, buttons, log levels, text backends and pixel formats; uint32_t for
 *           LVC_LOAD_* flags and LVC_API_VERSION (bindings may need a cast).
 *
 * Strings.  Every string is UTF-8 with an explicit length in bytes (size_t), never NUL-terminated on input: a
 *           function taking (const char* s, size_t length) reads exactly length bytes; s may be NULL only when
 *           length is 0 (NULL with a nonzero length is LVC_ERR_INVALID_ARGUMENT, as is invalid UTF-8). The library
 *           copies every input string (specs, ops, paths, the option structs' strings) before the call returns:
 *           the host may free them afterwards. Strings the library returns
 *           come with their length in bytes and are also NUL-terminated (the terminator is not counted), so C
 *           code can use them directly.
 *
 * Handles.  lvc_document and lvc_chart are opaque: never dereference them. A valid handle is never NULL. A
 *           document owns its charts. Handles are never reused within a process, so a call with a destroyed
 *           handle fails with LVC_ERR_INVALID_HANDLE instead of reaching another object (it is still a host bug).
 *
 * Ownership and lifetime of returned memory. The library owns every pointer it returns; the host never frees one.
 * "The next call from the same thread" below means the next call, on that thread, of a function that returns
 * lvc_status (the functions of THREADS 1 invalidate nothing).
 *   - lvc_engine_version, lvc_status_name: static, valid forever.
 *   - lvc_chart_spec_id: valid until the chart's document is destroyed.
 *   - lvc_chart_buffer: valid until the next lvc_chart_frame, lvc_chart_paint or lvc_chart_settle on that chart,
 *     or until its document is destroyed.
 *   - lvc_chart_pixels: the pointer is valid until lvc_chart_paint reallocates the surface (it does so only when
 *     the chart's pixel size changed, see lvc_chart_resize) or until the document is destroyed. The bytes behind
 *     it change only inside lvc_chart_paint.
 *   - everything else (lvc_last_error, lvc_document_apply's result, lvc_poll_event's JSON, lvc_chart_encode_png's
 *     bytes): valid until the next call from the same thread. A call made from inside an event or log callback
 *     counts too, but a call delivers its events before it writes its out-values, so the outputs of the call
 *     that runs the callback are never overwritten by the callback. The JSON passed to a callback is valid only
 *     during the callback. Copy what you keep.
 *
 * Coordinates. Chart sizes and pointer positions are in logical pixels (CSS pixels, points), relative to the
 *           chart's top-left corner. The scale (device pixel ratio) only affects native painting. Relative file
 *           paths (lvc_chart_save_png) are relative to the process's current directory.
 *
 * Linking.  The shared library is liblvc.so (Linux), liblvc.dylib (macOS, install name @rpath/liblvc.dylib: give
 *           the host an rpath to its folder) or lvc.dll with its import library lvc.dll.lib (Windows): -llvc. It is
 *           self-contained (Skia, when the build has the painter, is linked in). The static library is liblvc.a /
 *           lvc.lib: define LVC_STATIC before including this header, and link the system libraries the Rust
 *           standard library needs (crates/livecharts-native/README.md lists them per platform).
 *
 * ---------------------------------------------------------------------------------------------------------------
 * THREADS
 * ---------------------------------------------------------------------------------------------------------------
 *
 *  1. Any thread, any time, before or after lvc_init: lvc_api_version, lvc_engine_version, lvc_status_name,
 *     lvc_init_options_default, lvc_load_options_default, lvc_last_error (the last error is per thread).
 *  2. Every other function: the engine is NOT thread-safe. Calls must never overlap. The simplest rule is to make
 *     all of them from one thread (a UI thread, or a dedicated render thread). The engine has no thread affinity,
 *     so a host may also call from several threads if it serializes the calls itself (one lock around them).
 *  3. The library has no threads of its own. Chart measures (layout after a data change or a resize) run on the
 *     calling thread, inside the library's calls: lvc_chart_measure, and, on the real clock, lvc_chart_frame,
 *     lvc_chart_paint and lvc_chart_settle once a chart's update throttle (50 ms after the change) or its zoom's
 *     fit (300 ms after the last WHEEL or PINCH) is due, and lvc_document_apply for a forced update (a globe's
 *     rotateTo). Host functions and the text host (lvc_text_host) are called there too, inside the call.
 *  4. Events and log messages are delivered only on the thread that is calling the library, synchronously,
 *     inside one of these calls: lvc_dispatch_events, lvc_poll_event, and at the end of lvc_document_load,
 *     lvc_document_apply, lvc_chart_pointer, lvc_chart_frame, lvc_chart_paint, lvc_chart_settle,
 *     lvc_chart_measure, lvc_chart_zoom_fit, lvc_chart_attach and the lvc_debug_ input functions. So the events a
 *     call raises are delivered before it returns. Log messages are also delivered inside any call that fails
 *     (the error) and inside a successful lvc_init (errors in lvc_init's own options are returned, not logged: no
 *     callback is installed yet).
 *  5. Event and log callbacks may call back into the library (any function but lvc_init), including
 *     lvc_document_destroy. Events raised by those calls are delivered after the callback returns, never
 *     recursively. Host functions (lvc_function_fn) and the text host's callbacks run while the engine is in the
 *     middle of a call: a call they make (but the THREADS 1 functions and lvc_register_function) returns
 *     LVC_ERR_BUSY and does nothing.
 *  6. The pixels (lvc_chart_pixels) may be read from another thread (e.g. a compositor) as long as no
 *     lvc_chart_paint of that chart runs at the same time.
 *  7. One engine per process: lvc_init is called once, the engine and its settings are process-wide (in
 *     particular the animation clock, lvc_set_clock), and there is no shutdown: destroy documents to free their
 *     memory; the library itself should not be unloaded.
 *
 * ---------------------------------------------------------------------------------------------------------------
 * TYPICAL USE
 * ---------------------------------------------------------------------------------------------------------------
 *
 *     lvc_init_options o; lvc_init_options_default(&o);  o.on_event = my_event_fn;
 *     lvc_init(&o);
 *     lvc_document* doc; lvc_document_load(json, json_length, NULL, &doc);
 *     lvc_chart* chart;  lvc_document_chart(doc, 0, &chart);
 *     lvc_chart_resize(chart, 900, 600, 2.0f);                    // logical size, device pixel ratio
 *                                                                 // (or lvc_load_options.width/height/scale)
 *     every display frame:                                        // e.g. 60 Hz
 *         int changed; lvc_chart_paint(chart, &changed);
 *         if (changed) { lvc_pixels px; lvc_chart_pixels(chart, &px); show px }
 *     on mouse move: lvc_chart_pointer(chart, LVC_POINTER_MOVE, x, y, 0, 0);
 *     lvc_document_apply(doc, "{\"op\":\"append\",\"target\":\"s\",\"values\":[4]}", n, NULL, NULL);
 *     lvc_document_destroy(doc);
 *
 * Headless (final frame to PNG): load with LVC_LOAD_NO_ANIMATIONS, resize, lvc_chart_settle, lvc_chart_paint,
 * lvc_chart_save_png.
 */
#ifndef LVC_H
#define LVC_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32) && !defined(LVC_STATIC)
#  define LVC_API __declspec(dllimport)
#else
#  define LVC_API
#endif

/* ============================================================================================================== */
/* Versions                                                                                                       */
/* ============================================================================================================== */

/* The API this header describes. A library is compatible when its major version equals LVC_API_VERSION_MAJOR and
 * its minor version is >= LVC_API_VERSION_MINOR (minor versions only add functions, enum values and fields at the
 * end of option structs). Major version 0: anything may still change. */
#define LVC_API_VERSION_MAJOR 0
#define LVC_API_VERSION_MINOR 2
#define LVC_API_VERSION ((uint32_t)((LVC_API_VERSION_MAJOR << 16) | LVC_API_VERSION_MINOR))

/* The API version the library implements: (major << 16) | minor. Compare with LVC_API_VERSION. */
LVC_API uint32_t lvc_api_version(void);

/* The engine build, NUL-terminated UTF-8, for logs and bug reports, e.g.
 * "liblvc 0.0.0 (api 0.2; livecharts-rs; painter skia-safe 0.159.0; macos-aarch64)". Static. */
LVC_API const char* lvc_engine_version(void);

/* ============================================================================================================== */
/* Status and errors                                                                                              */
/* ============================================================================================================== */

typedef int32_t lvc_status;

#define LVC_OK                      0
#define LVC_ERR_INVALID_ARGUMENT    1  /* a NULL pointer where one is required, a bad enum value, invalid UTF-8,
                                          a negative or non-finite size... */
#define LVC_ERR_INVALID_HANDLE      2  /* a handle that is not a live document / chart (destroyed, or wrong kind) */
#define LVC_ERR_NOT_INITIALIZED     3  /* lvc_init has not succeeded yet */
#define LVC_ERR_ALREADY_INITIALIZED 4  /* lvc_init was already called (by this API or the legacy exports) */
#define LVC_ERR_SPEC                5  /* lvc_document_load: the JSON or the spec is invalid, or a resource it refers
                                          to was not found; lvc_last_error says what and where */
#define LVC_ERR_UPDATE              6  /* lvc_document_apply: an operation failed (see that function) */
#define LVC_ERR_NOT_FOUND           7  /* lvc_document_find_chart: no chart with that id */
#define LVC_ERR_NOT_READY           8  /* lvc_chart_save_png / lvc_chart_encode_png before the chart was painted */
#define LVC_ERR_IO                  9  /* a file could not be written */
#define LVC_ERR_UNSUPPORTED        10  /* an option this build does not implement */
#define LVC_ERR_TIMEOUT            11  /* lvc_chart_settle: the chart was still changing when the time ran out */
#define LVC_ERR_BUSY               12  /* a call made from inside an lvc_function_fn or a text-host callback,
                                          while the engine is running; nothing was done */
#define LVC_ERR_INTERNAL           99  /* an unexpected engine failure; lvc_last_error has the message. A panic
                                          inside the engine is one ("the engine panicked: ..."): the library drops
                                          every document and chart (their handles become invalid, as if destroyed)
                                          and keeps working; the next lvc_document_load works */

/* A short constant name for a status ("LVC_OK", "LVC_ERR_SPEC"...; "LVC_ERR_?" for unknown values). Static. */
LVC_API const char* lvc_status_name(lvc_status status);

/* The message of the last failing call on the calling thread, NUL-terminated UTF-8; length (bytes, without the
 * terminator) in *out_length when out_length is not NULL. Every function that returns lvc_status clears it when it
 * starts, so after LVC_OK it is "" (never NULL). Valid until the next call into the library from this thread. */
LVC_API const char* lvc_last_error(size_t* out_length);

/* ============================================================================================================== */
/* Initialization                                                                                                 */
/* ============================================================================================================== */

/* How text is measured and shaped (lvc_init_options.text_backend). */
#define LVC_TEXT_BUILTIN 0  /* the default: the library's own font, Open Sans (the oracle's font files, bundled), every
                               family resolving to it, measured and shaped as Skia + HarfBuzz measure it (font tables
                               and HarfBuzz at 512 px; spec/CAPI.md). The same answers on every platform. */
#define LVC_TEXT_SKIA LVC_TEXT_BUILTIN /* the spike's name for the default backend */
#define LVC_TEXT_HOST    1  /* the host measures text: lvc_init_options.text_host (a font system, a browser's canvas,
                               a recorded table) */

/* Pixel formats of native painting (lvc_pixels.format). 4 bytes per pixel, premultiplied alpha, in memory order. */
#define LVC_PIXEL_NATIVE 0  /* option only: the platform's Skia color type (kN32: BGRA on Windows and Linux, RGBA on
                               macOS) */
#define LVC_PIXEL_BGRA   1  /* bytes B, G, R, A: a little-endian uint32 0xAARRGGBB */
#define LVC_PIXEL_RGBA   2  /* bytes R, G, B, A */

/* Log levels (lvc_log_fn). */
#define LVC_LOG_DEBUG 0
#define LVC_LOG_INFO  1
#define LVC_LOG_WARN  2
#define LVC_LOG_ERROR 3

typedef struct lvc_document lvc_document; /* opaque */
typedef struct lvc_chart lvc_chart;       /* opaque */

/* An event of a document (spec/SPEC.md 5b): json is one JSON object {"event": name, "chart": chart spec id, ...}
 * ("pointerDown", "pointerMove", "pointerUp", "dataPointerDown", "hoveredPointsChanged", "updateStarted"), length
 * bytes, valid during the call only. Exceptions: "propertyChanged" (the spec's "watch") has no "chart" but
 * {"target": object id, "property", "value"}; a map's pointer events have no "data", and its points are
 * {"series": null, "land": short name, "landName", "index"}. Called on the host's thread (see THREADS). */
typedef void (*lvc_event_fn)(void* user_data, lvc_document* document, const char* json, size_t length);

/* A log message (UTF-8, length bytes, valid during the call only), on the host's thread (see THREADS). Errors are
 * logged in addition to being returned. */
typedef void (*lvc_log_fn)(void* user_data, int32_t level, const char* message, size_t length);

/* The host's text measurement (LVC_TEXT_HOST): the questions the engine asks about fonts, answered by the host. They
 * are the ones a browser's canvas answers (the wasm build's text backend) and the oracle's table records
 * (references/text.json). family is UTF-8, family_length bytes, NUL-terminated; weight is a CSS weight (400 normal,
 * 700 bold); slant is 0 upright, 1 italic, 2 oblique. Each callback returns LVC_OK, or an error status when it
 * cannot answer: the library then logs a warning (once per question) and uses 0 for every value (the text lays out
 * with no size). The callbacks run inside the library's calls that load, measure or update a chart (THREADS 3), on
 * the calling thread: a call into the library from one returns LVC_ERR_BUSY. Every callback is required. */
typedef struct lvc_text_host {
    uint32_t struct_size;        /* sizeof(lvc_text_host); the rules of lvc_init_options' struct_size */
    void* user_data;             /* passed to every callback; must stay valid for the life of the process */
    /* The family the default typeface resolves to (SKTypeface.Default; e.g. "Open Sans"): UTF-8 in *out_family,
       *out_length bytes, which the library copies before the callback returns to it. */
    lvc_status (*default_family)(void* user_data, const char** out_family, size_t* out_length);
    /* *out_exists = 1 when the family exists, else 0 (SKTypeface.FromFamilyName falls back to the default family). */
    lvc_status (*has_family)(void* user_data, const char* family, size_t family_length, int32_t* out_exists);
    /* The font's metrics at 2048 px, positive: out_metrics[0..4] = ascent, descent, leading, cap height, x height
       (SKFontMetrics' -Ascent, Descent, Leading, CapHeight, XHeight). */
    lvc_status (*font_metrics)(void* user_data, const char* family, size_t family_length, int32_t weight,
                               int32_t slant, float* out_metrics);
    /* The advances of text (UTF-8, text_length bytes, NUL-terminated) at 512 px, HarfBuzz's scale in SKShaper: one
       per code point, count of them in out_advances (count = the number of code points of text): advance i is code
       point i's own advance plus the kerning of the pair (i, i + 1), so ligatures never change the count. */
    lvc_status (*shape)(void* user_data, const char* family, size_t family_length, int32_t weight, int32_t slant,
                        const char* text, size_t text_length, int32_t* out_advances, size_t count);
} lvc_text_host;

/* Options of lvc_init. Fill it with lvc_init_options_default, then change fields. struct_size tells the library
 * which fields the caller's header has (fields are only ever added at the end): fields beyond struct_size take
 * their defaults, bytes beyond the fields the library knows are ignored, and a struct_size below 8 (e.g. an
 * uninitialized struct) is LVC_ERR_INVALID_ARGUMENT. The same rules hold for lvc_load_options. */
typedef struct lvc_init_options {
    uint32_t struct_size;        /* sizeof(lvc_init_options), set by lvc_init_options_default */
    int32_t text_backend;        /* LVC_TEXT_BUILTIN (default) or LVC_TEXT_HOST */
    int32_t pixel_format;        /* LVC_PIXEL_NATIVE (default), LVC_PIXEL_BGRA or LVC_PIXEL_RGBA: the format of
                                    every chart's pixels */
    const char* resource_dir;    /* folder that relative resource paths in specs (a GeoJSON map's "source")
                                    resolve against, when a load gives no base_dir; NULL (default) = the process's
                                    current directory. Not checked here: a missing file fails the load. */
    size_t resource_dir_length;
    lvc_event_fn on_event;       /* NULL (default) = events are queued for lvc_poll_event */
    void* event_user_data;
    lvc_log_fn on_log;           /* NULL (default) = no logging */
    void* log_user_data;
    int32_t log_level;           /* minimum level passed to on_log; default LVC_LOG_WARN */
    const lvc_text_host* text_host; /* API 0.2. LVC_TEXT_HOST: the host's text measurement, copied by lvc_init
                                    (required then; NULL with LVC_TEXT_HOST is LVC_ERR_INVALID_ARGUMENT). Default
                                    NULL. */
} lvc_init_options;

/* Fills *options with the defaults (all fields above, struct_size included). */
LVC_API void lvc_init_options_default(lvc_init_options* options);

/* Starts the engine: text backend, resource folder, callbacks. Call it once per process, before anything else that
 * returns lvc_status; options may be NULL (the defaults). LVC_ERR_ALREADY_INITIALIZED after a successful call. A call
 * rejected for its options (LVC_ERR_INVALID_ARGUMENT, LVC_ERR_UNSUPPORTED) leaves the engine uninitialized: fix them
 * and call it again. */
LVC_API lvc_status lvc_init(const lvc_init_options* options);

/* Makes a file available to specs under the path they use for it (a GeoJSON map's "source"), without the file
 * system: path and content are UTF-8 (GeoJSON is text). Registered files take precedence over files on disk.
 * Registering the same path again replaces the content (documents already loaded keep what they read). The only
 * resources a spec reads are GeoJSON maps: content that is not a GeoJSON feature collection is
 * LVC_ERR_INVALID_ARGUMENT. "world" is the map a map chart shows when its spec names none; this library does not
 * embed LiveCharts' world map (src/LiveChartsCore/Geo/world.geojson): the host registers it, or a map spec without
 * "activeMap" fails to load. */
LVC_API lvc_status lvc_register_resource(const char* path, size_t path_length, const char* content, size_t content_length);

/* ============================================================================================================== */
/* Documents                                                                                                      */
/* ============================================================================================================== */

/* lvc_load_options.flags */
#define LVC_LOAD_NO_ANIMATIONS 1u  /* every frame is the final state (headless exports, tests) */

typedef struct lvc_load_options {
    uint32_t struct_size;        /* sizeof(lvc_load_options), set by lvc_load_options_default */
    uint32_t flags;              /* LVC_LOAD_* (default 0: animations on) */
    const char* base_dir;        /* folder that this spec's relative resource paths resolve against (usually the
                                    spec file's folder); NULL (default) = lvc_init_options.resource_dir. Also used
                                    for resources referenced later by update operations of this document. */
    size_t base_dir_length;
    float width;                 /* every chart's initial size and scale, as lvc_chart_resize (default 900, 600, */
    float height;                /* 1). The first layout happens ~50 ms after the load, so a host that knows its */
    float scale;                 /* size passes it here (or resizes right away) to avoid a layout at 900 x 600. */
} lvc_load_options;

LVC_API void lvc_load_options_default(lvc_load_options* options);

/* Loads a spec (JSON text, UTF-8; comments and trailing commas allowed) and creates its charts: one, or one per
 * entry of a layout's "charts". options may be NULL (the defaults). On LVC_OK, *out_document is a new document
 * that the host destroys with lvc_document_destroy. Each chart starts at options' width x height and scale.
 * LVC_ERR_SPEC when the spec cannot be loaded (nothing is created then). */
LVC_API lvc_status lvc_document_load(const char* json, size_t length, const lvc_load_options* options, lvc_document** out_document);

/* Destroys a document and its charts: their handles, frames and pixels become invalid. Queued events of the
 * document are discarded. NULL is accepted and does nothing (LVC_OK, even before lvc_init). */
LVC_API lvc_status lvc_document_destroy(lvc_document* document);

/* Number of charts of a document (1, or the length of a layout's "charts"). */
LVC_API lvc_status lvc_document_chart_count(lvc_document* document, size_t* out_count);

/* The chart at index (0-based, in the order of the spec's "charts"). The chart is owned by the document. */
LVC_API lvc_status lvc_document_chart(lvc_document* document, size_t index, lvc_chart** out_chart);

/* The chart whose spec id is id (its "id", or "chart{index}" when it has none). LVC_ERR_NOT_FOUND when none.
 * The same id is the chart's "target" in update operations (commands such as pixelsToData). */
LVC_API lvc_status lvc_document_find_chart(lvc_document* document, const char* id, size_t id_length, lvc_chart** out_chart);

/* The chart's spec id ("id", or "chart{index}"), the "chart" field of its events. Valid while the document lives. */
LVC_API lvc_status lvc_chart_spec_id(lvc_chart* chart, const char** out_id, size_t* out_length);

/* Applies update operations (spec/SPEC.md 5a): one JSON object, or an array applied in order. On LVC_OK, the
 * result of the last operation as JSON text ("null" when it has none; e.g. [x, y] for the pixelsToData command)
 * goes to *out_result / *out_length when they are not NULL (valid until the next call from this thread).
 * LVC_ERR_UPDATE when the JSON is invalid or an operation fails; for an array the message starts with "op <i>: "
 * (0-based). Operations are not transactional: those before the failing one stay applied. Changes are measured
 * asynchronously; the next frames show them (animated). Commands that need the layout (pixelsToData...) fail
 * before the chart's first measure (lvc_chart_is_measured). */
LVC_API lvc_status lvc_document_apply(lvc_document* document, const char* ops, size_t length, const char** out_result, size_t* out_length);

/* ============================================================================================================== */
/* Size, clock, frames                                                                                            */
/* ============================================================================================================== */

/* Sets the chart's size in logical pixels (width, height >= 0) and its scale (the device pixel ratio, > 0). The
 * chart lays out at exactly width x height (the buffer's Begin op carries ceil(width) x ceil(height)). Native
 * painting uses a surface of round(width * scale) x round(height * scale) pixels: the product of the two floats,
 * rounded half away from zero (100.5 -> 101; 10 * 1.05f = 10.4999995 -> 10), at least 1, at most 16384 per side
 * (larger is LVC_ERR_INVALID_ARGUMENT), with the frame scaled by scale. A new size relayouts the chart (an update,
 * as a data change: see lvc_chart_pending); a new scale only repaints. */
LVC_API lvc_status lvc_chart_resize(lvc_chart* chart, float width, float height, float scale);

/* The animation clock, shared by every chart of the process. ms >= 0 freezes it at that time (frame-by-frame
 * rendering: a frame recorded at clock t shows the animations at t ms); LVC_CLOCK_REAL (any negative value) returns
 * to real time, the default; NaN or infinity is LVC_ERR_INVALID_ARGUMENT. While the clock is frozen the library's
 * timers stop (the update throttle, the zoom's fit, the forced updates): the host runs them, at the clock times it
 * chooses, with lvc_chart_pending, lvc_chart_measure and lvc_chart_zoom_fit. lvc_chart_settle waits on real time
 * and would time out. */
#define LVC_CLOCK_REAL (-1.0)
LVC_API lvc_status lvc_set_clock(double ms);

/* Measures (lays out) the chart now, synchronously, at the current clock, instead of when the engine's update
 * throttler would (~50 ms of real time after a change, on a worker thread). For controlled-clock rendering. */
LVC_API lvc_status lvc_chart_measure(lvc_chart* chart);

/* *out_measured = 1 once the chart has been laid out at least once (by the throttler or lvc_chart_measure), else 0.
 * A chart has frames before that (its background), so "has a frame" does not mean "laid out". */
LVC_API lvc_status lvc_chart_is_measured(lvc_chart* chart, int32_t* out_measured);

/* What the chart waits for (API 0.2), LVC_PENDING_* flags in *out_flags (0: nothing):
 *   UPDATE   an update was requested (a data change, a resize, a zoom...) and the chart was not measured since;
 *            on the real clock the library measures it 50 ms after the request, inside lvc_chart_frame / paint /
 *            settle; on a frozen clock the host calls lvc_chart_measure;
 *   FORCED   the update is a forced one (LiveCharts' Update without throttling: a globe's rotateTo, and every
 *            frame of its rotation): measure it at once, after the frame that showed the change. On the real
 *            clock the library does it at the end of lvc_chart_frame / paint and lvc_document_apply;
 *   ZOOM_FIT a WHEEL or PINCH left the zoom's fit waiting (the axes go back into the data 300 ms after the last
 *            one); on the real clock the library runs it, on a frozen clock the host calls lvc_chart_zoom_fit. */
#define LVC_PENDING_UPDATE   1u
#define LVC_PENDING_FORCED   2u
#define LVC_PENDING_ZOOM_FIT 4u
LVC_API lvc_status lvc_chart_pending(lvc_chart* chart, uint32_t* out_flags);

/* Runs the zoom's fit now (API 0.2; LVC_PENDING_ZOOM_FIT): the zoomed axes go back into the data (unless noFit), and
 * the charts whose limits changed (this one, those that share an axis with it) get an update. Nothing when no fit
 * waits. For frozen-clock hosts; on the real clock the library runs it 300 ms after the last WHEEL or PINCH. */
LVC_API lvc_status lvc_chart_zoom_fit(lvc_chart* chart);

/* The chart's view left the host's visual tree (attached = 0: a hidden tab, a closed page) or entered it again
 * (attached = 1), API 0.2. LiveCharts' Unload and Load: a detached chart does not measure and forgets its pointer
 * state; attaching it again requests an update. Charts start attached. */
LVC_API lvc_status lvc_chart_attach(lvc_chart* chart, int32_t attached);

/* Records the chart's next frame if anything changed since the last one (an animation is running, data or size
 * changed, hover...): *out_changed (if not NULL) = 1 and the frame is available from lvc_chart_buffer; 0 when the
 * last frame is still current. Call it once per display frame (e.g. 60 Hz); an idle chart costs almost nothing. */
LVC_API lvc_status lvc_chart_frame(lvc_chart* chart, int32_t* out_changed);

/* The chart's latest recorded frame: drawing-command buffer v2 (spec/BUFFER.md), *out_count float32 values. NULL
 * and 0 before the first frame. Lifetime: see CONVENTIONS. The buffer starts with the Begin op
 * (1, LVC_BUFFER_VERSION, width, height). */
#define LVC_BUFFER_VERSION 2
LVC_API lvc_status lvc_chart_buffer(lvc_chart* chart, const float** out_data, size_t* out_count);

/* For headless use: records frames until the chart is idle, then returns, blocking the calling thread (it polls
 * every 5 ms). Idle = lvc_chart_is_measured and no frame changed during quiet_ms (0 = 150 ms). Real clock only.
 * LVC_ERR_TIMEOUT if it is still changing after timeout_ms (0 = 5000 ms); the latest frame is kept either way. */
LVC_API lvc_status lvc_chart_settle(lvc_chart* chart, uint32_t quiet_ms, uint32_t timeout_ms);

/* ============================================================================================================== */
/* Native painting                                                                                                */
/* ============================================================================================================== */

typedef struct lvc_pixels {
    const uint8_t* data; /* first row; NULL before the chart's first paint */
    int32_t width;       /* pixels */
    int32_t height;      /* pixels */
    int32_t stride;      /* bytes from one row to the next (>= width * 4) */
    int32_t format;      /* LVC_PIXEL_BGRA or LVC_PIXEL_RGBA (premultiplied alpha) */
} lvc_pixels;

/* Records the chart's next frame (as lvc_chart_frame; it is then also at lvc_chart_buffer) and paints the latest
 * frame into the chart's pixels when they do not show it yet: a new frame, a new pixel size or a new scale.
 * *out_changed (if not NULL) = 1 when the pixels changed. Painting uses Skia (the skia-safe crate) on the CPU, on the
 * calling thread, onto a transparent surface; text is drawn with the library's Open Sans. A chart that has no frame
 * yet has no pixels (changed = 0). A build without the painter (crates/livecharts-native without its "skia"
 * feature) returns LVC_ERR_UNSUPPORTED here and from lvc_chart_pixels, lvc_chart_save_png and
 * lvc_chart_encode_png: its hosts paint lvc_chart_buffer themselves. */
LVC_API lvc_status lvc_chart_paint(lvc_chart* chart, int32_t* out_changed);

/* The chart's pixels (see lvc_pixels; data NULL before the first paint). Lifetime: see CONVENTIONS. */
LVC_API lvc_status lvc_chart_pixels(lvc_chart* chart, lvc_pixels* out_pixels);

/* Writes the chart's pixels (as last painted) to a PNG file (path UTF-8). LVC_ERR_NOT_READY before the first
 * paint, LVC_ERR_IO when the file cannot be written. The PNG is unpremultiplied RGBA, Skia's encoder. */
LVC_API lvc_status lvc_chart_save_png(lvc_chart* chart, const char* path, size_t path_length);

/* The same PNG in memory: *out_data / *out_length, valid until the next call into the library from this thread. */
LVC_API lvc_status lvc_chart_encode_png(lvc_chart* chart, const uint8_t** out_data, size_t* out_length);

/* ============================================================================================================== */
/* Input                                                                                                          */
/* ============================================================================================================== */

#define LVC_POINTER_MOVE  0
#define LVC_POINTER_DOWN  1  /* uses button */
#define LVC_POINTER_UP    2  /* uses button */
#define LVC_POINTER_LEAVE 3  /* the pointer left the chart (hides tooltips); x, y ignored */
#define LVC_POINTER_WHEEL 4  /* uses wheel_delta */
#define LVC_POINTER_PINCH 5  /* uses wheel_delta as the gesture's scale */

#define LVC_BUTTON_PRIMARY   0
#define LVC_BUTTON_MIDDLE    1  /* handled as primary */
#define LVC_BUTTON_SECONDARY 2

/* Pointer input at (x, y), logical pixels relative to the chart (finite; ignored for LEAVE). button: LVC_BUTTON_*
 * for DOWN and UP, ignored otherwise; the secondary button is passed to LiveCharts as such (as the desktop
 * controls do): on a cartesian chart whose zoomMode zooms it draws a zooming section, zoomed into on UP (the primary
 * one with the invertPanningPointerTrigger flag); the events do not carry the button. A press that moves more than
 * 5 px pans when the zoomMode pans; UP bounces the panned axes back into the data (unless noFit). wheel_delta,
 * WHEEL: the sign of a browser's deltaY: < 0 (wheel away from the user) zooms in one step, > 0 zooms out one step,
 * 0 does nothing; the magnitude is ignored (one call = one step: a trackpad host accumulates its pixel deltas into
 * steps). wheel_delta, PINCH: the scale of a pinch step as touch platforms report it (> 1 fingers apart: zooms in
 * around the middle of the visible range, as LiveCharts does; < 1 zooms out); x, y are its center. Zoom and pan
 * follow the spec's zoomMode; 300 ms after the last WHEEL or PINCH on a chart the library fits the zoomed axes back
 * into the data (unless noFit), on its own thread like an update. Axes shared between charts ("sharedAxes") zoom and
 * pan together, and a chart's crosshairs and LEAVE reach the charts it shares axes with. A zoom or a pan that
 * changes a watched axis limit raises propertyChanged. MOVE, DOWN and UP also raise events, in this order:
 * pointerMove (then hoveredPointsChanged when the hovered points change); dataPointerDown (when on a point), then
 * pointerDown; pointerUp. MOVE, DOWN and UP before the chart's first layout (lvc_chart_is_measured) are ignored:
 * LVC_OK, no effect, no event. */
LVC_API lvc_status lvc_chart_pointer(lvc_chart* chart, int32_t kind, float x, float y, int32_t button, float wheel_delta);

/* ============================================================================================================== */
/* Events                                                                                                         */
/* ============================================================================================================== */

/* Replaces the event callback (NULL = poll mode). Events already queued are delivered to the new one. */
LVC_API lvc_status lvc_set_event_callback(lvc_event_fn on_event, void* user_data);

/* Callback mode: delivers every queued event now (the library also does it at the end of the calls listed under
 * THREADS, 4). *out_delivered (if not NULL) = how many. Poll mode: does nothing (0). Useful when the host makes no
 * other call for a while: events raised by worker-thread measures wait in the queue until a call delivers them. */
LVC_API lvc_status lvc_dispatch_events(size_t* out_delivered);

typedef struct lvc_event {
    lvc_document* document; /* the document that raised it */
    const char* json;       /* see lvc_event_fn */
    size_t length;
} lvc_event;

/* Poll mode (no callback): takes the oldest queued event. *out_has_event = 1 and *out_event filled (json valid until
 * the next call into the library from this thread), or 0 when the queue is empty. In callback mode it always
 * returns 0. The queue holds at most LVC_EVENT_QUEUE_CAPACITY events; when a host does not poll, the oldest are
 * dropped (and a warning is logged). */
#define LVC_EVENT_QUEUE_CAPACITY 4096
LVC_API lvc_status lvc_poll_event(lvc_event* out_event, int32_t* out_has_event);

/* ============================================================================================================== */
/* Host functions (API 0.2; spec/CAPI.md, "Host functions")                                                       */
/* ============================================================================================================== */

/* A spec may name a function where it takes a template, as "@name" (spec/SPEC.md 4a, tier 3): an axis "labeler",
 * "dateTimeLabeler", "timeSpanLabeler"... The host registers that function before the spec loads; the engine calls
 * it once per label (or point) and draws the text it returns. A spec that names a function no host registered fails
 * lvc_document_load with LVC_ERR_SPEC, and lvc_last_error names the function. */

#define LVC_VALUE_NULL   0 /* no value (a label shows "") */
#define LVC_VALUE_NUMBER 1 /* number; formatted as a template's {value} would be (double.ToString, invariant) */
#define LVC_VALUE_TEXT   2 /* text, used as it is */

/* A host function's result, written by the callback. The library zeroes it (kind LVC_VALUE_NULL) before the call
 * and copies text before lvc_function_fn returns to it, so text may point into the host's own buffer. */
typedef struct lvc_value {
    int32_t kind;       /* LVC_VALUE_* */
    double number;      /* LVC_VALUE_NUMBER */
    const char* text;   /* LVC_VALUE_TEXT: UTF-8, text_length bytes; also the message when the callback fails */
    size_t text_length;
} lvc_value;

/* A host function. args_json is a JSON object with the names a template in that place sees, NUL-terminated and
 * valid only during the call: {"value": 1250} for an axis labeler; dates and time spans as {"value": {"$date":
 * <ticks>}} and {"value": {"$span": <ticks>}} (100 ns ticks, as in SPEC.md). Return LVC_OK with *out_result set,
 * or any error status to fail this label: the label is then drawn empty, as LiveCharts draws a labeler that throws,
 * and the message (out_result->text, if any) goes to the log callback. The callback runs on the thread that called
 * the library, inside the call that measures the chart (lvc_chart_measure, lvc_chart_frame, lvc_chart_paint,
 * lvc_chart_settle, lvc_document_apply). It must not call the library: the engine is in the middle of that call,
 * so every call made from the callback (but the THREADS 1 functions) returns LVC_ERR_BUSY and does nothing; it
 * never crashes. lvc_register_function itself may be called from it (the change applies to later loads). */
typedef lvc_status (*lvc_function_fn)(void* user_data, const char* args_json, size_t args_length, lvc_value* out_result);
/* (A failing callback's message is logged at LVC_LOG_WARN as "@name: <message>"; text that is not valid UTF-8 fails
 * the label the same way.) */

/* Registers fn as "@name" (name without the '@': letters, digits and '_', not starting with a digit) for the
 * documents loaded from now on; registering a name again replaces it for later loads, fn = NULL removes it. A
 * document keeps the functions it bound when it loaded, so user_data must stay valid until those documents are
 * destroyed. Process-wide, like lvc_init's settings. */
LVC_API lvc_status lvc_register_function(const char* name, size_t name_length, lvc_function_fn fn, void* user_data);

/* ============================================================================================================== */
/* Debug (not part of the stable API: may change or disappear in any version; no struct_size)                   */
/* ============================================================================================================== */

typedef struct lvc_debug_stats {
    int32_t measure_count;    /* measure passes the update throttler ran */
    int32_t measures_started; /* measure passes started, however requested (maps do not count) */
    double measure_ms;        /* total time in throttled measure passes */
    int32_t frames;           /* frames recorded (lvc_chart_frame / paint / settle that returned a new frame) */
    int32_t paints;           /* native paints */
    double frame_ms;          /* the last recorded frame: engine time */
    double paint_ms;          /* the last native paint: rasterization time */
} lvc_debug_stats;

LVC_API lvc_status lvc_debug_chart_stats(lvc_chart* chart, lvc_debug_stats* out_stats);

/* The conformance driver's input (the oracle's internals, oracle/README.md), so the corpus can be run through this
 * API. lvc_debug_hover runs the hover pipeline at (x, y) without the chart's pointer handler (no crosshair, no
 * pointer event: the oracle's Internals.MovePointer). lvc_debug_pointer_event raises the spec's pointer event alone
 * (kind LVC_POINTER_MOVE, DOWN or UP; the oracle's Runtime.Pointer: the "on" behaviors run, the chart's handler does
 * not), with pressed as the event's "pressed". Events are delivered at the end of both. */
LVC_API lvc_status lvc_debug_hover(lvc_chart* chart, float x, float y);
LVC_API lvc_status lvc_debug_pointer_event(lvc_chart* chart, int32_t kind, float x, float y, int32_t pressed);

/* How many updates were requested for the chart so far (the oracle counts the update throttler's calls): the driver
 * tells the updates a zoom's fit requested from an update already pending. */
LVC_API lvc_status lvc_debug_update_requests(lvc_chart* chart, uint64_t* out_count);

#ifdef __cplusplus
}
#endif

#endif /* LVC_H */
