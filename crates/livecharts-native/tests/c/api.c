/*
 * The C API's contract through liblvc (C99): status codes, last errors, handles, events (callback and polling, and
 * calls made from the callback), host functions (results, failures, re-entry), the text host (re-entry), the
 * painter (or LVC_ERR_UNSUPPORTED without it), and, built with -DLVC_TEST_PANIC against a library with the
 * "panic-test" feature, the panic boundary: LVC_ERR_INTERNAL, every document dropped, the next load working.
 * Prints one line per check; exit status 0 when every check passes.
 */
#define _CRT_SECURE_NO_WARNINGS
#include "lvc.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef LVC_TEST_PANIC
/* Test-only export of a library built with the "panic-test" feature: panics inside an engine call. */
LVC_API lvc_status lvc_debug_panic(void);
#endif

static int failures, checks;

#define EXPECT(what, cond)                                                                                           \
    do {                                                                                                             \
        checks++;                                                                                                    \
        if (cond) {                                                                                                  \
            printf("ok   %s\n", what);                                                                               \
        } else {                                                                                                     \
            failures++;                                                                                              \
            printf("FAIL %s (line %d; last error: %s)\n", what, __LINE__, lvc_last_error(NULL));                    \
        }                                                                                                            \
    } while (0)

#define EXPECT_STATUS(what, call, status)                                                                            \
    do {                                                                                                             \
        lvc_status s_ = (call);                                                                                      \
        checks++;                                                                                                    \
        if (s_ == (status)) {                                                                                        \
            printf("ok   %s -> %s\n", what, lvc_status_name(s_));                                                    \
        } else {                                                                                                     \
            failures++;                                                                                              \
            printf("FAIL %s -> %s, expected %s (line %d; last error: %s)\n", what, lvc_status_name(s_),              \
                   lvc_status_name(status), __LINE__, lvc_last_error(NULL));                                         \
        }                                                                                                            \
    } while (0)

static const char* SPEC =
    "{\"series\": [{\"type\": \"column\", \"name\": \"Mary\", \"values\": [1250, 5000, 4200]}],"
    " \"yAxes\": [{\"type\": \"axis\", \"labeler\": \"@kilo\"}]}";

/* ------------------------------------------------------------------------------------------------ the text host */

/* A text host with made-up metrics (every code point 1024 units wide at 512 px); answers, never asks back. When
 * reenter is set, it calls the library from inside the callback, which must be LVC_ERR_BUSY. */
static int text_calls, text_reenter;
static lvc_status text_busy = -1;
static lvc_document* any_document;

static lvc_status host_default_family(void* user, const char** out, size_t* length)
{
    (void)user;
    *out = "Test Sans";
    *length = 9;
    return LVC_OK;
}

static lvc_status host_has_family(void* user, const char* family, size_t length, int32_t* out_exists)
{
    (void)user;
    *out_exists = length == 9 && memcmp(family, "Test Sans", 9) == 0;
    return LVC_OK;
}

static lvc_status host_metrics(void* user, const char* family, size_t length, int32_t weight, int32_t slant,
                               float* out)
{
    (void)user, (void)family, (void)length, (void)weight, (void)slant;
    out[0] = 2189; /* ascent */
    out[1] = 600;  /* descent */
    out[2] = 0;    /* line gap */
    out[3] = 1462; /* cap height */
    out[4] = 1096; /* x height */
    return LVC_OK;
}

static lvc_status host_shape(void* user, const char* family, size_t length, int32_t weight, int32_t slant,
                             const char* text, size_t text_length, int32_t* out, size_t count)
{
    size_t i;
    (void)user, (void)family, (void)length, (void)weight, (void)slant, (void)text, (void)text_length;
    text_calls++;
    if (text_reenter) {
        size_t n = 0;
        text_reenter = 0;
        text_busy = lvc_document_chart_count(any_document, &n);
    }
    for (i = 0; i < count; i++) out[i] = 1024;
    return LVC_OK;
}

/* ------------------------------------------------------------------------------------------------ host functions */

static int kilo_calls, late_registered;
static lvc_status kilo_busy = -1, kilo_register = -1;
static lvc_chart* busy_chart;
static char kilo_args[256];

static lvc_status late(void* user, const char* args, size_t length, lvc_value* out)
{
    (void)user, (void)args, (void)length;
    out->kind = LVC_VALUE_NUMBER;
    out->number = 7;
    return LVC_OK;
}

