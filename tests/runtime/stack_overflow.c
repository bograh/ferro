#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Recursing too deep in a goroutine panics instead of crashing. Depths
 * that fit in 8 MiB work. */

/* Not inlined, so that its frame is what it says. ThreadSanitizer
 * fails on recursion much deeper than this. */
#if defined(__GNUC__) && !defined(__TINYC__)
__attribute__((noinline))
#endif
static int64_t down(int64_t n) {
    FERRO_STACK_CHECK("stack_overflow.c:8:5");
    /* Every part is written, so the compiler keeps all of it. */
    volatile char frame[512];
    for (int i = 0; i < (int)sizeof frame; i += 64) frame[i] = (char)n;
    if (n == 0) return frame[0];
    return down(n - 1) + frame[0] - (char)n;
}

static void deep(void *arg, void *result) {
    (void)arg;
    *(int64_t *)result = down(5000);
}

static void too_deep(void *arg, void *result) {
    (void)arg;
    *(int64_t *)result = down(INT64_MAX);
}

static void ferro_main(void) {
    int64_t r;
    ferro_task_join(ferro_go(deep, NULL, sizeof r, NULL, "stack_overflow.c:27:21"), &r, "t.join()",
                    "stack_overflow.c:27:5");
    printf("5000 deep: %lld\n", (long long)r);
    ferro_task_join(ferro_go(too_deep, NULL, sizeof r, NULL, "stack_overflow.c:30:21"), &r,
                    "t.join()", "stack_overflow.c:30:5");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// 5000 deep: 0
// expect-exit: 101
// expect-stderr: panic in goroutine 2 at stack_overflow.c:8:5: stack overflow
// stderr: exact
