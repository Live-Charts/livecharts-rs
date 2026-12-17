/*
 * The conformance corpus through the C API (C99): every spec and suite of the oracle's references, driven like the
 * Rust runner (crates/conformance/src/drive.rs) but with every engine call made through lvc.h, and every frame
 * compared with the reference bit for bit. Text is measured by the host: the text-host callbacks answer from the
 * oracle's recorded table (references/text.json), and a question the table does not have fails the suite.
 *
 *   conformance --references <dir> --corpus <dir> --world <world.geojson> [--png <dir>] [spec ...]
 *
 * --png also paints every new settled, hover and steps frame through lvc_chart_paint and writes it to
 * <dir>/<spec>.<key>.png, the oracle's PNG names (tests/png_diff.py compares them; needs a build with the painter).
 * Exit status: 0 when every suite the oracle produced passes, 1 otherwise, 2 on a usage or setup error.
 */
#define _CRT_SECURE_NO_WARNINGS
#include "json.h"
#include "lvc.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define WIDTH 900.0f
#define HEIGHT 600.0f
#define ZOOM_FIT_DELAY 300

/* ------------------------------------------------------------------------------------------------ small helpers */

static char* read_file(const char* path, size_t* length)
{
    FILE* f = fopen(path, "rb");
    char* data;
    long n;
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    n = ftell(f);
    fseek(f, 0, SEEK_SET);
    data = (char*)malloc((size_t)n + 1);
    if (n > 0 && fread(data, 1, (size_t)n, f) != (size_t)n) {
        fclose(f);
        free(data);
        return NULL;
    }
    fclose(f);
    data[n] = 0;
    if (length) *length = (size_t)n;
    return data;
}

static char* copy(const char* s, size_t n)
{
    char* c = (char*)malloc(n + 1);
    memcpy(c, s, n);
    c[n] = 0;
    return c;
}

static void die(const char* what, lvc_status status)
{
    fprintf(stderr, "conformance: %s: %s: %s\n", what, lvc_status_name(status), lvc_last_error(NULL));
    exit(2);
}

/* ------------------------------------------------------------------------------------------------ the text table */

/* An open-addressing hash map from a question's key to its answer in text.json. */
typedef struct {
    const char* key;
    const json* value;
} entry;

typedef struct {
    entry* slots;
    size_t capacity;
} table;

static uint64_t hash(const char* s, size_t n)
{
    uint64_t h = 1469598103934665603ull;
    size_t i;
    for (i = 0; i < n; i++) h = (h ^ (unsigned char)s[i]) * 1099511628211ull;
    return h;
}

static void table_build(table* t, const json* object)
{
    size_t i;
    t->capacity = 16;
    while (object && t->capacity < object->length * 2 + 16) t->capacity *= 2;
    t->slots = (entry*)calloc(t->capacity, sizeof(entry));
    for (i = 0; object && i < object->length; i++) {
        size_t at = (size_t)(hash(object->keys[i], strlen(object->keys[i])) & (t->capacity - 1));
        while (t->slots[at].key) at = (at + 1) & (t->capacity - 1);
        t->slots[at].key = object->keys[i];
        t->slots[at].value = &object->items[i];
    }
}

static const json* table_find(const table* t, const char* key, size_t n)
{
    size_t at = (size_t)(hash(key, n) & (t->capacity - 1));
    while (t->slots[at].key) {
        if (strlen(t->slots[at].key) == n && memcmp(t->slots[at].key, key, n) == 0) return t->slots[at].value;
        at = (at + 1) & (t->capacity - 1);
    }
    return NULL;
}

typedef struct {
    const char* default_family;
    table families, metrics, shapes;
    int misses;
    char first_miss[512];
} text_table;

static text_table texts;

static void miss(const char* what, const char* key, size_t n)
{
    if (texts.misses++ == 0) snprintf(texts.first_miss, sizeof texts.first_miss, "%s %.*s", what, (int)n, key);
}