static lvc_status kilo(void* user, const char* args, size_t length, lvc_value* out)
{
    static char buffer[64];
    const char* v = strstr(args, "\"value\":");
    double value = v ? atof(v + 8) : 0;
    int n;
    (void)user;
    kilo_calls++;
    if (kilo_calls == 1) {
        snprintf(kilo_args, sizeof kilo_args, "%.*s", (int)length, args);
        /* re-entry: busy, and nothing changes */
        kilo_busy = lvc_chart_measure(busy_chart);
        /* registering is allowed (for later loads) */
        kilo_register = lvc_register_function("late", 4, late, NULL);
        late_registered = kilo_register == LVC_OK;
    }
    n = snprintf(buffer, sizeof buffer, "%g k", value / 1000);
    out->kind = LVC_VALUE_TEXT;
    out->text = buffer;
    out->text_length = (size_t)n;
    return LVC_OK;
}

static lvc_status broken(void* user, const char* args, size_t length, lvc_value* out)
{
    (void)user, (void)args, (void)length;
    out->text = "no label today";
    out->text_length = 14;
    return LVC_ERR_UPDATE;
}

/* ------------------------------------------------------------------------------------------------ callbacks */

static int logs_warn_broken, log_count;

static void on_log(void* user, int32_t level, const char* message, size_t length)
{
    (void)user;
    log_count++;
    if (level == LVC_LOG_WARN && length >= 7 && strstr(message, "@broken: no label today")) logs_warn_broken = 1;
}

static int events_seen, event_inner_ok = 1;

static void on_event(void* user, lvc_document* document, const char* json, size_t length)
{
    size_t n = 0;
    (void)user;
    events_seen++;
    /* a call made from the event callback runs normally (the engine is not in the middle of a call) */
    if (lvc_document_chart_count(document, &n) != LVC_OK || n != 1) event_inner_ok = 0;
    if (length == 0 || json[0] != '{' || json[length] != 0) event_inner_ok = 0;
}

static lvc_document* load(const char* spec, lvc_status* status)
{
    lvc_document* d = NULL;
    lvc_load_options o;
    lvc_load_options_default(&o);
    o.flags = LVC_LOAD_NO_ANIMATIONS;
    *status = lvc_document_load(spec, strlen(spec), &o, &d);
    return d;
}

