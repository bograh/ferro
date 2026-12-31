/* Ferro runtime. Arithmetic helpers implement Rust-style semantics:
 * with FERRO_CHECKED=1 (debug builds) overflow panics; with 0 (release)
 * it wraps. Division by zero always panics.
 *
 * Helpers are named ferro_<op>_<type>, e.g. ferro_add_u8. Shift amounts are
 * passed as int64_t (the generated code converts any integer type). */
#ifndef FERRO_RT_H
#define FERRO_RT_H

#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifndef FERRO_CHECKED
#define FERRO_CHECKED 1
#endif

/* Programs that use goroutines are built with FERRO_SCHED=1, and get the
 * scheduler. */
#if FERRO_SCHED
#include "ferro_sched.h"
#endif

typedef uint8_t ferro_unit;

/* Prints the panic message and exits with status 101. It skips atexit
 * handlers (_Exit), so leak checkers don't report the values a panic
 * abandons. */
_Noreturn void ferro_panic(const char *msg, const char *loc);
/* Marks the functions that write such a message. They stay out of the
 * functions that panic, which may be small and called often. */
#if defined(__GNUC__) && !defined(__TINYC__)
#define FERRO_COLD __attribute__((cold, noinline))
#else
#define FERRO_COLD
#endif
/* Marks the functions that must not be inlined: with goroutines, those
 * whose stack check measures a large frame (ferro_sched.h). */
#if defined(__GNUC__) && !defined(__TINYC__)
#define FERRO_NOINLINE __attribute__((noinline))
#else
#define FERRO_NOINLINE
#endif
/* Memory for boxes. ferro_alloc panics when memory runs out. */
void *ferro_alloc(size_t size);
void ferro_free(void *p);

/* ----- Rc ---------------------------------------------------------------------
 * A handle points at the shared value itself. The number of handles is in
 * a header just before the value, in the same allocation; its size keeps
 * the alignment that malloc gives. It can't overflow, since every handle
 * takes up memory.
 *
 * The count is read and written only by the four functions below, in the
 * runtime and in generated C. In a program without goroutines they are
 * plain code. In one with goroutines (FERRO_SCHED), they are atomic once
 * the first goroutine starts, since two threads may then clone or drop
 * handles to one value, with these orderings:
 *   ferro_rc_inc          atomic add, relaxed
 *   ferro_rc_dec_is_last  atomic subtract, release; the last one also
 *                         takes an acquire fence before the value is dropped
 *   ferro_rc_take_unique  compare and swap from 1 to 0, acquire
 *   ferro_rc_load         atomic load, acquire
 * Before that, the program has one thread, and they are plain code too.
 * `ferro_threads_started` is set before the first thread starts, so every
 * thread sees it set. */
enum { FERRO_RC_HEADER = 16 };

/* Memory for a value of `size` bytes, with one handle. */
void *ferro_rc_alloc(size_t size);
/* Frees the memory of `value`, which must have been moved out or dropped. */
void ferro_rc_free(void *value);
/* Where the number of handles to `value` is. Only the functions below and
 * ferro_rc_alloc, before the value is shared, use it. */
static inline uint64_t *ferro_rc_count(const void *value) {
    return (uint64_t *)(void *)((char *)value - FERRO_RC_HEADER);
}
/* A new handle to `value`: clone. */
static inline void ferro_rc_inc(const void *value) {
#if FERRO_SCHED
    if (ferro_threads_started()) {
        ferro_atomic_add_relaxed(ferro_rc_count(value), 1);
        return;
    }
#endif
    ++*ferro_rc_count(value);
}
/* Drops one handle to `value`. True if it was the last one, so the caller
 * drops the value and frees it. */