/* "family|weight|slant" (+ "|text"), as the table's keys */
static size_t text_key(char* out, size_t capacity, const char* family, size_t family_length, int32_t weight,
                       int32_t slant, const char* text, size_t text_length)
{
    int n = snprintf(out, capacity, "%.*s|%d|%d", (int)family_length, family, (int)weight, (int)slant);
    size_t k = (size_t)n;
    if (text && k + 1 + text_length < capacity) {
        out[k++] = '|';
        memcpy(out + k, text, text_length);
        k += text_length;
        out[k] = 0;
    }
    return k;
}

static lvc_status host_default_family(void* user_data, const char** out_family, size_t* out_length)
{
    (void)user_data;
    *out_family = texts.default_family;
    *out_length = strlen(texts.default_family);
    return LVC_OK;
}

static lvc_status host_has_family(void* user_data, const char* family, size_t family_length, int32_t* out_exists)
{
    const json* v = table_find(&texts.families, family, family_length);
    (void)user_data;
    if (!v) {
        miss("family", family, family_length);
        return LVC_ERR_NOT_FOUND;
    }
    *out_exists = v->type == JSON_BOOL && v->boolean;
    return LVC_OK;
}

static lvc_status host_font_metrics(void* user_data, const char* family, size_t family_length, int32_t weight,
                                    int32_t slant, float* out_metrics)
{
    char key[1024];
    size_t n = text_key(key, sizeof key, family, family_length, weight, slant, NULL, 0);
    const json* v = table_find(&texts.metrics, key, n);
    size_t i;
    (void)user_data;
    if (!v || v->type != JSON_ARRAY || v->length != 5) {
        miss("metrics", key, n);
        return LVC_ERR_NOT_FOUND;
    }
    for (i = 0; i < 5; i++) out_metrics[i] = (float)v->items[i].number;
    return LVC_OK;
}

static lvc_status host_shape(void* user_data, const char* family, size_t family_length, int32_t weight, int32_t slant,
                             const char* text, size_t text_length, int32_t* out_advances, size_t count)
{
    static char* key;
    static size_t capacity;
    const json* v;
    size_t n, i;
    (void)user_data;
    if (capacity < family_length + text_length + 64) {
        capacity = (family_length + text_length + 64) * 2;
        key = (char*)realloc(key, capacity);
    }
    n = text_key(key, capacity, family, family_length, weight, slant, text, text_length);
    v = table_find(&texts.shapes, key, n);
    if (!v || v->type != JSON_ARRAY || v->length != count) {
        miss("shape", key, n);
        return LVC_ERR_NOT_FOUND;
    }
    for (i = 0; i < count; i++) out_advances[i] = (int32_t)v->items[i].number;
    return LVC_OK;
}

/* ------------------------------------------------------------------------------------------------ references */

typedef struct {
    char* key;
    float* data;
    size_t count;
} frame;

typedef struct {
    frame* items;
    size_t n, capacity;
} frames;

static void frames_add(frames* f, const char* key, const float* data, size_t count)
{
    frame* x;
    if (f->n == f->capacity) {
        f->capacity = f->capacity ? f->capacity * 2 : 16;
        f->items = (frame*)realloc(f->items, f->capacity * sizeof(frame));
    }
    x = &f->items[f->n++];
    x->key = copy(key, strlen(key));
    x->count = count;
    x->data = (float*)malloc(count ? count * sizeof(float) : 1);
    if (count) memcpy(x->data, data, count * sizeof(float));
}

static void frames_free(frames* f)
{
    size_t i;
    for (i = 0; i < f->n; i++) {
        free(f->items[i].key);
        free(f->items[i].data);
    }
    free(f->items);
    memset(f, 0, sizeof *f);
}

static const frame* frames_find(const frames* f, const char* key)
{
    size_t i;
    for (i = 0; i < f->n; i++)
        if (strcmp(f->items[i].key, key) == 0) return &f->items[i];
    return NULL;
}

