/*
 * A small JSON reader for the C conformance driver (C99): a DOM whose values remember their source text, so an
 * update operation can be passed to lvc_document_apply exactly as the reference file has it. Strings are decoded to
 * UTF-8 (\uXXXX escapes and surrogate pairs included). Not a general-purpose parser: strict JSON only.
 */
#ifndef LVC_TEST_JSON_H
#define LVC_TEST_JSON_H

#include <stddef.h>

typedef enum { JSON_NULL, JSON_BOOL, JSON_NUMBER, JSON_STRING, JSON_ARRAY, JSON_OBJECT } json_type;

typedef struct json json;
struct json {
    json_type type;
    int boolean;
    double number;
    char* string;        /* JSON_STRING: decoded UTF-8, NUL-terminated */
    size_t length;       /* JSON_STRING: bytes; JSON_ARRAY / JSON_OBJECT: items */
    json* items;         /* JSON_ARRAY, JSON_OBJECT (the members' values) */
    char** keys;         /* JSON_OBJECT: decoded keys */
    const char* source;  /* the value's text in the parsed document */
    size_t source_length;
};

/* Parses text (length bytes); NULL and a message in error (if not NULL) on failure. The DOM points into text for
 * its source spans: keep text alive. */
json* json_parse(const char* text, size_t length, char* error, size_t error_capacity);
void json_free(json* value);

/* The member of an object (NULL when absent or when value is not an object). */
const json* json_get(const json* value, const char* key);
/* The item of an array (NULL when out of range). */
const json* json_at(const json* value, size_t index);
/* The number of a JSON number, or fallback. */
double json_number(const json* value, double fallback);
/* The string of a JSON string, or NULL. */
const char* json_string(const json* value);
int json_is_null(const json* value);

#endif
