#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Tasks: results that are joined, and results nobody joins. */

typedef struct big {
    int64_t v[8];
} big;

/* Changed by whichever goroutine drops a result. */
static uint64_t dropped;

static void drop_big(void *result) {
    ferro_atomic_add_relaxed(&dropped, (uint64_t)((big *)result)->v[7]);
}

static void square(void *arg, void *result) {
    int64_t n = *(int64_t *)arg;
    *(int64_t *)result = n * n;
}

static void make_big(void *arg, void *result) {
    int64_t n = *(int64_t *)arg;
    big *b = result;
    for (int i = 0; i < 8; i++) b->v[i] = n + i;
}

static void slow(void *arg, void *result) {
    (void)arg;
    ferro_sleep_ms(20);
    *(int64_t *)result = 6 * 7;
}

static ferro_task *go_with(void (*fn)(void *, void *), int64_t n, size_t size,
                           void (*drop)(void *)) {
    int64_t *arg = ferro_alloc(sizeof *arg);
    *arg = n;
    return ferro_go(fn, arg, size, drop, "tasks.c:37:12");
}

static void ferro_main(void) {
    ferro_task *t[10];
    for (int64_t i = 0; i < 10; i++) t[i] = go_with(square, i, sizeof(int64_t), NULL);
    int64_t sum = 0, r;
    for (int i = 0; i < 10; i++) {
        ferro_task_join(t[i], &r, "t.join()", "tasks.c:45:9");
        sum += r;
    }
    printf("sum of squares: %lld\n", (long long)sum);

    /* Joined before it ends. */
    ferro_task_join(go_with(slow, 0, sizeof(int64_t), NULL), &r, "t.join()", "tasks.c:51:5");
    printf("slow: %lld\n", (long long)r);

    /* Joined after it ended. */
    ferro_task *b = go_with(make_big, 100, sizeof(big), drop_big);
    ferro_sleep_ms(20);
    big result;
    ferro_task_join(b, &result, "t.join()", "tasks.c:58:5");
    printf("big: %lld %lld, dropped %lld\n", (long long)result.v[0], (long long)result.v[7], (long long)ferro_atomic_load_acquire(&dropped));

    /* Not joined: the result is dropped, whichever ends first. */
    ferro_task_release(go_with(make_big, 1, sizeof(big), drop_big));
    b = go_with(make_big, 2, sizeof(big), drop_big);
    ferro_sleep_ms(20);
    ferro_task_release(b);
    printf("dropped: %lld\n", (long long)ferro_atomic_load_acquire(&dropped));
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// sum of squares: 285
// slow: 42
// big: 100 107, dropped 0
// dropped: 17
