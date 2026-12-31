/* `flockfile` and `getc_unlocked` are from POSIX, and hidden by -std=c11
 * without this. It must come before the first header. */
#define _POSIX_C_SOURCE 200809L

#include "ferro_rt.h"

#include <errno.h>
#include <inttypes.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

/* Around calls that may block the thread: with goroutines, the thread
 * hands its share of them to another while it waits. */
#if FERRO_SCHED
#define BLOCK_ENTER() ferro_block_enter()
#define BLOCK_EXIT() ferro_block_exit()
#else
#define BLOCK_ENTER() ((void)0)
#define BLOCK_EXIT() ((void)0)
#endif

/* ThreadSanitizer can't see the lock on a FILE, but sees the buffer that
 * the inlined `getc_unlocked` reads. These tell it about the lock. */
#if FERRO_SCHED && FERRO_TSAN
void __tsan_acquire(void *addr);
void __tsan_release(void *addr);
#define FILE_LOCKED(f) __tsan_acquire(f)
#define FILE_UNLOCKING(f) __tsan_release(f)
#else
#define FILE_LOCKED(f) ((void)0)
#define FILE_UNLOCKING(f) ((void)0)
#endif

void ferro_panic(const char *msg, const char *loc) {
    ferro_buf b;
    ferro_panic_start(&b, loc);
    ferro_write_str(&b, msg, strlen(msg));
    ferro_panic_end(&b);
}

void ferro_panic_start(ferro_buf *b, const char *loc) {
    ferro_buf_init(b);
#if FERRO_SCHED
    /* With goroutines, the message names the one that panics. A panic in
     * `main`, goroutine 0, reads as it does without them. */
    int64_t id = ferro_goroutine_id();
    if (id > 0) {
        ferro_write_str(b, "panic in goroutine ", 19);
        ferro_write_i64(b, id);
        ferro_write_str(b, " at ", 4);
        ferro_write_str(b, loc, strlen(loc));
        ferro_write_str(b, ": ", 2);
        return;
    }
#endif
    ferro_write_str(b, "panic at ", 9);
    ferro_write_str(b, loc, strlen(loc));
    ferro_write_str(b, ": ", 2);
}

void ferro_panic_end(ferro_buf *b) {
    ferro_write_newline(b);
#if FERRO_SCHED
    /* Only the first panic is printed; a later one stops here. */
    ferro_sched_panic_claim();
#endif
    /* What the program printed comes first. */
    fflush(stdout);
    ferro_buf_print(b, stderr);
    fflush(stderr);
    _Exit(101);
}

static _Noreturn void out_of_memory(void) {
#if FERRO_SCHED
    ferro_sched_panic_claim();
    int64_t id = ferro_goroutine_id();
    if (id > 0) {
        fflush(stdout);
        fprintf(stderr, "panic in goroutine %" PRId64 ": out of memory\n", id);
        fflush(stderr);
        _Exit(101);
    }
#endif
    fflush(stdout);
    fputs("panic: out of memory\n", stderr);
    fflush(stderr);
    _Exit(101);
}

void *ferro_alloc(size_t size) {
    /* malloc(0) may return NULL; every allocation gets at least a byte. */
    void *p = malloc(size == 0 ? 1 : size);
    if (p == NULL) out_of_memory();
    return p;
}

void ferro_free(void *p) { free(p); }

void *ferro_rc_alloc(size_t size) {
    char *header = ferro_alloc(FERRO_RC_HEADER + size);
    void *value = header + FERRO_RC_HEADER;
    *ferro_rc_count(value) = 1;
    return value;
}

void ferro_rc_free(void *value) { ferro_free((char *)value - FERRO_RC_HEADER); }

/* ----- output -------------------------------------------------------------- */

void ferro_buf_grow(ferro_buf *b, size_t extra) {
    size_t cap = b->cap * 2;
    if (cap < b->len + extra) cap = b->len + extra;
    char *ptr = ferro_alloc(cap);
    memcpy(ptr, b->ptr, b->len);
    if (b->ptr != b->room) ferro_free(b->ptr);
    b->ptr = ptr;
    b->cap = cap;
}

void ferro_buf_print(ferro_buf *b, FILE *f) {
    fwrite(b->ptr, 1, b->len, f);
    if (b->ptr != b->room) ferro_free(b->ptr);
}

ferro_string ferro_buf_string(ferro_buf *b) {
    if (b->ptr == b->room) return ferro_string_from(b->room, b->len);
    ferro_string s = {b->ptr, b->len, b->cap};
    return s;
}

void ferro_print_str(FILE *f, const char *s, size_t len) { fwrite(s, 1, len, f); }