static inline bool ferro_rc_dec_is_last(const void *value) {
#if FERRO_SCHED
    if (ferro_threads_started()) {
        if (ferro_atomic_sub_release(ferro_rc_count(value), 1) != 1) return false;
        /* Every other owner's reads of the value come first. */
        ferro_atomic_fence_acquire();
        return true;
    }
#endif
    return --*ferro_rc_count(value) == 0;
}
/* The number of handles to `value`: Rc.count. */
static inline uint64_t ferro_rc_load(const void *value) {
#if FERRO_SCHED
    if (ferro_threads_started()) return ferro_atomic_load_acquire(ferro_rc_count(value));
#endif
    return *ferro_rc_count(value);
}
/* True if `value` has one handle, which the caller now owns alone: the
 * count is set to 0 and the caller moves the value out and frees it.
 * False, with nothing changed, if there are more: Rc.try_unwrap. */
static inline bool ferro_rc_take_unique(const void *value) {
    uint64_t *count = ferro_rc_count(value);
#if FERRO_SCHED
    if (ferro_threads_started()) return ferro_atomic_cas_acquire(count, 1, 0);
#endif
    if (*count != 1) return false;
    *count = 0;
    return true;
}

/* ----- strings --------------------------------------------------------------
 * A `String` owns the `cap` bytes at `ptr` (NULL when `cap` is 0, so the
 * empty string allocates nothing), of which the first `len` hold UTF-8
 * text. There is no terminating NUL. The functions that take a `const`
 * pointer only read the string. */
typedef struct ferro_string {
    char *ptr;
    size_t len;
    size_t cap;
} ferro_string;

/* The empty string. */
static inline ferro_string ferro_string_new(void) {
    ferro_string s = {NULL, 0, 0};
    return s;
}

/* A new string holding a copy of the `len` bytes at `s`. */
ferro_string ferro_string_from(const char *s, size_t len);
ferro_string ferro_string_clone(const ferro_string *s);
/* Frees the buffer. The string must not be used again. */
void ferro_string_drop(ferro_string *s);
bool ferro_string_eq(const ferro_string *a, const ferro_string *b);
/* -1, 0 or 1 if `a` comes before `b`, is equal or comes after it, byte by
 * byte. For UTF-8 that is the order of the chars. */
int ferro_string_cmp(const ferro_string *a, const ferro_string *b);
uint64_t ferro_string_hash(const ferro_string *s);
/* `a + b`: a new string; both operands are only read. */
ferro_string ferro_string_concat(const ferro_string *a, const ferro_string *b);
/* The length in bytes. */
int64_t ferro_string_len(const ferro_string *s);
/* Appends the char `c`, UTF-8 encoded. */
void ferro_string_push(ferro_string *s, uint32_t c);
/* Appends a copy of `t`, which may be `s` itself. */
void ferro_string_push_str(ferro_string *s, const ferro_string *t);
/* A copy without leading and trailing whitespace (Unicode White_Space,
 * as Rust's `char::is_whitespace`). */
ferro_string ferro_string_trim(const ferro_string *s);
/* `s.substring(lo, hi)`: a copy of bytes lo..hi. Panics at `loc` unless
 * 0 <= lo <= hi <= len and both are char boundaries. */
ferro_string ferro_string_substring(const ferro_string *s, int64_t lo, int64_t hi, const char *loc);
/* Whether byte `i` of `s` starts a char, or is its length. */
bool ferro_string_is_char_boundary(const ferro_string *s, int64_t i);
/* The byte position of the first `pat` in `s` at or after `from`, or -1.
 * `from` must be a char boundary, else it panics at `loc`. */
int64_t ferro_string_find(const ferro_string *s, const ferro_string *pat, int64_t from,
                          const char *loc);
/* The byte position of the first whitespace char of `s` at or after
 * `from`, or -1; checked as `ferro_string_find` checks `from`. */
int64_t ferro_string_find_whitespace(const ferro_string *s, int64_t from, const char *loc);
/* Copies with ASCII letters changed; other characters are kept. */
ferro_string ferro_string_to_upper(const ferro_string *s);
ferro_string ferro_string_to_lower(const ferro_string *s);
/* Parse all of `s` as Rust's `i64::from_str` and `f64::from_str` do.
 * On success they store the value in `*out` and return true; otherwise
 * they store a new string with Rust's error message in `*err`. */
