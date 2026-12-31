#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Goroutines that take turns with a mutex: one that waits lets others
 * run, and the count comes out right. */

enum { WORKERS = 8, EACH = 20000 };

static ferro_mutex m;
static int64_t counter; /* only changed with `m` held */

static void add(void *arg, void *result) {
    (void)arg;
    (void)result;
    for (int i = 0; i < EACH; i++) {
        ferro_mutex_lock(&m, "m.lock(..)", "mutex.c:16:9");
        counter++;
        ferro_mutex_unlock(&m);
    }
}

/* Holds the mutex while it sleeps, so the others wait for it. */
static void hold(void *arg, void *result) {
    (void)arg;
    (void)result;
    ferro_mutex_lock(&m, "m.lock(..)", "mutex.c:26:5");
    ferro_sleep_ms(20);
    counter += 1000;
    ferro_mutex_unlock(&m);
}

static void ferro_main(void) {
    ferro_mutex_init(&m);
    ferro_task *tasks[WORKERS + 1];
    tasks[0] = ferro_go(hold, NULL, 0, NULL, "mutex.c:35:16");
    ferro_sleep_ms(5);
    for (int i = 1; i <= WORKERS; i++) tasks[i] = ferro_go(add, NULL, 0, NULL, "mutex.c:37:51");
    for (int i = 0; i <= WORKERS; i++) ferro_task_join(tasks[i], NULL, "t.join()", "mutex.c:38:40");
    printf("%lld\n", (long long)counter);
    /* Locked and unlocked again by the same goroutine. */
    ferro_mutex_lock(&m, "m.lock(..)", "mutex.c:41:5");
    ferro_mutex_unlock(&m);
    ferro_mutex_lock(&m, "m.lock(..)", "mutex.c:43:5");
    ferro_mutex_unlock(&m);
    printf("relocked after unlock\n");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// 161000
// relocked after unlock