static void buf_putc(ferro_buf *b, char c) { ferro_write_str(b, &c, 1); }

static void buf_puts(ferro_buf *b, const char *s) { ferro_write_str(b, s, strlen(s)); }

void ferro_write_u64(ferro_buf *b, uint64_t v) {
    char digits[20];
    size_t i = sizeof digits;
    do {
        digits[--i] = (char)('0' + v % 10);
        v /= 10;
    } while (v > 0);
    ferro_write_str(b, digits + i, sizeof digits - i);
}

void ferro_write_i64(ferro_buf *b, int64_t v) {
    if (v < 0) {
        buf_putc(b, '-');
        /* Unsigned, so that the smallest value has a positive form. */
        ferro_write_u64(b, 0 - (uint64_t)v);
        return;
    }
    ferro_write_u64(b, (uint64_t)v);
}

void ferro_write_bool(ferro_buf *b, bool v) { buf_puts(b, v ? "true" : "false"); }

void ferro_write_newline(ferro_buf *b) { buf_putc(b, '\n'); }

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

static void write_float(ferro_buf *f, double v, bool is_f32, bool debug) {
    if (v != v) {
        buf_puts(f, "NaN");
        return;
    }
    if (signbit(v)) {
        buf_putc(f, '-');
        v = -v;
    }
    if (isinf(v)) {
        buf_puts(f, "inf");
        return;
    }
    if (v == 0) {
        buf_puts(f, debug ? "0.0" : "0");
        return;
    }
    char digits[24];
    int exp = shortest_digits(v, is_f32, digits);
    int n = (int)strlen(digits);
    if (debug && (v < 1e-4 || v >= 1e16)) {
        buf_putc(f, digits[0]);
        if (n > 1) {
            buf_putc(f, '.');
            buf_puts(f, digits + 1);
        }
        char e[16];
        snprintf(e, sizeof e, "e%d", exp);
        buf_puts(f, e);
        return;
    }
    if (exp < 0) {
        buf_puts(f, "0.");
        for (int i = 0; i < -exp - 1; i++) buf_putc(f, '0');
        buf_puts(f, digits);
        return;
    }
    /* Integer part: digits[0..=exp], padded with zeros. */
    for (int i = 0; i <= exp; i++) buf_putc(f, i < n ? digits[i] : '0');
    if (n > exp + 1) {
        buf_putc(f, '.');
        buf_puts(f, digits + exp + 1);
    } else if (debug) {
        buf_puts(f, ".0");
    }
}

void ferro_write_f64(ferro_buf *f, double v, bool debug) { write_float(f, v, false, debug); }

void ferro_write_f32(ferro_buf *f, float v, bool debug) { write_float(f, (double)v, true, debug); }

/* ----- chars --------------------------------------------------------------- */

/* `\u{1b}`, Rust's escape for a control character. */
static void write_escape(ferro_buf *f, uint32_t c) {
    char e[16];
    snprintf(e, sizeof e, "\\u{%" PRIx32 "}", c);
    buf_puts(f, e);
}

static void write_utf8(ferro_buf *f, uint32_t c) {
    if (c < 0x80) {
        buf_putc(f, (char)c);
    } else if (c < 0x800) {
        buf_putc(f, (char)(0xC0 | (c >> 6)));
        buf_putc(f, (char)(0x80 | (c & 0x3F)));
    } else if (c < 0x10000) {
        buf_putc(f, (char)(0xE0 | (c >> 12)));
        buf_putc(f, (char)(0x80 | ((c >> 6) & 0x3F)));
        buf_putc(f, (char)(0x80 | (c & 0x3F)));
    } else {
        buf_putc(f, (char)(0xF0 | (c >> 18)));
        buf_putc(f, (char)(0x80 | ((c >> 12) & 0x3F)));
        buf_putc(f, (char)(0x80 | ((c >> 6) & 0x3F)));
        buf_putc(f, (char)(0x80 | (c & 0x3F)));
    }
}

void ferro_write_char(ferro_buf *f, uint32_t c, bool debug) {
    if (!debug) {
        write_utf8(f, c);
        return;
    }
    buf_putc(f, '\'');
    switch (c) {
    case '\n': buf_puts(f, "\\n"); break;
    case '\r': buf_puts(f, "\\r"); break;
    case '\t': buf_puts(f, "\\t"); break;
    case '\0': buf_puts(f, "\\0"); break;
    case '\'': buf_puts(f, "\\'"); break;
    case '\\': buf_puts(f, "\\\\"); break;
    default:
        /* C0 controls, DEL and C1 controls, as Rust's escape_debug. */
        if (c < 0x20 || (c >= 0x7F && c <= 0x9F)) {
            write_escape(f, c);
        } else {
            write_utf8(f, c);
        }
    }
    buf_putc(f, '\'');
}

