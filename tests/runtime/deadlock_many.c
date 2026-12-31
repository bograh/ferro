#define FERRO_SCHED 1
#include "ferro_rt.h"

/* More goroutines wait than the report lists. */

static ferro_chan *c;

static void receives(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t v;
    ferro_chan_recv(c, &v, "rx.recv()", "deadlock_many.c:12:5");
}

static void ferro_main(void) {
    c = ferro_chan_new(0, sizeof(int64_t), NULL, "deadlock_many.c:16:9");
    for (int i = 0; i < 30; i++) ferro_task_release(ferro_go(receives, NULL, 0, NULL, "deadlock_many.c:17:53"));
    ferro_task_join(ferro_go(receives, NULL, 0, NULL, "deadlock_many.c:18:21"), NULL, "t.join()",
                    "deadlock_many.c:18:5");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// expect-exit: 101
// expect-stderr: deadlock: every goroutine is waiting
// expect-stderr:   goroutine 0 (main)  t.join()  at deadlock_many.c:18:5
// expect-stderr:   goroutine 1         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 2         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 3         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 4         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 5         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 6         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 7         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 8         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 9         rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 10        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 11        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 12        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 13        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 14        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 15        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 16        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 17        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 18        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   goroutine 19        rx.recv() at deadlock_many.c:12:5
// expect-stderr:   and 12 more
// stderr: exact