/* The .frames format: per frame a 7-bit-encoded length + UTF-8 key, an int32 count, count float32 (little endian). */
static int read_frames(const char* path, frames* out)
{
    size_t n, i = 0;
    unsigned char* b = (unsigned char*)read_file(path, &n);
    if (!b) return 0;
    while (i < n) {
        size_t len = 0, count, k;
        int shift = 0;
        char key[256];
        float* data;
        for (;;) {
            unsigned char c = b[i++];
            len |= (size_t)(c & 0x7f) << shift;
            shift += 7;
            if (!(c & 0x80)) break;
        }
        if (len >= sizeof key || i + len + 4 > n) break;
        memcpy(key, b + i, len);
        key[len] = 0;
        i += len;
        count = (size_t)b[i] | ((size_t)b[i + 1] << 8) | ((size_t)b[i + 2] << 16) | ((size_t)b[i + 3] << 24);
        i += 4;
        data = (float*)malloc(count ? count * sizeof(float) : 1);
        for (k = 0; k < count; k++) {
            uint32_t u = (uint32_t)b[i] | ((uint32_t)b[i + 1] << 8) | ((uint32_t)b[i + 2] << 16) |
                         ((uint32_t)b[i + 3] << 24);
            memcpy(&data[k], &u, 4);
            i += 4;
        }
        frames_add(out, key, data, count);
        free(data);
    }
    free(b);
    return 1;
}

/* ------------------------------------------------------------------------------------------------ the driver */

typedef struct {
    const char* name;      /* <folder>/<Group>.<Name> */
    const json* doc;       /* the reference's driver inputs and frame lists */
    const char* spec;      /* the corpus file's text */
    size_t spec_length;
    const char* base_dir;  /* the corpus folder the spec is in (its relative map sources) */
    const char* png_dir;   /* NULL: no painting */
    char error[1024];      /* the first failure */
    frames got;            /* the frames recorded */
    int events;            /* events polled */
    int pngs;              /* PNGs written */
} run;

static int failf(run* r, const char* what, lvc_status status)
{
    if (!r->error[0])
        snprintf(r->error, sizeof r->error, "%s: %s: %s", what, lvc_status_name(status), lvc_last_error(NULL));
    return 0;
}