/* ----- strings ------------------------------------------------------------- */

/* Makes room for `extra` more bytes, at least doubling the capacity. */
static void string_reserve(ferro_string *s, size_t extra) {
    if (s->cap - s->len >= extra) return;
    size_t cap = s->cap * 2;
    if (cap < s->len + extra) cap = s->len + extra;
    if (cap < 8) cap = 8;
    char *ptr = realloc(s->ptr, cap);
    if (ptr == NULL) out_of_memory();
    s->ptr = ptr;
    s->cap = cap;
}

/* Appends `len` bytes. `p` must not point into `s`'s buffer: it may move. */
static void string_append(ferro_string *s, const char *p, size_t len) {
    if (len == 0) return;
    string_reserve(s, len);
    memcpy(s->ptr + s->len, p, len);
    s->len += len;
}

ferro_string ferro_string_from(const char *s, size_t len) {
    ferro_string r = ferro_string_new();
    string_append(&r, s, len);
    return r;
}

ferro_string ferro_string_clone(const ferro_string *s) { return ferro_string_from(s->ptr, s->len); }

void ferro_string_drop(ferro_string *s) { ferro_free(s->ptr); }

bool ferro_string_eq(const ferro_string *a, const ferro_string *b) {
    return a->len == b->len && (a->len == 0 || memcmp(a->ptr, b->ptr, a->len) == 0);
}

int ferro_string_cmp(const ferro_string *a, const ferro_string *b) {
    size_t n = a->len < b->len ? a->len : b->len;
    int c = n == 0 ? 0 : memcmp(a->ptr, b->ptr, n);
    return c != 0 ? (c > 0) - (c < 0) : ferro_cmp_u64(a->len, b->len);
}

uint64_t ferro_string_hash(const ferro_string *s) {
    /* Eight bytes at a time, read so that the byte order of the machine
     * doesn't matter. The length tells "a" and "a\0" apart. */
    uint64_t h = s->len;
    for (size_t i = 0; i < s->len; i += 8) {
        size_t n = s->len - i < 8 ? s->len - i : 8;
        uint64_t word = 0;
        for (size_t j = 0; j < n; j++) word |= (uint64_t)(unsigned char)s->ptr[i + j] << (8 * j);
        h = ferro_hash_add(h, word);
    }
    return ferro_hash_u64(h);
}

ferro_string ferro_string_concat(const ferro_string *a, const ferro_string *b) {
    ferro_string r = ferro_string_new();
    string_reserve(&r, a->len + b->len);
    string_append(&r, a->ptr, a->len);
    string_append(&r, b->ptr, b->len);
    return r;
}

int64_t ferro_string_len(const ferro_string *s) { return (int64_t)s->len; }

/* Writes the UTF-8 encoding of `c` to `buf` and returns its length. */
static size_t utf8_encode(uint32_t c, char *buf) {
    if (c < 0x80) {
        buf[0] = (char)c;
        return 1;
    }
    if (c < 0x800) {
        buf[0] = (char)(0xC0 | (c >> 6));
        buf[1] = (char)(0x80 | (c & 0x3F));
        return 2;
    }
    if (c < 0x10000) {
        buf[0] = (char)(0xE0 | (c >> 12));
        buf[1] = (char)(0x80 | ((c >> 6) & 0x3F));
        buf[2] = (char)(0x80 | (c & 0x3F));
        return 3;
    }
    buf[0] = (char)(0xF0 | (c >> 18));
    buf[1] = (char)(0x80 | ((c >> 12) & 0x3F));
    buf[2] = (char)(0x80 | ((c >> 6) & 0x3F));
    buf[3] = (char)(0x80 | (c & 0x3F));
    return 4;
}

/* The char that starts at `p` (valid UTF-8); stores its length in `*n`. */
static uint32_t utf8_decode(const char *p, size_t *n) {
    const unsigned char *u = (const unsigned char *)p;
    if (u[0] < 0x80) {
        *n = 1;
        return u[0];
    }
    if (u[0] < 0xE0) {
        *n = 2;
        return ((uint32_t)(u[0] & 0x1F) << 6) | (u[1] & 0x3F);
    }
    if (u[0] < 0xF0) {
        *n = 3;
        return ((uint32_t)(u[0] & 0x0F) << 12) | ((uint32_t)(u[1] & 0x3F) << 6) | (u[2] & 0x3F);
    }
    *n = 4;
    return ((uint32_t)(u[0] & 0x07) << 18) | ((uint32_t)(u[1] & 0x3F) << 12) |
           ((uint32_t)(u[2] & 0x3F) << 6) | (u[3] & 0x3F);
}

