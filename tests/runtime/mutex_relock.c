#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Locking a mutex that the same goroutine holds panics. */

static ferro_mutex m;

static void relock(void *arg, void *result) {
    (void)arg;
    (void)result;
    ferro_mutex_lock(&m, "m.lock(..)", "mutex_relock.c:11:5");
    ferro_mutex_lock(&m, "m.lock(..)", "mutex_relock.c:12:5");
}

static void ferro_main(void) {
    printf("before\n");
    ferro_task_join(ferro_go(relock, NULL, 0, NULL, "mutex_relock.c:17:21"), NULL, "t.join()",
                    "mutex_relock.c:17:5");
    printf("not reached\n");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// before
// expect-exit: 101
// expect-stderr: panic in goroutine 1 at mutex_relock.c:12:5: mutex already locked by this goroutine
// stderr: exact