bool ferro_string_parse_int(const ferro_string *s, int64_t *out, ferro_string *err);
bool ferro_string_parse_float(const ferro_string *s, double *out, ferro_string *err);
/* ----- output ---------------------------------------------------------------
 * `print`, `println`, `eprintln`, panic messages and `format` build their
 * whole text in a ferro_buf, then write it to the stream with one call, so
 * the text of one never mixes with another's. The first FERRO_BUF_ROOM
 * bytes are inside the buffer itself, which lives on the stack; longer
 * text moves to the heap. A ferro_buf can't be copied: `ptr` may point at
 * its own `room`. */
enum { FERRO_BUF_ROOM = 128 };
typedef struct ferro_buf {
    char *ptr;
    size_t len;
    size_t cap;
    char room[FERRO_BUF_ROOM];
} ferro_buf;

static inline void ferro_buf_init(ferro_buf *b) {
    b->ptr = b->room;
    b->len = 0;
    b->cap = FERRO_BUF_ROOM;
}
/* Makes room for `extra` more bytes. */
void ferro_buf_grow(ferro_buf *b, size_t extra);
/* Writes the text to `f` with one call and frees the buffer. */
void ferro_buf_print(ferro_buf *b, FILE *f);
/* The text as a new string. The buffer is given up. */
ferro_string ferro_buf_string(ferro_buf *b);
/* Writes text that is known whole, such as `println("done")`. */
void ferro_print_str(FILE *f, const char *s, size_t len);

/* Appends the `len` bytes at `s`. */
static inline void ferro_write_str(ferro_buf *b, const char *s, size_t len) {
    if (b->cap - b->len < len) ferro_buf_grow(b, len);
    if (len > 0) memcpy(b->ptr + b->len, s, len);
    b->len += len;
}
void ferro_write_i64(ferro_buf *b, int64_t v);
void ferro_write_u64(ferro_buf *b, uint64_t v);
void ferro_write_bool(ferro_buf *b, bool v);
/* Display (`{}`) or Debug (`{:?}`) of a float, matching Rust's output. */
void ferro_write_f64(ferro_buf *b, double v, bool debug);
void ferro_write_f32(ferro_buf *b, float v, bool debug);
/* Display (`x`) or Debug (`'x'`) of a char (a Unicode scalar value). */
void ferro_write_char(ferro_buf *b, uint32_t c, bool debug);
void ferro_write_newline(ferro_buf *b);
/* Display (the text) or Debug (quoted, with escapes) of a string. */
void ferro_write_string(ferro_buf *b, ferro_string s, bool debug);
/* A panic whose message is written in parts: `ferro_panic_start` starts
 * the buffer with "panic at <loc>: ", and `ferro_panic_end` ends the line,
 * writes it to stderr and exits as ferro_panic does. */
void ferro_panic_start(ferro_buf *b, const char *loc);
_Noreturn void ferro_panic_end(ferro_buf *b);

/* ----- more strings ---------------------------------------------------------- */

/* `s.chars()` and `s.split_whitespace()`: store a new buffer of chars or
 * of strings, its length and its capacity, the parts of a `Vec`. */
void ferro_string_chars(const ferro_string *s, uint32_t **ptr, size_t *len, size_t *cap);
void ferro_string_split_whitespace(const ferro_string *s, ferro_string **ptr, size_t *len,
                                   size_t *cap);

/* ----- input ----------------------------------------------------------------- */

/* `read_line()`: reads the next line of stdin into a new string in `*out`,
 * without its "\n" or "\r\n", and returns true; returns false at the end
 * of the input. Flushes stdout first. Invalid UTF-8 becomes U+FFFD. It
 * holds the lock on stdin while it reads the line. */
bool ferro_read_line(ferro_string *out);

/* ----- the process ----- */

/* Keeps the arguments of `main` for `ferro_args`. */
void ferro_set_args(int argc, char **argv);
/* `std.process.args()`: the arguments without the program's name, as a
 * `Vec[String]`. Invalid UTF-8 is replaced, as by `read_line`. */