/* Checks the `n` (> 0) bytes at `u`. Returns the length of the char they
 * start with if that is well-formed UTF-8. Otherwise returns 0 and stores
 * in `*bad` the length of the invalid part: the longest start of a
 * well-formed sequence, or else 1. (Unicode's "maximal subpart", which
 * Rust's lossy decoding replaces with one U+FFFD.) */
static size_t utf8_check(const unsigned char *u, size_t n, size_t *bad) {
    size_t len;
    unsigned char lo = 0x80, hi = 0xBF;
    *bad = 1;
    if (u[0] < 0x80) return 1;
    if (u[0] >= 0xC2 && u[0] <= 0xDF) {
        len = 2;
    } else if (u[0] >= 0xE0 && u[0] <= 0xEF) {
        len = 3;
        if (u[0] == 0xE0) lo = 0xA0; /* no overlong encodings */
        if (u[0] == 0xED) hi = 0x9F; /* no surrogates */
    } else if (u[0] >= 0xF0 && u[0] <= 0xF4) {
        len = 4;
        if (u[0] == 0xF0) lo = 0x90; /* no overlong encodings */
        if (u[0] == 0xF4) hi = 0x8F; /* nothing above U+10FFFF */
    } else {
        return 0;
    }
    for (size_t i = 1; i < len; i++) {
        if (i >= n || u[i] < lo || u[i] > hi) return 0;
        *bad = i + 1;
        lo = 0x80;
        hi = 0xBF;
    }
    return len;
}

/* The length of the longest start of the `n` bytes at `p` that is
 * well-formed UTF-8. */
static size_t utf8_valid_prefix(const char *p, size_t n) {
    const unsigned char *u = (const unsigned char *)p;
    size_t i = 0, len, bad;
    for (;;) {
        /* Eight ASCII bytes at a time, while there are. */
        uint64_t w;
        while (n - i >= 8 && (memcpy(&w, u + i, 8), (w & UINT64_C(0x8080808080808080)) == 0)) i += 8;
        if (i == n || (len = utf8_check(u + i, n - i, &bad)) == 0) break;
        i += len;
    }
    return i;
}

void ferro_string_push(ferro_string *s, uint32_t c) {
    char buf[4];
    string_append(s, buf, utf8_encode(c, buf));
}

void ferro_string_push_str(ferro_string *s, const ferro_string *t) {
    /* Reserve first: if `t` is `s`, its buffer may move, and `t->ptr`
     * follows it. The copy then reads the old text and writes after it. */
    size_t len = t->len;
    if (len == 0) return;
    string_reserve(s, len);
    memcpy(s->ptr + s->len, t->ptr, len);
    s->len += len;
}

/* Unicode White_Space, which is what Rust's `char::is_whitespace` tests. */
static bool is_whitespace(uint32_t c) {
    return c == ' ' || (c >= 0x09 && c <= 0x0D) || c == 0x85 || c == 0xA0 || c == 0x1680 ||
           (c >= 0x2000 && c <= 0x200A) || c == 0x2028 || c == 0x2029 || c == 0x202F ||
           c == 0x205F || c == 0x3000;
}

/* Whether the char at `p` is whitespace; `*n` is its length. ASCII, which
 * most text is, needs no decoding. */
static inline bool whitespace_at(const char *p, size_t *n) {
    unsigned char c = (unsigned char)*p;
    if (c < 0x80) {
        *n = 1;
        return c == ' ' || (c >= 0x09 && c <= 0x0D);
    }
    return is_whitespace(utf8_decode(p, n));
}

ferro_string ferro_string_trim(const ferro_string *s) {
    /* The empty string's `ptr` is NULL, and NULL + 0 is undefined in C. */
    if (s->len == 0) return ferro_string_new();
    size_t start = 0, end = s->len, n;
    while (start < end && is_whitespace(utf8_decode(s->ptr + start, &n))) start += n;
    while (end > start) {
        /* Step back over continuation bytes to the start of the last char. */
        size_t last = end - 1;
        while (last > start && ((unsigned char)s->ptr[last] & 0xC0) == 0x80) last--;
        if (!is_whitespace(utf8_decode(s->ptr + last, &n))) break;
        end = last;
    }
    return ferro_string_from(s->ptr + start, end - start);
}

bool ferro_string_is_char_boundary(const ferro_string *s, int64_t i) {
    if (i < 0 || (uint64_t)i > s->len) return false;
    return (uint64_t)i == s->len || ((unsigned char)s->ptr[i] & 0xC0) != 0x80;
}

