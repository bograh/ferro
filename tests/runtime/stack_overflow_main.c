#define FERRO_SCHED 1
#include "ferro_rt.h"

/* The same in `main`, with the check for large frames. */

/* Not inlined, so that its frame is what it says. ThreadSanitizer
 * fails on recursion much deeper than this. */
#if defined(__GNUC__) && !defined(__TINYC__)
__attribute__((noinline))
#endif
static int64_t down(int64_t n) {
    FERRO_STACK_CHECK_FRAME(16384, "stack_overflow_main.c:7:5");
    /* Every part is written, so the compiler keeps all of it. */
    volatile char frame[16384];
    for (int i = 0; i < (int)sizeof frame; i += 64) frame[i] = (char)n;
    return down(n + 1) + frame[0];
}

static void ferro_main(void) {
    printf("before\n");
    down(0);
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// before
// expect-exit: 101
// expect-stderr: panic in goroutine 0 at stack_overflow_main.c:7:5: stack overflow
// stderr: exact