void ferro_args(ferro_string **ptr, size_t *len, size_t *cap);
/* `std.process.exit(code)`: ends the program with `code`, which must be
 * in 0..=255, else it panics at `loc`. Flushes stdout; drops nothing. */
_Noreturn void ferro_exit(int64_t code, const char *loc);
/* `read_file(path)`: stores the whole file in a new string in `*out` and
 * returns true. Otherwise stores a new message in `*err`, the path and
 * the reason (`notes.txt: No such file or directory (os error 2)`), and
 * returns false. A file that isn't valid UTF-8 is an error. */
bool ferro_read_file(const ferro_string *path, ferro_string *out, ferro_string *err);

/* ----- vectors --------------------------------------------------------------
 * A `Vec[T]` is a generated struct `{ T *ptr; size_t len; size_t cap; }`
 * that owns the `cap` elements at `ptr` (NULL when `cap` is 0), of which
 * the first `len` hold values. The generated functions of each vector type
 * use these. */

/* Returns a buffer for `*cap` elements of `size` bytes, at least doubled,
 * holding the first `len` elements of the full buffer `ptr`, which it
 * frees. */
void *ferro_vec_grow(void *ptr, size_t len, size_t *cap, size_t size);
/* Panics for an index out of range, with Rust's messages: for indexing
 * (and `swap`), for `insert`, and for `remove`. */
_Noreturn void ferro_index_panic(size_t len, int64_t index, const char *loc);
_Noreturn void ferro_insert_panic(size_t len, int64_t index, const char *loc);
_Noreturn void ferro_remove_panic(size_t len, int64_t index, const char *loc);

/* ----- comparing and hashing ------------------------------------------------ */

/* -1, 0 or 1 if `a` is less than, equal to or greater than `b`. */
static inline int ferro_cmp_i64(int64_t a, int64_t b) { return (a > b) - (a < b); }
static inline int ferro_cmp_u64(uint64_t a, uint64_t b) { return (a > b) - (a < b); }
/* NaN is equal to itself and less than every number. */
static inline int ferro_cmp_f64(double a, double b) {
    if (a < b) return -1;
    if (a > b) return 1;
    return (b != b) - (a != a);
}

/* The hash of a number, the same in every run. Each bit of `x` changes
 * about half of the bits of the result, so the low bits alone can choose
 * a place in a table. (This is the last step of SplitMix64.) */
static inline uint64_t ferro_hash_u64(uint64_t x) {
    x += UINT64_C(0x9E3779B97F4A7C15);
    x = (x ^ (x >> 30)) * UINT64_C(0xBF58476D1CE4E5B9);
    x = (x ^ (x >> 27)) * UINT64_C(0x94D049BB133111EB);
    return x ^ (x >> 31);
}
/* The hash of the parts so far, `h`, and one more with the hash `x`. The
 * rotation keeps equal hashes from cancelling out. */
static inline uint64_t ferro_hash_add(uint64_t h, uint64_t x) {
    return ferro_hash_u64((h << 23 | h >> 41) ^ x);
}

#define FERRO_OVERFLOW(cond, msg)                                              \
    do {                                                                       \
        if (FERRO_CHECKED && (cond)) ferro_panic(msg, loc);                    \
    } while (0)

/* Arithmetic right shift of a signed value, written portably: right-shifting
 * a negative signed value is implementation-defined in C. */
static inline int64_t ferro_sar64(int64_t a, unsigned s) {
    return a < 0 ? ~(int64_t)(~(uint64_t)a >> s) : (int64_t)((uint64_t)a >> s);
}

/* ----- signed integers --------------------------------------------------
 * i8/i16/i32 compute in int64_t and check the range; i64 checks first. */