/* Panics at `loc` with `what`, which says which call failed and why. */
static _Noreturn void string_index_panic(const char *what, const char *loc) {
    ferro_panic(what, loc);
}

ferro_string ferro_string_substring(const ferro_string *s, int64_t lo, int64_t hi, const char *loc) {
    char msg[160];
    if (lo < 0 || hi < lo || (uint64_t)hi > s->len) {
        if (lo >= 0 && hi < lo) {
            snprintf(msg, sizeof msg, "substring %" PRId64 "..%" PRId64 ": the start is after the end",
                     lo, hi);
        } else {
            snprintf(msg, sizeof msg,
                     "substring %" PRId64 "..%" PRId64 " is out of range for a string of %zu bytes",
                     lo, hi, s->len);
        }
        string_index_panic(msg, loc);
    }
    int64_t bad = !ferro_string_is_char_boundary(s, lo)   ? lo
                  : !ferro_string_is_char_boundary(s, hi) ? hi
                                                          : -1;
    if (bad >= 0) {
        snprintf(msg, sizeof msg,
                 "substring %" PRId64 "..%" PRId64 ": byte %" PRId64 " is inside a character", lo, hi,
                 bad);
        string_index_panic(msg, loc);
    }
    if (lo == hi) return ferro_string_new();
    return ferro_string_from(s->ptr + lo, (size_t)(hi - lo));
}

/* Panics unless `from` is a char boundary of `s`; `what` names the call. */
static void check_from(const ferro_string *s, int64_t from, const char *what, const char *loc) {
    if (ferro_string_is_char_boundary(s, from)) return;
    char msg[160];
    if (from < 0 || (uint64_t)from > s->len) {
        snprintf(msg, sizeof msg, "%s at byte %" PRId64 ", out of range for a string of %zu bytes",
                 what, from, s->len);
    } else {
        snprintf(msg, sizeof msg, "%s at byte %" PRId64 ", which is inside a character", what, from);
    }
    string_index_panic(msg, loc);
}

int64_t ferro_string_find(const ferro_string *s, const ferro_string *pat, int64_t from,
                          const char *loc) {
    if (loc != NULL) check_from(s, from, "find_from", loc);
    size_t i = (size_t)from, m = pat->len;
    if (m == 0) return from;
    if (m > s->len - i) return -1;
    const char *hay = s->ptr, *last = s->ptr + (s->len - m);
    unsigned char first = (unsigned char)pat->ptr[0];
    /* memchr finds candidates for the first byte; a valid pattern in a
     * valid string can only match at a char boundary. */
    for (const char *p = hay + i; p <= last;) {
        p = memchr(p, first, (size_t)(last - p) + 1);
        if (p == NULL) return -1;
        if (memcmp(p + 1, pat->ptr + 1, m - 1) == 0) return (int64_t)(p - hay);
        p++;
    }
    return -1;
}

/* Whether a byte is ASCII whitespace, as `trim` sees it. */
static const bool ascii_space[128] = {
    ['\t'] = true, ['\n'] = true, ['\v'] = true, ['\f'] = true, ['\r'] = true, [' '] = true,
};

int64_t ferro_string_find_whitespace(const ferro_string *s, int64_t from, const char *loc) {
    check_from(s, from, "find_whitespace_from", loc);
    const unsigned char *u = (const unsigned char *)s->ptr;
    size_t i = (size_t)from, len = s->len, n;
    while (i < len) {
        unsigned char c = u[i];
        if (c < 0x80) {
            if (ascii_space[c]) return (int64_t)i;
            i++;
        } else if (is_whitespace(utf8_decode(s->ptr + i, &n))) {
            return (int64_t)i;
        } else {
            i += n;
        }
    }
    return -1;
}

ferro_string ferro_string_to_upper(const ferro_string *s) {
    ferro_string r = ferro_string_clone(s);
    for (size_t i = 0; i < r.len; i++) {
        if (r.ptr[i] >= 'a' && r.ptr[i] <= 'z') r.ptr[i] = (char)(r.ptr[i] - 'a' + 'A');
    }
    return r;
}

ferro_string ferro_string_to_lower(const ferro_string *s) {
    ferro_string r = ferro_string_clone(s);
    for (size_t i = 0; i < r.len; i++) {
        if (r.ptr[i] >= 'A' && r.ptr[i] <= 'Z') r.ptr[i] = (char)(r.ptr[i] - 'A' + 'a');
    }
    return r;
}

/* The parse error `msg`, as a new string in `*err`. Returns false. */
static bool parse_error(ferro_string *err, const char *msg) {
    *err = ferro_string_from(msg, strlen(msg));
    return false;
}