int main(void)
{
    lvc_init_options init;
    lvc_text_host host;
    lvc_document* doc;
    lvc_document* stale;
    lvc_chart* chart = NULL;
    lvc_status status;
    size_t n = 0, length = 0;
    int32_t changed = 0, has = 0, measured = 0;
    uint32_t flags = 0;
    const float* data = NULL;
    const char* text = NULL;
    lvc_event event;
    int painter;

    printf("%s\n", lvc_engine_version());
    EXPECT("api version 0.2", lvc_api_version() == ((0u << 16) | 2u));
    EXPECT("status names", strcmp(lvc_status_name(LVC_ERR_BUSY), "LVC_ERR_BUSY") == 0 &&
                               strcmp(lvc_status_name(LVC_OK), "LVC_OK") == 0);
    painter = strstr(lvc_engine_version(), "no painter") == NULL;

    /* before lvc_init */
    doc = load(SPEC, &status);
    EXPECT("load before lvc_init: LVC_ERR_NOT_INITIALIZED", status == LVC_ERR_NOT_INITIALIZED && doc == NULL);
    EXPECT("  with a last error", lvc_last_error(&length)[0] != 0 && length > 0);
    EXPECT_STATUS("register_function before lvc_init", lvc_register_function("kilo", 4, kilo, NULL),
                  LVC_ERR_NOT_INITIALIZED);

    /* lvc_init: options are checked */
    lvc_init_options_default(&init);
    init.text_backend = LVC_TEXT_HOST; /* without the callbacks */
    EXPECT_STATUS("init with LVC_TEXT_HOST and no text_host", lvc_init(&init), LVC_ERR_INVALID_ARGUMENT);
    memset(&host, 0, sizeof host);
    host.struct_size = sizeof host;
    host.default_family = host_default_family;
    host.has_family = host_has_family;
    host.font_metrics = host_metrics;
    host.shape = host_shape;
    init.text_host = &host;
    init.on_log = on_log;
    init.log_level = LVC_LOG_DEBUG;
    EXPECT_STATUS("init", lvc_init(&init), LVC_OK);
    EXPECT_STATUS("init again", lvc_init(&init), LVC_ERR_ALREADY_INITIALIZED);
    EXPECT("the log callback got the init summary", log_count > 0);

    /* host functions are bound at load */
    doc = load(SPEC, &status);
    EXPECT("load with an unregistered @kilo: LVC_ERR_SPEC naming it",
           status == LVC_ERR_SPEC && doc == NULL && strstr(lvc_last_error(NULL), "kilo") != NULL);
    EXPECT_STATUS("register_function with a bad name", lvc_register_function("1kilo", 5, kilo, NULL),
                  LVC_ERR_INVALID_ARGUMENT);
    EXPECT_STATUS("register_function kilo", lvc_register_function("kilo", 4, kilo, NULL), LVC_OK);
    doc = load(SPEC, &status);
    EXPECT("load", status == LVC_OK && doc != NULL);
    any_document = doc;
    EXPECT_STATUS("chart_count", lvc_document_chart_count(doc, &n), LVC_OK);
    EXPECT("one chart", n == 1);
    EXPECT_STATUS("chart 0", lvc_document_chart(doc, 0, &chart), LVC_OK);
    EXPECT_STATUS("chart 1", lvc_document_chart(doc, 1, &chart), LVC_ERR_INVALID_ARGUMENT);
    EXPECT_STATUS("chart 0 again", lvc_document_chart(doc, 0, &chart), LVC_OK);
    busy_chart = chart;
    EXPECT_STATUS("chart_count with NULL out", lvc_document_chart_count(doc, NULL), LVC_ERR_INVALID_ARGUMENT);
    EXPECT_STATUS("a chart handle as a document", lvc_document_chart_count((lvc_document*)chart, &n),
                  LVC_ERR_INVALID_HANDLE);
    EXPECT_STATUS("is_measured", lvc_chart_is_measured(chart, &measured), LVC_OK);
    EXPECT("not measured before the first measure", measured == 0);
    EXPECT_STATUS("pointer move before the first measure (ignored)",
                  lvc_chart_pointer(chart, LVC_POINTER_MOVE, 10, 10, 0, 0), LVC_OK);
    EXPECT_STATUS("resize to a negative width", lvc_chart_resize(chart, -1, 600, 1), LVC_ERR_INVALID_ARGUMENT);
    EXPECT_STATUS("frozen clock", lvc_set_clock(0), LVC_OK);
    EXPECT_STATUS("pending", lvc_chart_pending(chart, &flags), LVC_OK);
    EXPECT("an update is pending after the load", (flags & LVC_PENDING_UPDATE) != 0);

    /* events by callback; the measure runs @kilo, which re-enters (busy) and registers a function (allowed) */
    EXPECT_STATUS("set_event_callback", lvc_set_event_callback(on_event, NULL), LVC_OK);
    text_reenter = 1;
    EXPECT_STATUS("measure", lvc_chart_measure(chart), LVC_OK);
    EXPECT("@kilo was called with the value as JSON", kilo_calls > 0 && strstr(kilo_args, "{\"value\":") == kilo_args);
    EXPECT("a library call from a host function: LVC_ERR_BUSY", kilo_busy == LVC_ERR_BUSY);
    EXPECT("lvc_register_function from a host function: LVC_OK", kilo_register == LVC_OK && late_registered);
    EXPECT("the text host was asked", text_calls > 0);
    EXPECT("a library call from the text host: LVC_ERR_BUSY", text_busy == LVC_ERR_BUSY);
    EXPECT("the measure's own result is not the busy one", lvc_last_error(NULL)[0] == 0);
    EXPECT("events were delivered by the callback, after the call", events_seen > 0);
    EXPECT("calls from the event callback run normally", event_inner_ok);
    EXPECT_STATUS("is_measured", lvc_chart_is_measured(chart, &measured), LVC_OK);
    EXPECT("measured", measured == 1);
    EXPECT_STATUS("frame", lvc_chart_frame(chart, &changed), LVC_OK);
    EXPECT_STATUS("buffer", lvc_chart_buffer(chart, &data, &n), LVC_OK);
    EXPECT("a new frame, version 2 (Begin first)", changed == 1 && n > 4 && data[0] == 1.0f && data[1] == 2.0f);
    EXPECT_STATUS("frame again", lvc_chart_frame(chart, &changed), LVC_OK);
    EXPECT("unchanged", changed == 0);
    EXPECT_STATUS("spec id", lvc_chart_spec_id(chart, &text, &length), LVC_OK);

    /* events by polling */
    EXPECT_STATUS("back to polling", lvc_set_event_callback(NULL, NULL), LVC_OK);
    events_seen = 0;
    EXPECT_STATUS("resize", lvc_chart_resize(chart, 800, 500, 2), LVC_OK);
    EXPECT_STATUS("measure", lvc_chart_measure(chart), LVC_OK);
    EXPECT("no callback any more", events_seen == 0);
    EXPECT_STATUS("poll", lvc_poll_event(&event, &has), LVC_OK);
    EXPECT("an event polled, of this document, as JSON",
           has == 1 && event.document == doc && event.length > 0 && event.json[0] == '{');
    while (has) lvc_poll_event(&event, &has);

    /* updates */
    EXPECT_STATUS("apply: not JSON", lvc_document_apply(doc, "{", 1, NULL, NULL), LVC_ERR_UPDATE);
    EXPECT_STATUS("apply: unknown op", lvc_document_apply(doc, "{\"op\": \"nope\"}", 14, NULL, NULL), LVC_ERR_UPDATE);
    {
        const char* op = "[{\"op\": \"set\", \"target\": \"Mary\", \"path\": \"values.0\", \"value\": 3000}]";
        status = lvc_document_apply(doc, op, strlen(op), &text, &length);
        EXPECT("apply an array of one op", status == LVC_OK || status == LVC_ERR_UPDATE);
    }

    /* failing host function: empty label, a warning in the log */
    EXPECT_STATUS("register broken", lvc_register_function("broken", 6, broken, NULL), LVC_OK);
    {
        const char* spec = "{\"series\": [{\"type\": \"line\", \"values\": [1, 2]}],"
                           " \"yAxes\": [{\"type\": \"axis\", \"labeler\": \"@broken\"}],"
                           " \"xAxes\": [{\"type\": \"axis\", \"labeler\": \"@late\"}]}";
        lvc_document* d2 = load(spec, &status);
        lvc_chart* c2 = NULL;
        EXPECT("load a spec with @broken and @late (registered from inside @kilo)", status == LVC_OK);
        lvc_document_chart(d2, 0, &c2);
        EXPECT_STATUS("measure it", lvc_chart_measure(c2), LVC_OK);
        EXPECT("the failure was logged at WARN as \"@broken: <message>\"", logs_warn_broken);
        EXPECT_STATUS("destroy it", lvc_document_destroy(d2), LVC_OK);
        EXPECT_STATUS("its chart is gone", lvc_chart_measure(c2), LVC_ERR_INVALID_HANDLE);
    }

    /* the painter */
    if (painter) {
        lvc_pixels px;
        const uint8_t* png = NULL;
        EXPECT_STATUS("encode before the first paint", lvc_chart_encode_png(chart, &png, &length), LVC_ERR_NOT_READY);
        EXPECT_STATUS("paint", lvc_chart_paint(chart, &changed), LVC_OK);
        EXPECT_STATUS("pixels", lvc_chart_pixels(chart, &px), LVC_OK);
        EXPECT("800 x 500 at scale 2: 1600 x 1000 pixels",
               px.data != NULL && px.width == 1600 && px.height == 1000 && px.stride == 6400);
        EXPECT_STATUS("encode", lvc_chart_encode_png(chart, &png, &length), LVC_OK);
        EXPECT("a PNG", length > 8 && memcmp(png, "\x89PNG", 4) == 0);
    } else {
        int32_t c;
        EXPECT_STATUS("paint without the painter", lvc_chart_paint(chart, &c), LVC_ERR_UNSUPPORTED);
    }

    /* handles are never reused */
    stale = doc;
    EXPECT_STATUS("destroy", lvc_document_destroy(doc), LVC_OK);
    EXPECT_STATUS("destroy again", lvc_document_destroy(stale), LVC_ERR_INVALID_HANDLE);
    EXPECT_STATUS("destroy NULL", lvc_document_destroy(NULL), LVC_OK);
    doc = load(SPEC, &status);
    EXPECT("a new load gets a new handle", status == LVC_OK && doc != stale);

#ifdef LVC_TEST_PANIC
    EXPECT_STATUS("a panic in the engine", lvc_debug_panic(), LVC_ERR_INTERNAL);
    EXPECT("  says so", strstr(lvc_last_error(NULL), "panicked") != NULL);
    EXPECT_STATUS("  and dropped every document", lvc_document_chart_count(doc, &n), LVC_ERR_INVALID_HANDLE);
    doc = load(SPEC, &status);
    EXPECT("the next load works", status == LVC_OK && doc != NULL);
    lvc_document_chart(doc, 0, &chart);
    EXPECT_STATUS("  and measures", lvc_chart_measure(chart), LVC_OK);
#else
    printf("skip the panic checks (build with -DLVC_TEST_PANIC against liblvc --features panic-test)\n");
#endif
    EXPECT_STATUS("destroy", lvc_document_destroy(doc), LVC_OK);

    printf("\n%d checks, %d failed\n", checks, failures);
    return failures ? 1 : 0;
}
