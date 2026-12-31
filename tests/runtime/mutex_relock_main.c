#define FERRO_SCHED 1
#include "ferro_rt.h"

/* The same in `main`, which is goroutine 0. */

static void ferro_main(void) {
    ferro_mutex m;
    ferro_mutex_init(&m);
    ferro_mutex_lock(&m, "m.lock(..)", "mutex_relock_main.c:9:5");
    ferro_mutex_lock(&m, "m.lock(..)", "mutex_relock_main.c:10:5");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// expect-exit: 101
// expect-stderr: panic in goroutine 0 at mutex_relock_main.c:10:5: mutex already locked by this goroutine
// stderr: exact