bool ferro_string_parse_int(const ferro_string *s, int64_t *out, ferro_string *err) {
    const char *p = s->ptr;
    size_t n = s->len, i = 0;
    if (n == 0) return parse_error(err, "cannot parse integer from empty string");
    bool negative = p[0] == '-';
    if (p[0] == '+' || p[0] == '-') {
        if (n == 1) return parse_error(err, "invalid digit found in string");
        i = 1;
    }
    /* The magnitude, checked against INT64_MAX, or 2^63 for a negative. */
    uint64_t limit = negative ? (uint64_t)INT64_MAX + 1 : (uint64_t)INT64_MAX;
    uint64_t v = 0;
    for (; i < n; i++) {
        if (p[i] < '0' || p[i] > '9') return parse_error(err, "invalid digit found in string");
        unsigned d = (unsigned)(p[i] - '0');
        if (v > (limit - d) / 10) {
            return parse_error(err, negative ? "number too small to fit in target type"
                                             : "number too large to fit in target type");
        }
        v = v * 10 + d;
    }
    if (!negative) {
        *out = (int64_t)v;
    } else if (v == limit) {
        *out = INT64_MIN;
    } else {
        *out = -(int64_t)v;
    }
    return true;
}

/* Whether `p[0..n]` is `word`, ignoring ASCII case. */
static bool equals_ignore_case(const char *p, size_t n, const char *word) {
    if (strlen(word) != n) return false;
    for (size_t i = 0; i < n; i++) {
        char c = p[i] >= 'A' && p[i] <= 'Z' ? (char)(p[i] - 'A' + 'a') : p[i];
        if (c != word[i]) return false;
    }
    return true;
}

/* Rust's float syntax: an optional sign, then `inf`, `infinity` or `nan`
 * in any case, or digits with an optional `.` (at least one digit in all)
 * and an optional exponent `e`/`E`, sign, digits. No whitespace. */
static bool is_float_syntax(const char *p, size_t n) {
    size_t i = 0;
    if (n > 0 && (p[0] == '+' || p[0] == '-')) i = 1;
    if (equals_ignore_case(p + i, n - i, "inf") || equals_ignore_case(p + i, n - i, "infinity") ||
        equals_ignore_case(p + i, n - i, "nan")) {
        return true;
    }
    size_t digits = 0;
    while (i < n && p[i] >= '0' && p[i] <= '9') i++, digits++;
    if (i < n && p[i] == '.') {
        i++;
        while (i < n && p[i] >= '0' && p[i] <= '9') i++, digits++;
    }
    if (digits == 0) return false;
    if (i < n && (p[i] == 'e' || p[i] == 'E')) {
        i++;
        if (i < n && (p[i] == '+' || p[i] == '-')) i++;
        size_t exp_digits = 0;
        while (i < n && p[i] >= '0' && p[i] <= '9') i++, exp_digits++;
        if (exp_digits == 0) return false;
    }
    return i == n;
}

bool ferro_string_parse_float(const ferro_string *s, double *out, ferro_string *err) {
    if (s->len == 0) return parse_error(err, "cannot parse float from empty string");
    if (!is_float_syntax(s->ptr, s->len)) return parse_error(err, "invalid float literal");
    /* strtod needs a NUL-terminated string. With the syntax checked, it
     * reads all of it, rounding correctly; out of range gives inf or 0. */
    char *buf = ferro_alloc(s->len + 1);
    memcpy(buf, s->ptr, s->len);
    buf[s->len] = '\0';
    *out = strtod(buf, NULL);
    ferro_free(buf);
    return true;
}

void ferro_write_string(ferro_buf *f, ferro_string s, bool debug) {
    if (!debug) {
        ferro_write_str(f, s.ptr, s.len);
        return;
    }
    buf_putc(f, '"');
    size_t n;
    for (size_t i = 0; i < s.len; i += n) {
        uint32_t c = utf8_decode(s.ptr + i, &n);
        switch (c) {
        case '\n': buf_puts(f, "\\n"); break;
        case '\r': buf_puts(f, "\\r"); break;
        case '\t': buf_puts(f, "\\t"); break;
        case '\0': buf_puts(f, "\\0"); break;
        case '"': buf_puts(f, "\\\""); break;
        case '\\': buf_puts(f, "\\\\"); break;
        default:
            /* C0 controls, DEL and C1 controls, as for chars. */
            if (c < 0x20 || (c >= 0x7F && c <= 0x9F)) {
                write_escape(f, c);
            } else {
                ferro_write_str(f, s.ptr + i, n);
            }
        }
    }
    buf_putc(f, '"');
}

