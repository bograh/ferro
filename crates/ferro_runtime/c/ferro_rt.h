/* Ferro runtime. Arithmetic helpers implement Rust-style semantics:
 * with FERRO_CHECKED=1 (debug builds) overflow panics; with 0 (release)
 * it wraps. Division by zero always panics. */
#ifndef FERRO_RT_H
#define FERRO_RT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#ifndef FERRO_CHECKED
#define FERRO_CHECKED 1
#endif

typedef uint8_t ferro_unit;

_Noreturn void ferro_panic(const char *msg, const char *loc);
void ferro_write_str(FILE *f, const char *s, size_t len);
void ferro_write_i64(FILE *f, int64_t v);
void ferro_write_bool(FILE *f, bool v);
void ferro_write_newline(FILE *f);

static inline int64_t ferro_wrap(uint64_t v) { return (int64_t)v; }

static inline int64_t ferro_add(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b))
        ferro_panic("attempt to add with overflow", loc);
#endif
    (void)loc;
    return ferro_wrap((uint64_t)a + (uint64_t)b);
}

static inline int64_t ferro_sub(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b))
        ferro_panic("attempt to subtract with overflow", loc);
#endif
    (void)loc;
    return ferro_wrap((uint64_t)a - (uint64_t)b);
}

static inline int64_t ferro_mul(int64_t a, int64_t b, const char *loc) {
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
    return ferro_wrap((uint64_t)a * (uint64_t)b);
}

static inline int64_t ferro_div(int64_t a, int64_t b, const char *loc) {
    if (b == 0) ferro_panic("attempt to divide by zero", loc);
    if (a == INT64_MIN && b == -1) {
#if FERRO_CHECKED
        ferro_panic("attempt to divide with overflow", loc);
#endif
        return INT64_MIN;
    }
    return a / b;
}

static inline int64_t ferro_rem(int64_t a, int64_t b, const char *loc) {
    if (b == 0) ferro_panic("attempt to calculate the remainder with a divisor of zero", loc);
    if (a == INT64_MIN && b == -1) {
#if FERRO_CHECKED
        ferro_panic("attempt to calculate the remainder with overflow", loc);
#endif
        return 0;
    }
    return a % b;
}

static inline int64_t ferro_neg(int64_t a, const char *loc) {
    if (a == INT64_MIN) {
#if FERRO_CHECKED
        ferro_panic("attempt to negate with overflow", loc);
#endif
        return INT64_MIN;
    }
    (void)loc;
    return -a;
}

static inline int64_t ferro_shl(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if (b < 0 || b >= 64) ferro_panic("attempt to shift left with overflow", loc);
#endif
    (void)loc;
    return ferro_wrap((uint64_t)a << (b & 63));
}

static inline int64_t ferro_shr(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if (b < 0 || b >= 64) ferro_panic("attempt to shift right with overflow", loc);
#endif
    (void)loc;
    /* Arithmetic shift written portably: right-shifting a negative signed
     * value is implementation-defined in C. */
    uint64_t s = (uint64_t)(b & 63);
    return a < 0 ? ~(int64_t)(~(uint64_t)a >> s) : (int64_t)((uint64_t)a >> s);
}

#endif
