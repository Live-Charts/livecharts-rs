/* A small JSON reader for the C conformance driver (json.h). */
#define _CRT_SECURE_NO_WARNINGS
#include "json.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    const char* p;
    const char* end;
    char* error;
    size_t error_capacity;
    int failed;
} parser;

static void fail(parser* s, const char* message)
{
    if (!s->failed && s->error && s->error_capacity > 0) {
        snprintf(s->error, s->error_capacity, "%s at byte %ld", message, (long)(s->end - s->p));
    }
    s->failed = 1;
}

static void skip_ws(parser* s)
{
    while (s->p < s->end && (*s->p == ' ' || *s->p == '\t' || *s->p == '\n' || *s->p == '\r')) s->p++;
}

static void put_utf8(char** out, unsigned long cp)
{
    char* o = *out;
    if (cp < 0x80) {
        *o++ = (char)cp;
    } else if (cp < 0x800) {
        *o++ = (char)(0xC0 | (cp >> 6));
        *o++ = (char)(0x80 | (cp & 0x3F));
    } else if (cp < 0x10000) {
        *o++ = (char)(0xE0 | (cp >> 12));
        *o++ = (char)(0x80 | ((cp >> 6) & 0x3F));
        *o++ = (char)(0x80 | (cp & 0x3F));
    } else {
        *o++ = (char)(0xF0 | (cp >> 18));
        *o++ = (char)(0x80 | ((cp >> 12) & 0x3F));
        *o++ = (char)(0x80 | ((cp >> 6) & 0x3F));
        *o++ = (char)(0x80 | (cp & 0x3F));
    }
    *out = o;
}

static int hex4(parser* s, unsigned long* out)
{
    unsigned long v = 0;
    int i;
    if (s->end - s->p < 4) return 0;
    for (i = 0; i < 4; i++) {
        char c = s->p[i];
        v <<= 4;
        if (c >= '0' && c <= '9') v |= (unsigned long)(c - '0');
        else if (c >= 'a' && c <= 'f') v |= (unsigned long)(c - 'a' + 10);
        else if (c >= 'A' && c <= 'F') v |= (unsigned long)(c - 'A' + 10);
        else return 0;
    }
    s->p += 4;
    *out = v;
    return 1;
}

/* Reads a string (s->p at the opening quote); returns malloc'd UTF-8 and its length. */
static char* parse_string(parser* s, size_t* length)
{
    char* out;
    char* o;
    const char* start = ++s->p;
    /* the decoded text is never longer than the source */
    while (s->p < s->end && *s->p != '"') {
        if (*s->p == '\\') s->p++;
        s->p++;
    }
    if (s->p >= s->end) {
        fail(s, "unterminated string");
        return NULL;
    }
    out = (char*)malloc((size_t)(s->p - start) + 1);
    o = out;
    s->p = start;
    while (*s->p != '"') {
        char c = *s->p++;
        if (c != '\\') {
            *o++ = c;
            continue;
        }
        c = *s->p++;
        switch (c) {
        case '"': *o++ = '"'; break;
        case '\\': *o++ = '\\'; break;
        case '/': *o++ = '/'; break;
        case 'b': *o++ = '\b'; break;
        case 'f': *o++ = '\f'; break;
        case 'n': *o++ = '\n'; break;
        case 'r': *o++ = '\r'; break;
        case 't': *o++ = '\t'; break;
        case 'u': {
            unsigned long cp, low;
            if (!hex4(s, &cp)) {
                fail(s, "bad \\u escape");
                free(out);
                return NULL;
            }
            if (cp >= 0xD800 && cp <= 0xDBFF && s->end - s->p >= 6 && s->p[0] == '\\' && s->p[1] == 'u') {
                const char* save = s->p;
                s->p += 2;
                if (hex4(s, &low) && low >= 0xDC00 && low <= 0xDFFF) {
                    cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                } else {
                    s->p = save;
                }
            }
            if (cp >= 0xD800 && cp <= 0xDFFF) cp = 0xFFFD; /* a lone surrogate */
            put_utf8(&o, cp);
            break;
        }
        default:
            fail(s, "bad escape");
            free(out);
            return NULL;
        }
    }
    s->p++; /* the closing quote */
    *o = 0;
    *length = (size_t)(o - out);
    return out;
}

static void parse_value(parser* s, json* v, int depth);

static void push(json** items, size_t* n, size_t* capacity)
{
    if (*n == *capacity) {
        *capacity = *capacity ? *capacity * 2 : 4;
        *items = (json*)realloc(*items, *capacity * sizeof(json));
    }
    memset(&(*items)[*n], 0, sizeof(json));
    (*n)++;
}