void ferro_string_chars(const ferro_string *s, uint32_t **ptr, size_t *len, size_t *cap) {
    /* A string is valid UTF-8: each byte but a continuation byte starts a
     * char. */
    const unsigned char *u = (const unsigned char *)s->ptr;
    size_t count = 0, n;
    for (size_t i = 0; i < s->len; i++) count += (u[i] & 0xC0) != 0x80;
    uint32_t *chars = count > 0 ? ferro_alloc(count * sizeof(uint32_t)) : NULL;
    size_t k = 0;
    for (size_t i = 0; i < s->len; i += n) {
        if (u[i] < 0x80) {
            chars[k++] = u[i];
            n = 1;
        } else {
            chars[k++] = utf8_decode(s->ptr + i, &n);
        }
    }
    *ptr = chars;
    *len = *cap = count;
}

void ferro_string_split_whitespace(const ferro_string *s, ferro_string **ptr, size_t *len,
                                   size_t *cap) {
    ferro_string *words = NULL;
    size_t count = 0, room = 0, i = 0, n;
    for (;;) {
        while (i < s->len && whitespace_at(s->ptr + i, &n)) i += n;
        if (i == s->len) break;
        size_t start = i;
        while (i < s->len && !whitespace_at(s->ptr + i, &n)) i += n;
        if (count == room) words = ferro_vec_grow(words, count, &room, sizeof(ferro_string));
        words[count++] = ferro_string_from(s->ptr + start, i - start);
    }
    *ptr = words;
    *len = count;
    *cap = room;
}

/* ----- input ---------------------------------------------------------------- */

/* `s` with each invalid part of its UTF-8 (see `utf8_check`) replaced by
 * U+FFFD, as Rust's `String::from_utf8_lossy` does. Takes `s` over. */
static ferro_string utf8_lossy(ferro_string s) {
    size_t i = utf8_valid_prefix(s.ptr, s.len);
    if (i == s.len) return s;
    ferro_string r = ferro_string_from(s.ptr, i);
    while (i < s.len) {
        size_t bad, len = utf8_check((const unsigned char *)s.ptr + i, s.len - i, &bad);
        if (len > 0) {
            string_append(&r, s.ptr + i, len);
            i += len;
        } else {
            string_append(&r, "\xEF\xBF\xBD", 3);
            i += bad;
        }
    }
    ferro_string_drop(&s);
    return r;
}

bool ferro_read_line(ferro_string *out) {
    /* A prompt written with `print` shows before the program waits. */
    fflush(stdout);
    ferro_string line = ferro_string_new();
    int c = EOF;
    bool any = false;
#if defined(__GLIBC__)
    /* A line that is already in stdin's buffer is copied out at once,
     * without a blocking call: with goroutines, that call would hand this
     * thread's share to another for every line. If another goroutine holds
     * the lock, this one takes the slow way and waits for it there. */
    if (ftrylockfile(stdin) == 0) {
        FILE_LOCKED(stdin);
        char *p = stdin->_IO_read_ptr, *end = stdin->_IO_read_end;
        char *nl = p != NULL && p < end ? memchr(p, '\n', (size_t)(end - p)) : NULL;
        if (nl != NULL) {
            string_append(&line, p, (size_t)(nl - p));
            stdin->_IO_read_ptr = nl + 1;
            any = true;
            c = '\n';
        }
        FILE_UNLOCKING(stdin);
        funlockfile(stdin);
        if (any) goto done;
    }
#endif
    /* The lock is held for the whole line, so the line is read whole. */
    BLOCK_ENTER();
    flockfile(stdin);
    FILE_LOCKED(stdin);
    while ((c = getc_unlocked(stdin)) != EOF) {
        any = true;
        if (c == '\n') break;
        char byte = (char)c;
        string_append(&line, &byte, 1);
    }
    FILE_UNLOCKING(stdin);
    funlockfile(stdin);
    BLOCK_EXIT();
#if defined(__GLIBC__)
done:
#endif
    if (!any) return false;
    if (c == '\n' && line.len > 0 && line.ptr[line.len - 1] == '\r') line.len--;
    *out = utf8_lossy(line);
    return true;
}

/* The error `<path>: <msg>`, or `<path>: <msg> (os error <code>)` when
 * `code` isn't 0, as a new string in `*err`. Returns false. */
static bool file_error(ferro_string *err, const ferro_string *path, const char *msg, int code) {
    ferro_string e = ferro_string_clone(path);
    string_append(&e, ": ", 2);
    string_append(&e, msg, strlen(msg));
    if (code != 0) {
        char num[32];
        int n = snprintf(num, sizeof num, " (os error %d)", code);
        string_append(&e, num, (size_t)n);
    }
    *err = e;
    return false;
}