#define CHECK(r, call)                                                                                               \
    do {                                                                                                             \
        lvc_status s_ = (call);                                                                                      \
        if (s_ != LVC_OK) return failf((r), #call, s_);                                                              \
    } while (0)

static void drain(run* r)
{
    lvc_event e;
    int32_t has = 1;
    while (lvc_poll_event(&e, &has) == LVC_OK && has) r->events++;
}

/* Records the chart's frame (empty when unchanged). With --png the frame comes from lvc_chart_paint (a frame, then
 * the painting), and every new settled, hover and steps frame is saved as the oracle names its PNGs (it paints the
 * same frames). */
static int record(run* r, lvc_chart* chart, const char* key)
{
    int32_t changed = 0;
    const float* data = NULL;
    size_t count = 0;
    if (r->png_dir) CHECK(r, lvc_chart_paint(chart, &changed));
    else CHECK(r, lvc_chart_frame(chart, &changed));
    if (changed) CHECK(r, lvc_chart_buffer(chart, &data, &count));
    frames_add(&r->got, key, data, changed ? count : 0);
    if (changed && count > 0 && r->png_dir) {
        char path[1024];
        snprintf(path, sizeof path, "%s/%s.%s.png", r->png_dir, r->name, key);
        CHECK(r, lvc_chart_save_png(chart, path, strlen(path)));
        r->pngs++;
    }
    return 1;
}

/* How many updates were requested for the chart so far (the oracle counts the update throttler's calls). */
static uint64_t update_requests(run* r, lvc_chart* chart)
{
    uint64_t count = 0;
    lvc_status s = lvc_debug_update_requests(chart, &count);
    if (s != LVC_OK) failf(r, "lvc_debug_update_requests", s);
    return count;
}

static uint32_t pending(run* r, lvc_chart* chart)
{
    uint32_t flags = 0;
    lvc_status s = lvc_chart_pending(chart, &flags);
    if (s != LVC_OK) failf(r, "lvc_chart_pending", s);
    return flags;
}

/* Loads the spec at 900 x 600 and measures every chart (drive.rs: open). */
static int open_spec(run* r, int animations, lvc_document** doc, lvc_chart*** charts, size_t* n)
{
    lvc_load_options o;
    size_t i;
    lvc_load_options_default(&o);
    o.flags = animations ? 0 : LVC_LOAD_NO_ANIMATIONS;
    o.base_dir = r->base_dir;
    o.base_dir_length = strlen(r->base_dir);
    o.width = WIDTH;
    o.height = HEIGHT;
    o.scale = 1.0f;
    CHECK(r, lvc_document_load(r->spec, r->spec_length, &o, doc));
    CHECK(r, lvc_document_chart_count(*doc, n));
    *charts = (lvc_chart**)calloc(*n ? *n : 1, sizeof(lvc_chart*));
    for (i = 0; i < *n; i++) {
        CHECK(r, lvc_document_chart(*doc, i, &(*charts)[i]));
        CHECK(r, lvc_chart_resize((*charts)[i], WIDTH, HEIGHT, 1.0f));
    }
    for (i = 0; i < *n; i++) CHECK(r, lvc_chart_measure((*charts)[i]));
    return 1;
}

static int point(const json* v, float* x, float* y)
{
    if (!v || v->type != JSON_ARRAY || v->length < 2) return 0;
    *x = (float)v->items[0].number;
    *y = (float)v->items[1].number;
    return 1;
}

/* An operation the oracle also rejected ("t=<at> op failed" in its log) is skipped on both sides. */
static int oracle_rejected(const json* log, long at)
{
    char prefix[64];
    size_t i, n = (size_t)snprintf(prefix, sizeof prefix, "t=%ld op failed", at);
    for (i = 0; log && log->type == JSON_ARRAY && i < log->length; i++) {
        const char* l = json_string(&log->items[i]);
        if (l && strncmp(l, prefix, n) == 0) return 1;
    }
    return 0;
}

static int apply_ops(run* r, lvc_document* doc, const json* ops, const json* log, long at)
{
    size_t i;
    for (i = 0; ops && ops->type == JSON_ARRAY && i < ops->length; i++) {
        const json* op = &ops->items[i];
        lvc_status s = lvc_document_apply(doc, op->source, op->source_length, NULL, NULL);
        if (s != LVC_OK && !oracle_rejected(log, at)) return failf(r, "lvc_document_apply", s);
    }
    return 1;
}

static int settled(run* r, const char* suite, lvc_document** doc)
{
    lvc_chart** charts = NULL;
    size_t n = 0, i;
    float x, y;
    int ok = 1, has_pointer;
    char key[64];
    CHECK(r, lvc_set_clock(0));
    if (!open_spec(r, 0, doc, &charts, &n)) {
        free(charts);
        return 0;
    }
    if (strcmp(suite, "hover") == 0) {
        x = WIDTH / 2;
        y = HEIGHT / 2;
        has_pointer = 1;
    } else {
        has_pointer = point(json_get(r->doc, "settledPointer"), &x, &y);
    }
    for (i = 0; ok && has_pointer && i < n; i++) {
        lvc_status s = lvc_debug_hover(charts[i], x, y);
        if (s != LVC_OK) ok = failf(r, "lvc_debug_hover", s);
    }
    for (i = 0; ok && i < n; i++) {
        snprintf(key, sizeof key, "%s.c%u", suite, (unsigned)i);
        ok = record(r, charts[i], key);
    }
    free(charts);
    return ok;
}

static int animated(run* r, lvc_document** doc)
{
    const json* s = json_get(r->doc, "schedule");
    const json* events = json_get(s, "events");
    const json* log = json_get(json_get(json_get(r->doc, "suites"), "anim"), "log");
    long from = (long)json_number(json_get(s, "from"), 0), to = (long)json_number(json_get(s, "to"), 0);
    long step = (long)json_number(json_get(s, "step"), 50), t;
    size_t next = 0, n = 0, i;
    lvc_chart** charts = NULL;
    int ok = 1;
    char key[64];
    CHECK(r, lvc_set_clock(0));
    if (!open_spec(r, 1, doc, &charts, &n)) {
        free(charts);
        return 0;
    }
    for (t = from; ok && t <= to; t += step) {
        while (ok && events && next < events->length && (long)json_number(json_get(&events->items[next], "at"), 0) <= t) {
            const json* e = &events->items[next++];
            long at = (long)json_number(json_get(e, "at"), 0);
            float cx, cy, mx, my;
            int click = point(json_get(e, "click"), &cx, &cy);
            lvc_set_clock((double)at);
            if (!apply_ops(r, *doc, json_get(e, "ops"), log, at)) {
                ok = 0;
                break;
            }
            if (click) {
                /* the hover at the point, then the spec's pointer events without the chart's handlers */
                if (lvc_debug_hover(charts[0], cx, cy) != LVC_OK ||
                    lvc_debug_pointer_event(charts[0], LVC_POINTER_MOVE, cx, cy, 0) != LVC_OK ||
                    lvc_debug_pointer_event(charts[0], LVC_POINTER_DOWN, cx, cy, 1) != LVC_OK ||
                    lvc_debug_pointer_event(charts[0], LVC_POINTER_UP, cx, cy, 0) != LVC_OK) {
                    ok = failf(r, "the click", LVC_ERR_UPDATE);
                    break;
                }
            }
            for (i = 0; ok && i < n; i++) {
                lvc_status st = lvc_chart_measure(charts[i]);
                if (st != LVC_OK) ok = failf(r, "lvc_chart_measure", st);
            }
            if (ok && point(json_get(e, "move"), &mx, &my)) {
                for (i = 0; i < n; i++) lvc_debug_hover(charts[i], mx, my);
            }
            if (ok && click) lvc_debug_hover(charts[0], cx, cy);
        }
        if (!ok) break;
        lvc_set_clock((double)t);
        for (i = 0; ok && i < n; i++) {
            snprintf(key, sizeof key, "anim.c%u.t%ld", (unsigned)i, t);
            ok = record(r, charts[i], key);
            /* a forced update (a globe rotating) is measured at once, at the frame's time */
            if (ok && (pending(r, charts[i]) & LVC_PENDING_FORCED)) {
                lvc_status st = lvc_chart_measure(charts[i]);
                if (st != LVC_OK) ok = failf(r, "lvc_chart_measure (forced)", st);
            }
        }
    }
    free(charts);
    return ok;
}

static int gesture(run* r, lvc_chart* chart, const json* g)
{
    const char* kind = json_string(json_at(g, 0));
    float x = (float)json_number(json_at(g, 1), 0), y = (float)json_number(json_at(g, 2), 0);
    float value = (float)json_number(json_at(g, 3), 0);
    int32_t k;
    lvc_status s;
    if (!kind) return failf(r, "a gesture without a kind", LVC_ERR_INVALID_ARGUMENT);
    if (strcmp(kind, "move") == 0 || strcmp(kind, "drag") == 0) k = LVC_POINTER_MOVE;
    else if (strcmp(kind, "down") == 0) k = LVC_POINTER_DOWN;
    else if (strcmp(kind, "up") == 0) k = LVC_POINTER_UP;
    else if (strcmp(kind, "leave") == 0) k = LVC_POINTER_LEAVE;
    else if (strcmp(kind, "wheel") == 0) k = LVC_POINTER_WHEEL;
    else if (strcmp(kind, "pinch") == 0) k = LVC_POINTER_PINCH;
    else return failf(r, kind, LVC_ERR_INVALID_ARGUMENT);
    s = lvc_chart_pointer(chart, k, x, y, (k == LVC_POINTER_DOWN || k == LVC_POINTER_UP) ? (int32_t)value : 0, value);
    if (s != LVC_OK) return failf(r, "lvc_chart_pointer", s);
    return 1;
}

static int stepped(run* r, lvc_document** doc)
{
    const json* s = json_get(r->doc, "steps");
    const json* events = json_get(s, "events");
    const json* log = json_get(json_get(json_get(r->doc, "suites"), "steps"), "log");
    long from = (long)json_number(json_get(s, "from"), 0), to = (long)json_number(json_get(s, "to"), 0);
    long step = (long)json_number(json_get(s, "step"), 50), t;
    size_t next = 0, n = 0, i, j;
    lvc_chart** charts = NULL;
    long* fits;
    uint64_t* calls;
    int ok = 1;
    char key[64];
    CHECK(r, lvc_set_clock(0));
    if (!open_spec(r, 1, doc, &charts, &n)) {
        free(charts);
        return 0;
    }
    fits = (long*)malloc((n ? n : 1) * sizeof(long));
    calls = (uint64_t*)malloc((n ? n : 1) * sizeof(uint64_t));
    for (i = 0; i < n; i++) fits[i] = -1; /* when each chart's zoom fit is due */
    for (t = from; ok && t <= to; t += step) {
        for (i = 0; ok && i < n; i++) {
            if (fits[i] < 0 || fits[i] > t) continue;
            lvc_set_clock((double)fits[i]);
            fits[i] = -1;
            for (j = 0; j < n; j++) calls[j] = update_requests(r, charts[j]);
            if (lvc_chart_zoom_fit(charts[i]) != LVC_OK) {
                ok = failf(r, "lvc_chart_zoom_fit", LVC_ERR_UPDATE);
                break;
            }
            /* the updates the fit requested, in chart order, as the oracle counts the update throttler's calls: an
             * update still pending from an earlier measure (a shared axis' range) is not the fit's */
            for (j = 0; ok && j < n; j++) {
                if (update_requests(r, charts[j]) != calls[j] && lvc_chart_measure(charts[j]) != LVC_OK)
                    ok = failf(r, "lvc_chart_measure", LVC_ERR_UPDATE);
            }
            drain(r);
        }
        while (ok && events && next < events->length && (long)json_number(json_get(&events->items[next], "at"), 0) <= t) {
            const json* e = &events->items[next++];
            const json* pointer = json_get(e, "pointer");
            const json* reattach = json_get(e, "reattach");
            long at = (long)json_number(json_get(e, "at"), 0);
            size_t target = (size_t)json_number(json_get(e, "chart"), 0);
            lvc_chart* h;
            lvc_set_clock((double)at);
            if (target >= n) {
                ok = failf(r, "a step's chart is out of range", LVC_ERR_INVALID_ARGUMENT);
                break;
            }
            h = charts[target];
            for (j = 0; ok && pointer && pointer->type == JSON_ARRAY && j < pointer->length; j++)
                ok = gesture(r, h, &pointer->items[j]);
            if (!ok) break;
            if (pending(r, h) & LVC_PENDING_ZOOM_FIT) fits[target] = at + ZOOM_FIT_DELAY;
            if (!apply_ops(r, *doc, json_get(e, "ops"), log, at)) {
                ok = 0;
                break;
            }
            if (reattach && reattach->type == JSON_BOOL && reattach->boolean) {
                for (j = 0; j < n; j++) {
                    lvc_chart_attach(charts[j], 0);
                    lvc_chart_attach(charts[j], 1);
                }
            }
            for (j = 0; ok && j < n; j++) {
                lvc_status st = lvc_chart_measure(charts[j]);
                if (st != LVC_OK) ok = failf(r, "lvc_chart_measure", st);
            }
            drain(r);
        }
        if (!ok) break;
        lvc_set_clock((double)t);
        for (i = 0; ok && i < n; i++) {
            snprintf(key, sizeof key, "steps.c%u.t%ld", (unsigned)i, t);
            ok = record(r, charts[i], key);
        }
    }
    free(fits);
    free(calls);
    free(charts);
    return ok;
}

/* Compares the recorded frames with the reference's, float for float (bit patterns). */
static int compare(run* r, const char* suite, const frames* ref, int* passed, int* total)
{
    const json* list = json_get(json_get(json_get(r->doc, "suites"), suite), "frames");
    size_t i, k;
    *passed = 0;
    *total = list ? (int)list->length : 0;
    if (!list || list->length != r->got.n) {
        snprintf(r->error, sizeof r->error, "%u frames, the reference has %u", (unsigned)r->got.n,
                 list ? (unsigned)list->length : 0u);
        return 0;
    }
    for (i = 0; i < list->length; i++) {
        const char* key = json_string(json_get(&list->items[i], "key"));
        const frame* theirs = key ? frames_find(ref, key) : NULL;
        const frame* mine = &r->got.items[i];
        int same = 1;
        if (!theirs || strcmp(key, mine->key) != 0) {
            if (!r->error[0]) snprintf(r->error, sizeof r->error, "frame %s: missing or out of order", mine->key);
            continue;
        }
        for (k = 0; same && k < theirs->count && k < mine->count; k++) {
            if (memcmp(&theirs->data[k], &mine->data[k], 4) != 0) {
                same = 0;
                if (!r->error[0])
                    snprintf(r->error, sizeof r->error, "%s: float %u of %u: %g expected, %g found", key, (unsigned)k,
                             (unsigned)theirs->count, theirs->data[k], mine->data[k]);
            }
        }
        if (same && theirs->count != mine->count) {
            same = 0;
            if (!r->error[0])
                snprintf(r->error, sizeof r->error, "%s: %u floats expected, %u found", key, (unsigned)theirs->count,
                         (unsigned)mine->count);
        }
        if (same) (*passed)++;
    }
    return *passed == *total;
}

static int by_name(const void* a, const void* b)
{
    return strcmp(*(const char* const*)a, *(const char* const*)b);
}

static const char* arg(int argc, char** argv, const char* name, const char* fallback)
{
    int i;
    for (i = 1; i + 1 < argc; i++)
        if (strcmp(argv[i], name) == 0) return argv[i + 1];
    return fallback;
}

int main(int argc, char** argv)
{
    const char* refs = arg(argc, argv, "--references", "artifacts/references");
    const char* corpus = arg(argc, argv, "--corpus", "corpus");
    const char* world = arg(argc, argv, "--world", NULL);
    const char* png_dir = arg(argc, argv, "--png", NULL);
    static const char* suites[] = { "settled", "hover", "anim", "steps" };
    char path[1024], error[256];
    char** names = NULL;
    size_t n_names = 0, capacity = 0, i, k;
    int pass = 0, fail = 0, oracle = 0, frames_equal = 0, frames_total = 0, events = 0, pngs = 0, a;
    char* manifest;
    char* text;
    json* text_doc;
    lvc_init_options init;
    lvc_text_host host;
    clock_t started = clock();

    /* the specs: the references' manifest (spec, suite, ...), or the arguments */
    for (a = 1; a < argc; a++) {
        if (argv[a][0] == '-' && argv[a][1] == '-') {
            a++;
            continue;
        }
        if (n_names == capacity) names = (char**)realloc(names, (capacity = capacity * 2 + 64) * sizeof(char*));
        names[n_names++] = copy(argv[a], strlen(argv[a]));
    }
    if (n_names == 0) {
        char* line;
        snprintf(path, sizeof path, "%s/manifest.tsv", refs);
        manifest = read_file(path, NULL);
        if (!manifest) {
            fprintf(stderr, "conformance: cannot read %s\n", path);
            return 2;
        }
        for (line = strtok(manifest, "\n"); line; line = strtok(NULL, "\n")) {
            char* tab = strchr(line, '\t');
            if (line[0] == '#' || !tab || strncmp(line, "text.json", 9) == 0) continue;
            *tab = 0;
            if (n_names > 0 && strcmp(names[n_names - 1], line) == 0) continue;
            if (n_names == capacity) names = (char**)realloc(names, (capacity = capacity * 2 + 64) * sizeof(char*));
            names[n_names++] = copy(line, strlen(line));
        }
        free(manifest);
        qsort(names, n_names, sizeof(char*), by_name);
    }

    /* the text table, through the text host */
    snprintf(path, sizeof path, "%s/text.json", refs);
    text = read_file(path, &k);
    if (!text) {
        fprintf(stderr, "conformance: cannot read %s\n", path);
        return 2;
    }
    text_doc = json_parse(text, k, error, sizeof error);
    if (!text_doc) {
        fprintf(stderr, "conformance: %s: %s\n", path, error);
        return 2;
    }
    texts.default_family = json_string(json_get(text_doc, "defaultFamily"));
    if (!texts.default_family) texts.default_family = "";
    table_build(&texts.families, json_get(text_doc, "families"));
    table_build(&texts.metrics, json_get(text_doc, "metrics"));
    table_build(&texts.shapes, json_get(text_doc, "shape"));

    memset(&host, 0, sizeof host);
    host.struct_size = sizeof host;
    host.default_family = host_default_family;
    host.has_family = host_has_family;
    host.font_metrics = host_font_metrics;
    host.shape = host_shape;
    lvc_init_options_default(&init);
    init.text_backend = LVC_TEXT_HOST;
    init.text_host = &host;
    if (lvc_init(&init) != LVC_OK) die("lvc_init", LVC_ERR_INTERNAL);
    printf("%s\n", lvc_engine_version());

    /* LiveCharts' world map, the map a map chart shows by default */
    if (world) {
        size_t n;
        char* geojson = read_file(world, &n);
        lvc_status s;
        if (!geojson) {
            fprintf(stderr, "conformance: cannot read %s\n", world);
            return 2;
        }
        s = lvc_register_resource("world", 5, geojson, n);
        if (s != LVC_OK) die("lvc_register_resource(world)", s);
        free(geojson);
    }

    printf("%-48s %-22s %-22s %-22s %-22s\n", "spec", "settled", "hover", "anim", "steps");
    for (i = 0; i < n_names; i++) {
        const char* name = names[i];
        char folder[256], cells[4][64];
        size_t spec_length, doc_length;
        char* spec;
        char* doc_text;
        json* doc;
        frames ref;
        const char* slash = strchr(name, '/');
        memset(&ref, 0, sizeof ref);
        snprintf(folder, sizeof folder, "%s/%.*s", corpus, slash ? (int)(slash - name) : 0, name);
        snprintf(path, sizeof path, "%s/%s.json", refs, name);
        doc_text = read_file(path, &doc_length);
        doc = doc_text ? json_parse(doc_text, doc_length, error, sizeof error) : NULL;
        snprintf(path, sizeof path, "%s/%s.json", corpus, name);
        spec = read_file(path, &spec_length);
        snprintf(path, sizeof path, "%s/%s.frames", refs, name);
        if (!doc || !spec || !read_frames(path, &ref)) {
            fprintf(stderr, "conformance: cannot read the reference or the spec of %s\n", name);
            return 2;
        }
        for (k = 0; k < 4; k++) {
            const json* suite = json_get(json_get(doc, "suites"), suites[k]);
            run r;
            lvc_document* d = NULL;
            int ok, passed = 0, total = 0;
            strcpy(cells[k], "-");
            if (!suite) continue;
            if (!json_is_null(json_get(suite, "error"))) {
                strcpy(cells[k], "oracle error");
                oracle++;
                continue;
            }
            memset(&r, 0, sizeof r);
            r.name = name;
            r.doc = doc;
            r.spec = spec;
            r.spec_length = spec_length;
            r.base_dir = folder;
            r.png_dir = (k == 2) ? NULL : png_dir; /* the oracle paints no animation frames */
            texts.misses = 0;
            if (k < 2) ok = settled(&r, suites[k], &d);
            else if (k == 2) ok = animated(&r, &d);
            else ok = stepped(&r, &d);
            drain(&r);
            if (d && lvc_document_destroy(d) != LVC_OK) ok = failf(&r, "lvc_document_destroy", LVC_ERR_INTERNAL);
            lvc_set_clock(LVC_CLOCK_REAL);
            if (ok && texts.misses)
                ok = 0, snprintf(r.error, sizeof r.error, "text question not in the oracle's table: %s",
                                 texts.first_miss);
            if (ok) ok = compare(&r, suites[k], &ref, &passed, &total);
            else total = (int)r.got.n;
            frames_equal += passed;
            frames_total += total;
            events += r.events;
            pngs += r.pngs;
            if (ok) {
                pass++;
                snprintf(cells[k], sizeof cells[k], "pass %d/%d", passed, total);
            } else {
                fail++;
                snprintf(cells[k], sizeof cells[k], "FAIL %d/%d", passed, total);
                fprintf(stderr, "FAIL %s %s: %s\n", name, suites[k], r.error);
            }
            frames_free(&r.got);
        }
        printf("%-48s %-22s %-22s %-22s %-22s\n", name, cells[0], cells[1], cells[2], cells[3]);
        frames_free(&ref);
        json_free(doc);
        free(doc_text);
        free(spec);
    }
    printf("\n%u specs, %d suites through the C API: %d pass (bit-exact), %d fail, %d skipped by the oracle\n",
           (unsigned)n_names, pass + fail, pass, fail, oracle);
    printf("frames equal: %d of %d; events polled: %d; PNGs painted: %d; %.1f s CPU\n", frames_equal, frames_total,
           events, pngs, (double)(clock() - started) / CLOCKS_PER_SEC);
    for (i = 0; i < n_names; i++) free(names[i]);
    free(names);
    json_free(text_doc);
    free(text);
    return fail ? 1 : 0;
}
