#define FERRO_SCHED 1
#include "ferro_rt.h"

/* A panic in a goroutine ends the program, names the goroutine, and comes
 * after what was printed. */

static void fine(void *arg, void *result) {
    (void)arg;
    (void)result;
}

static void out_of_bounds(void *arg, void *result) {
    (void)arg;
    (void)result;
    printf("goroutine 3 runs\n");
    ferro_index_panic(3, 5, "panic_goroutine.c:16:5");
}

static void ferro_main(void) {
    printf("main runs\n");
    ferro_task_join(ferro_go(fine, NULL, 0, NULL, "panic_goroutine.c:21:21"), NULL, "t.join()",
                    "panic_goroutine.c:21:5");
    ferro_task_join(ferro_go(fine, NULL, 0, NULL, "panic_goroutine.c:23:21"), NULL, "t.join()",
                    "panic_goroutine.c:23:5");
    ferro_task_join(ferro_go(out_of_bounds, NULL, 0, NULL, "panic_goroutine.c:25:21"), NULL,
                    "t.join()", "panic_goroutine.c:25:5");
    printf("not reached\n");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// main runs
// goroutine 3 runs
// expect-exit: 101
// expect-stderr: panic in goroutine 3 at panic_goroutine.c:16:5: index out of bounds: the len is 3 but the index is 5
// stderr: exact