bool ferro_read_file(const ferro_string *path, ferro_string *out, ferro_string *err) {
    /* A C file name ends at its first NUL. */
    if (path->len > 0 && memchr(path->ptr, '\0', path->len) != NULL) {
        return file_error(err, path, "file name contained an unexpected NUL byte", 0);
    }
    char *name = ferro_alloc(path->len + 1);
    if (path->len > 0) memcpy(name, path->ptr, path->len);
    name[path->len] = '\0';
    errno = 0;
    BLOCK_ENTER();
    FILE *f = fopen(name, "rb");
    ferro_free(name);
    if (f == NULL) {
        int code = errno != 0 ? errno : EIO;
        BLOCK_EXIT();
        return file_error(err, path, strerror(code), code);
    }
    ferro_string text = ferro_string_new();
    /* A regular file is read straight into a buffer of its size, with a
     * byte to spare to see the end. Others grow the buffer as they go. */
    struct stat st;
    if (fstat(fileno(f), &st) == 0 && S_ISREG(st.st_mode) && st.st_size > 0) {
        string_reserve(&text, (size_t)st.st_size + 1);
    }
    errno = 0;
    for (;;) {
        if (text.cap - text.len < 4096) string_reserve(&text, 4096);
        size_t n = fread(text.ptr + text.len, 1, text.cap - text.len, f);
        if (n == 0) break;
        text.len += n;
    }
    if (text.len == 0) {
        ferro_string_drop(&text);
        text = ferro_string_new();
    }
    /* Reading a directory fails here, with EISDIR. */
    int code = ferror(f) ? (errno != 0 ? errno : EIO) : 0;
    fclose(f);
    BLOCK_EXIT();
    if (code != 0) {
        ferro_string_drop(&text);
        return file_error(err, path, strerror(code), code);
    }
    if (utf8_valid_prefix(text.ptr, text.len) != text.len) {
        ferro_string_drop(&text);
        return file_error(err, path, "stream did not contain valid UTF-8", 0);
    }
    *out = text;
    return true;
}

/* ----- vectors ------------------------------------------------------------- */

void *ferro_vec_grow(void *ptr, size_t len, size_t *cap, size_t size) {
    size_t room = *cap * 2;
    if (room < 4) room = 4;
    (void)len;
    /* realloc moves a large buffer by remapping its pages, without a copy. */
    void *grown = realloc(ptr, room * size == 0 ? 1 : room * size);
    if (grown == NULL) out_of_memory();
    *cap = room;
    return grown;
}

void ferro_index_panic(size_t len, int64_t index, const char *loc) {
    char msg[128];
    snprintf(msg, sizeof msg, "index out of bounds: the len is %zu but the index is %" PRId64, len,
             index);
    ferro_panic(msg, loc);
}

void ferro_insert_panic(size_t len, int64_t index, const char *loc) {
    char msg[128];
    snprintf(msg, sizeof msg, "insertion index (is %" PRId64 ") should be <= len (is %zu)", index,
             len);
    ferro_panic(msg, loc);
}

void ferro_remove_panic(size_t len, int64_t index, const char *loc) {
    char msg[128];
    snprintf(msg, sizeof msg, "removal index (is %" PRId64 ") should be < len (is %zu)", index,
             len);
    ferro_panic(msg, loc);
}

/* ----- the process -------------------------------------------------------- */

static int arg_count;
static char **arg_values;

void ferro_set_args(int argc, char **argv) {
    arg_count = argc;
    arg_values = argv;
}

void ferro_args(ferro_string **ptr, size_t *len, size_t *cap) {
    size_t n = arg_count > 1 ? (size_t)arg_count - 1 : 0;
    ferro_string *args = n > 0 ? ferro_alloc(n * sizeof(ferro_string)) : NULL;
    for (size_t i = 0; i < n; i++) {
        const char *a = arg_values[i + 1];
        args[i] = utf8_lossy(ferro_string_from(a, strlen(a)));
    }
    *ptr = args;
    *len = *cap = n;
}

void ferro_exit(int64_t code, const char *loc) {
    if (code < 0 || code > 255) {
        char msg[96];
        snprintf(msg, sizeof msg, "exit code %" PRId64 " is out of range 0..=255", code);
        ferro_panic(msg, loc);
    }
#if FERRO_SCHED
    /* The first to end the program wins; other goroutines stop. */
    ferro_sched_panic_claim();
#endif
    fflush(stdout);
    fflush(stderr);
    _Exit((int)code);
}