#define FERRO_SIGNED_SMALL(N, T, MIN, MAX, BITS)                               \
    static inline T ferro_add_##N(T a, T b, const char *loc) {                 \
        int64_t r = (int64_t)a + b;                                            \
        FERRO_OVERFLOW(r < MIN || r > MAX, "attempt to add with overflow");    \
        (void)loc;                                                             \
        return (T)(uint64_t)r;                                                 \
    }                                                                          \
    static inline T ferro_sub_##N(T a, T b, const char *loc) {                 \
        int64_t r = (int64_t)a - b;                                            \
        FERRO_OVERFLOW(r < MIN || r > MAX, "attempt to subtract with overflow"); \
        (void)loc;                                                             \
        return (T)(uint64_t)r;                                                 \
    }                                                                          \
    static inline T ferro_mul_##N(T a, T b, const char *loc) {                 \
        int64_t r = (int64_t)a * b;                                            \
        FERRO_OVERFLOW(r < MIN || r > MAX, "attempt to multiply with overflow"); \
        (void)loc;                                                             \
        return (T)(uint64_t)r;                                                 \
    }                                                                          \
    static inline T ferro_neg_##N(T a, const char *loc) {                      \
        FERRO_OVERFLOW(a == MIN, "attempt to negate with overflow");           \
        (void)loc;                                                             \
        return (T)(uint64_t)(-(int64_t)a);                                     \
    }                                                                          \
    FERRO_SIGNED_COMMON(N, T, MIN, BITS)

#define FERRO_SIGNED_COMMON(N, T, MIN, BITS)                                   \
    static inline T ferro_div_##N(T a, T b, const char *loc) {                 \
        if (b == 0) ferro_panic("attempt to divide by zero", loc);             \
        if (a == MIN && b == -1) {                                             \
            FERRO_OVERFLOW(1, "attempt to divide with overflow");              \
            return MIN;                                                        \
        }                                                                      \
        return (T)(a / b);                                                     \
    }                                                                          \
    static inline T ferro_rem_##N(T a, T b, const char *loc) {                 \
        if (b == 0)                                                            \
            ferro_panic("attempt to calculate the remainder with a divisor of zero", loc); \
        if (a == MIN && b == -1) {                                             \
            FERRO_OVERFLOW(1, "attempt to calculate the remainder with overflow"); \
            return 0;                                                          \
        }                                                                      \
        return (T)(a % b);                                                     \
    }                                                                          \
    static inline T ferro_shl_##N(T a, int64_t b, const char *loc) {           \
        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift left with overflow"); \
        (void)loc;                                                             \
        return (T)((uint64_t)(int64_t)a << (b & (BITS - 1)));                  \
    }                                                                          \
    static inline T ferro_shr_##N(T a, int64_t b, const char *loc) {           \
        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift right with overflow"); \
        (void)loc;                                                             \
        return (T)ferro_sar64((int64_t)a, (unsigned)(b & (BITS - 1)));         \
    }

FERRO_SIGNED_SMALL(i8, int8_t, INT8_MIN, INT8_MAX, 8)
FERRO_SIGNED_SMALL(i16, int16_t, INT16_MIN, INT16_MAX, 16)
FERRO_SIGNED_SMALL(i32, int32_t, INT32_MIN, INT32_MAX, 32)

static inline int64_t ferro_add_i64(int64_t a, int64_t b, const char *loc) {
    FERRO_OVERFLOW((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b),
                   "attempt to add with overflow");
    (void)loc;
    return (int64_t)((uint64_t)a + (uint64_t)b);
}

static inline int64_t ferro_sub_i64(int64_t a, int64_t b, const char *loc) {
    FERRO_OVERFLOW((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b),
                   "attempt to subtract with overflow");
    (void)loc;
    return (int64_t)((uint64_t)a - (uint64_t)b);
}

static inline int64_t ferro_mul_i64(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    bool overflow;
    if (a > 0) {
        overflow = b > 0 ? a > INT64_MAX / b : b < INT64_MIN / a;
    } else {
        overflow = b > 0 ? a < INT64_MIN / b : (a != 0 && b < INT64_MAX / a);
    }
    if (overflow) ferro_panic("attempt to multiply with overflow", loc);
#endif
    (void)loc;
    return (int64_t)((uint64_t)a * (uint64_t)b);
}

