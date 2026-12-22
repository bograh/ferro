#include "ferro_rt.h"

#include <inttypes.h>
#include <stdlib.h>
#include <string.h>

void ferro_panic(const char *msg, const char *loc) {
    fflush(stdout);
    fprintf(stderr, "panic at %s: %s\n", loc, msg);
    fflush(stderr);
    _Exit(101);
}

void *ferro_alloc(size_t size) {
    /* malloc(0) may return NULL; every allocation gets at least a byte. */
    void *p = malloc(size == 0 ? 1 : size);
    if (p == NULL) {
        fflush(stdout);
        fputs("panic: out of memory\n", stderr);
        fflush(stderr);
        _Exit(101);
    }
    return p;
}

void ferro_free(void *p) { free(p); }

void ferro_write_str(FILE *f, const char *s, size_t len) { fwrite(s, 1, len, f); }

void ferro_write_i64(FILE *f, int64_t v) { fprintf(f, "%" PRId64, v); }

void ferro_write_u64(FILE *f, uint64_t v) { fprintf(f, "%" PRIu64, v); }

void ferro_write_bool(FILE *f, bool v) { fputs(v ? "true" : "false", f); }

void ferro_write_newline(FILE *f) { fputc('\n', f); }

/* ----- floats -------------------------------------------------------------
 * Rust prints the shortest decimal that reads back as the same value.
 * We find it by trying %.*e with increasing precision until it round-trips,
 * then lay the digits out the way Rust does:
 *   Display: always positional ("100000000000000000000", "0.0000001", "1")
 *   Debug:   positional with at least one fractional digit ("1.0"), but
 *            scientific ("1e20", "1.5e-7") when |v| < 1e-4 or |v| >= 1e16. */

/* Fills `digits` with the significant digits (no dot, no trailing zeros)
 * and returns the decimal exponent of the first digit: v = d.ddd × 10^exp. */
static int shortest_digits(double v, bool is_f32, char *digits) {
    char buf[40];
    int max = is_f32 ? 9 : 17;
    for (int p = 1; p <= max; p++) {
        snprintf(buf, sizeof buf, "%.*e", p - 1, v);
        /* For f32, read back as float directly: strtod then a cast would
         * round twice. */
        if (is_f32 ? strtof(buf, NULL) == (float)v : strtod(buf, NULL) == v) break;
    }
    /* buf is "d.ddde[+-]xx" or "de[+-]xx" (v is positive and finite). */
    int n = 0;
    char *p = buf;
    for (; *p != 'e'; p++) {
        if (*p != '.') digits[n++] = *p;
    }
    while (n > 1 && digits[n - 1] == '0') n--;
    digits[n] = '\0';
    return atoi(p + 1);
}

static void write_float(FILE *f, double v, bool is_f32, bool debug) {
    if (v != v) {
        fputs("NaN", f);
        return;
    }
    if (signbit(v)) {
        fputc('-', f);
        v = -v;
    }
    if (isinf(v)) {
        fputs("inf", f);
        return;
    }
    if (v == 0) {
        fputs(debug ? "0.0" : "0", f);
        return;
    }
    char digits[24];
    int exp = shortest_digits(v, is_f32, digits);
    int n = (int)strlen(digits);
    if (debug && (v < 1e-4 || v >= 1e16)) {
        fputc(digits[0], f);
        if (n > 1) {
            fputc('.', f);
            fputs(digits + 1, f);
        }
        fprintf(f, "e%d", exp);
        return;
    }
    if (exp < 0) {
        fputs("0.", f);
        for (int i = 0; i < -exp - 1; i++) fputc('0', f);
        fputs(digits, f);
        return;
    }
    /* Integer part: digits[0..=exp], padded with zeros. */
    for (int i = 0; i <= exp; i++) fputc(i < n ? digits[i] : '0', f);
    if (n > exp + 1) {
        fputc('.', f);
        fputs(digits + exp + 1, f);
    } else if (debug) {
        fputs(".0", f);
    }
}

void ferro_write_f64(FILE *f, double v, bool debug) { write_float(f, v, false, debug); }

void ferro_write_f32(FILE *f, float v, bool debug) { write_float(f, (double)v, true, debug); }

/* ----- chars --------------------------------------------------------------- */

static void write_utf8(FILE *f, uint32_t c) {
    if (c < 0x80) {
        fputc((int)c, f);
    } else if (c < 0x800) {
        fputc((int)(0xC0 | (c >> 6)), f);
        fputc((int)(0x80 | (c & 0x3F)), f);
    } else if (c < 0x10000) {
        fputc((int)(0xE0 | (c >> 12)), f);
        fputc((int)(0x80 | ((c >> 6) & 0x3F)), f);
        fputc((int)(0x80 | (c & 0x3F)), f);
    } else {
        fputc((int)(0xF0 | (c >> 18)), f);
        fputc((int)(0x80 | ((c >> 12) & 0x3F)), f);
        fputc((int)(0x80 | ((c >> 6) & 0x3F)), f);
        fputc((int)(0x80 | (c & 0x3F)), f);
    }
}

void ferro_write_char(FILE *f, uint32_t c, bool debug) {
    if (!debug) {
        write_utf8(f, c);
        return;
    }
    fputc('\'', f);
    switch (c) {
    case '\n': fputs("\\n", f); break;
    case '\r': fputs("\\r", f); break;
    case '\t': fputs("\\t", f); break;
    case '\0': fputs("\\0", f); break;
    case '\'': fputs("\\'", f); break;
    case '\\': fputs("\\\\", f); break;
    default:
        /* C0 controls, DEL and C1 controls, as Rust's escape_debug. */
        if (c < 0x20 || (c >= 0x7F && c <= 0x9F)) {
            fprintf(f, "\\u{%" PRIx32 "}", c);
        } else {
            write_utf8(f, c);
        }
    }
    fputc('\'', f);
}
