#define FERRO_SCHED 1
#include "ferro_rt.h"

/* The atomic operations that `Rc` counts will use, and the flag that says
 * whether threads have started. Every compiler takes its own path here:
 * tcc's is assembly. */

enum { WORKERS = 8, EACH = 100000 };

static uint64_t count;

static void add(void *arg, void *result) {
    (void)arg;
    (void)result;
    for (int i = 0; i < EACH; i++) ferro_atomic_add_relaxed(&count, 1);
    for (int i = 0; i < EACH / 2; i++) ferro_atomic_sub_release(&count, 1);
}

static void ferro_main(void) {
    printf("threads started before go: %s\n", ferro_threads_started() ? "yes" : "no");
    uint64_t x = 5;
    uint64_t before = ferro_atomic_add_relaxed(&x, 3);
    printf("add returns %llu, now %llu\n", (unsigned long long)before,
           (unsigned long long)ferro_atomic_load_acquire(&x));
    before = ferro_atomic_sub_release(&x, 7);
    printf("sub returns %llu, now %llu\n", (unsigned long long)before,
           (unsigned long long)ferro_atomic_load_relaxed(&x));
    ferro_atomic_fence_acquire();
    bool swapped = ferro_atomic_cas_acquire(&x, 2, 0);
    printf("cas from 2: %s, now %llu\n", swapped ? "swapped" : "kept", (unsigned long long)x);
    swapped = ferro_atomic_cas_acquire(&x, 1, 0);
    printf("cas from 1: %s, now %llu\n", swapped ? "swapped" : "kept", (unsigned long long)x);
    printf("exchange returns %llu\n", (unsigned long long)ferro_atomic_exchange_acquire(&x, 9));
    ferro_atomic_store_release(&x, 4);
    printf("stored %llu\n", (unsigned long long)ferro_atomic_load_acquire(&x));

    ferro_task *t[WORKERS];
    for (int i = 0; i < WORKERS; i++) t[i] = ferro_go(add, NULL, 0, NULL, "atomics.c:36:46");
    printf("threads started after go: %s\n", ferro_threads_started() ? "yes" : "no");
    for (int i = 0; i < WORKERS; i++) ferro_task_join(t[i], NULL, "t.join()", "atomics.c:38:39");
    printf("count %llu\n", (unsigned long long)ferro_atomic_load_acquire(&count));
    printf("main is goroutine %lld\n", (long long)ferro_goroutine_id());
}

int main(void) {
    printf("outside the scheduler: %lld\n", (long long)ferro_goroutine_id());
    return ferro_sched_main(ferro_main);
}

// expect:
// outside the scheduler: -1
// threads started before go: no
// add returns 5, now 8
// sub returns 8, now 1
// cas from 2: kept, now 1
// cas from 1: swapped, now 0
// exchange returns 0
// stored 4
// threads started after go: yes
// count 400000
// main is goroutine 0