static inline int64_t ferro_neg_i64(int64_t a, const char *loc) {
    FERRO_OVERFLOW(a == INT64_MIN, "attempt to negate with overflow");
    (void)loc;
    return (int64_t)(0 - (uint64_t)a);
}

FERRO_SIGNED_COMMON(i64, int64_t, INT64_MIN, 64)

/* ----- unsigned integers ------------------------------------------------ */

#define FERRO_UNSIGNED(N, T, MAX, BITS)                                        \
    static inline T ferro_add_##N(T a, T b, const char *loc) {                 \
        T r = (T)(a + b);                                                      \
        FERRO_OVERFLOW(r < a, "attempt to add with overflow");                 \
        (void)loc;                                                             \
        return r;                                                              \
    }                                                                          \
    static inline T ferro_sub_##N(T a, T b, const char *loc) {                 \
        FERRO_OVERFLOW(a < b, "attempt to subtract with overflow");            \
        (void)loc;                                                             \
        return (T)(a - b);                                                     \
    }                                                                          \
    static inline T ferro_mul_##N(T a, T b, const char *loc) {                 \
        FERRO_OVERFLOW(b != 0 && a > MAX / b, "attempt to multiply with overflow"); \
        (void)loc;                                                             \
        return (T)((uint64_t)a * (uint64_t)b);                                 \
    }                                                                          \
    static inline T ferro_div_##N(T a, T b, const char *loc) {                 \
        if (b == 0) ferro_panic("attempt to divide by zero", loc);             \
        return (T)(a / b);                                                     \
    }                                                                          \
    static inline T ferro_rem_##N(T a, T b, const char *loc) {                 \
        if (b == 0)                                                            \
            ferro_panic("attempt to calculate the remainder with a divisor of zero", loc); \
        return (T)(a % b);                                                     \
    }                                                                          \
    static inline T ferro_shl_##N(T a, int64_t b, const char *loc) {           \
        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift left with overflow"); \
        (void)loc;                                                             \
        return (T)((uint64_t)a << (b & (BITS - 1)));                           \
    }                                                                          \
    static inline T ferro_shr_##N(T a, int64_t b, const char *loc) {           \
        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift right with overflow"); \
        (void)loc;                                                             \
        return (T)((uint64_t)a >> (b & (BITS - 1)));                           \
    }

FERRO_UNSIGNED(u8, uint8_t, UINT8_MAX, 8)
FERRO_UNSIGNED(u16, uint16_t, UINT16_MAX, 16)
FERRO_UNSIGNED(u32, uint32_t, UINT32_MAX, 32)
FERRO_UNSIGNED(u64, uint64_t, UINT64_MAX, 64)

/* ----- float -> integer conversions --------------------------------------
 * Like Rust's `as`: truncate toward zero, saturate at the type's bounds,
 * and map NaN to 0. */

#define FERRO_F2I(N, T, MIN, MAX)                                              \
    static inline T ferro_f2i_##N(double v) {                                  \
        if (v != v) return 0;                                                  \
        if (v <= (double)MIN) return MIN;                                      \
        if (v >= (double)MAX) return MAX;                                      \
        return (T)v;                                                           \
    }

FERRO_F2I(i8, int8_t, INT8_MIN, INT8_MAX)
FERRO_F2I(i16, int16_t, INT16_MIN, INT16_MAX)
FERRO_F2I(i32, int32_t, INT32_MIN, INT32_MAX)
FERRO_F2I(i64, int64_t, INT64_MIN, INT64_MAX)
FERRO_F2I(u8, uint8_t, 0, UINT8_MAX)
FERRO_F2I(u16, uint16_t, 0, UINT16_MAX)
FERRO_F2I(u32, uint32_t, 0, UINT32_MAX)
FERRO_F2I(u64, uint64_t, 0, UINT64_MAX)

#endif