static void parse_value(parser* s, json* v, int depth)
{
    memset(v, 0, sizeof *v);
    skip_ws(s);
    if (s->p >= s->end) {
        fail(s, "unexpected end");
        return;
    }
    if (depth > 200) {
        fail(s, "too deep");
        return;
    }
    v->source = s->p;
    if (*s->p == '{' || *s->p == '[') {
        int object = *s->p == '{';
        size_t capacity = 0, key_capacity = 0;
        v->type = object ? JSON_OBJECT : JSON_ARRAY;
        s->p++;
        skip_ws(s);
        if (s->p < s->end && *s->p == (object ? '}' : ']')) {
            s->p++;
        } else {
            for (;;) {
                skip_ws(s);
                if (object) {
                    size_t key_length;
                    char* key;
                    if (s->p >= s->end || *s->p != '"') {
                        fail(s, "expected a key");
                        break;
                    }
                    key = parse_string(s, &key_length);
                    if (!key) break;
                    if (v->length == key_capacity) {
                        key_capacity = key_capacity ? key_capacity * 2 : 4;
                        v->keys = (char**)realloc(v->keys, key_capacity * sizeof(char*));
                    }
                    v->keys[v->length] = key;
                    skip_ws(s);
                    if (s->p >= s->end || *s->p != ':') {
                        free(key);
                        fail(s, "expected ':'");
                        break;
                    }
                    s->p++;
                }
                push(&v->items, &v->length, &capacity);
                parse_value(s, &v->items[v->length - 1], depth + 1);
                if (s->failed) break;
                skip_ws(s);
                if (s->p < s->end && *s->p == ',') {
                    s->p++;
                    continue;
                }
                if (s->p < s->end && *s->p == (object ? '}' : ']')) {
                    s->p++;
                    break;
                }
                fail(s, object ? "expected ',' or '}'" : "expected ',' or ']'");
                break;
            }
        }
    } else if (*s->p == '"') {
        v->type = JSON_STRING;
        v->string = parse_string(s, &v->length);
    } else if (s->end - s->p >= 4 && memcmp(s->p, "null", 4) == 0) {
        v->type = JSON_NULL;
        s->p += 4;
    } else if (s->end - s->p >= 4 && memcmp(s->p, "true", 4) == 0) {
        v->type = JSON_BOOL;
        v->boolean = 1;
        s->p += 4;
    } else if (s->end - s->p >= 5 && memcmp(s->p, "false", 5) == 0) {
        v->type = JSON_BOOL;
        s->p += 5;
    } else {
        char buffer[64];
        size_t n = 0;
        char* end;
        while (s->p + n < s->end && n < sizeof buffer - 1 && strchr("+-0123456789.eE", s->p[n])) n++;
        memcpy(buffer, s->p, n);
        buffer[n] = 0;
        v->type = JSON_NUMBER;
        v->number = strtod(buffer, &end);
        if (n == 0 || end != buffer + n) {
            fail(s, "bad value");
            return;
        }
        s->p += n;
    }
    v->source_length = (size_t)(s->p - v->source);
}

static void free_value(json* v)
{
    size_t i;
    if (v->type == JSON_STRING) free(v->string);
    if (v->type == JSON_ARRAY || v->type == JSON_OBJECT) {
        for (i = 0; i < v->length; i++) {
            free_value(&v->items[i]);
            if (v->type == JSON_OBJECT) free(v->keys[i]);
        }
        free(v->items);
        free(v->keys);
    }
}

json* json_parse(const char* text, size_t length, char* error, size_t error_capacity)
{
    parser s;
    json* v = (json*)malloc(sizeof(json));
    s.p = text;
    s.end = text + length;
    s.error = error;
    s.error_capacity = error_capacity;
    s.failed = 0;
    parse_value(&s, v, 0);
    skip_ws(&s);
    if (!s.failed && s.p != s.end) fail(&s, "text after the value");
    if (s.failed) {
        free_value(v);
        free(v);
        return NULL;
    }
    return v;
}

void json_free(json* value)
{
    if (!value) return;
    free_value(value);
    free(value);
}

const json* json_get(const json* value, const char* key)
{
    size_t i;
    if (!value || value->type != JSON_OBJECT) return NULL;
    for (i = 0; i < value->length; i++)
        if (strcmp(value->keys[i], key) == 0) return &value->items[i];
    return NULL;
}

const json* json_at(const json* value, size_t index)
{
    if (!value || value->type != JSON_ARRAY || index >= value->length) return NULL;
    return &value->items[index];
}

double json_number(const json* value, double fallback)
{
    return value && value->type == JSON_NUMBER ? value->number : fallback;
}

const char* json_string(const json* value)
{
    return value && value->type == JSON_STRING ? value->string : NULL;
}

int json_is_null(const json* value)
{
    return !value || value->type == JSON_NULL;
}
