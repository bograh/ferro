#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Each way to wait, all at once, and nothing that can wake them. */

static ferro_chan *c1, *c2, *c3;
static ferro_mutex m;

static void sends(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t v = 1;
    ferro_chan_send(c1, &v, "tx.send(..)", "deadlock_kinds.c:13:5");
}

static void locks(void *arg, void *result) {
    (void)arg;
    (void)result;
    ferro_mutex_lock(&m, "m.lock(..)", "deadlock_kinds.c:19:5");
}

static void selects(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t a, b;
    ferro_select_arm arms[2] = {{c2, &a, false}, {c3, &b, false}};
    ferro_select(arms, 2, false, "select", "deadlock_kinds.c:27:5");
}

static void receives(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t v;
    ferro_chan_recv(c2, &v, "rx.recv()", "deadlock_kinds.c:34:5");
}

static void ferro_main(void) {
    c1 = ferro_chan_new(0, sizeof(int64_t), NULL, "deadlock_kinds.c:38:10");
    c2 = ferro_chan_new(0, sizeof(int64_t), NULL, "deadlock_kinds.c:39:10");
    c3 = ferro_chan_new(0, sizeof(int64_t), NULL, "deadlock_kinds.c:40:10");
    ferro_mutex_init(&m);
    ferro_mutex_lock(&m, "m.lock(..)", "deadlock_kinds.c:42:5");
    ferro_task *t = ferro_go(sends, NULL, 0, NULL, "deadlock_kinds.c:43:21");
    ferro_task_release(ferro_go(locks, NULL, 0, NULL, "deadlock_kinds.c:44:24"));
    ferro_task_release(ferro_go(selects, NULL, 0, NULL, "deadlock_kinds.c:45:24"));
    ferro_task_release(ferro_go(receives, NULL, 0, NULL, "deadlock_kinds.c:46:24"));
    ferro_task_join(t, NULL, "t.join()", "deadlock_kinds.c:47:5");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// expect-exit: 101
// expect-stderr: deadlock: every goroutine is waiting
// expect-stderr:   goroutine 0 (main)  t.join()    at deadlock_kinds.c:47:5
// expect-stderr:   goroutine 1         tx.send(..) at deadlock_kinds.c:13:5
// expect-stderr:   goroutine 2         m.lock(..)  at deadlock_kinds.c:19:5
// expect-stderr:   goroutine 3         select      at deadlock_kinds.c:27:5
// expect-stderr:   goroutine 4         rx.recv()   at deadlock_kinds.c:34:5
// stderr: exact
