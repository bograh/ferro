#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Pairs of goroutines pass a number back and forth, each pair on one
 * worker, until a third goroutine, after a sleep, tells them to stop.
 * Each woken goroutine runs next on its worker; the stopper, main and the
 * timer must still get a turn. */

enum { PAIRS = 4 };

static uint64_t stop;

typedef struct {
    ferro_chan *a, *b;
} pair;

static void pinger(void *arg, void *result) {
    (void)result;
    pair *p = arg;
    int64_t v = 0;
    while (ferro_atomic_load_acquire(&stop) == 0) {
        ferro_chan_send(p->a, &v, "a.send(..)", "ping_pong_fair_pairs.c:22:9");
        ferro_chan_recv(p->b, &v, "b.recv()", "ping_pong_fair_pairs.c:23:9");
    }
    ferro_chan_release_sender(p->a);
    ferro_chan_release_receiver(p->b);
}

static void echo(void *arg, void *result) {
    (void)result;
    pair *p = arg;
    int64_t v;
    while (ferro_chan_recv(p->a, &v, "a.recv()", "ping_pong_fair_pairs.c:33:12")) {
        v++;
        ferro_chan_send(p->b, &v, "b.send(..)", "ping_pong_fair_pairs.c:35:9");
    }
    ferro_chan_release_receiver(p->a);
    ferro_chan_release_sender(p->b);
}

static void stopper(void *arg, void *result) {
    (void)arg;
    (void)result;
    ferro_sleep_ms(20);
    ferro_atomic_store_release(&stop, 1);
}

static void ferro_main(void) {
    ferro_task *tasks[2 * PAIRS + 1];
    for (int i = 0; i < PAIRS; i++) {
        pair *p = ferro_alloc(sizeof *p), *q = ferro_alloc(sizeof *q);
        p->a = ferro_chan_new(0, sizeof(int64_t), NULL, "ping_pong_fair_pairs.c:53:22");
        p->b = ferro_chan_new(0, sizeof(int64_t), NULL, "ping_pong_fair_pairs.c:54:22");
        /* main hands its ends over: a's sender and b's receiver to the
         * pinger, the other two to the echo. Each gets its own copy of
         * the pointers, which it frees. */
        *q = *p;
        tasks[2 * i] = ferro_go(pinger, p, 0, NULL, "ping_pong_fair_pairs.c:57:24");
        tasks[2 * i + 1] = ferro_go(echo, q, 0, NULL, "ping_pong_fair_pairs.c:58:28");
    }
    ferro_unit unit;
    ferro_chan *t = ferro_after_ms(10);
    ferro_chan_recv(t, &unit, "t.recv()", "ping_pong_fair_pairs.c:62:5");
    ferro_chan_release_receiver(t);
    printf("timer fired\n");
    tasks[2 * PAIRS] = ferro_go(stopper, NULL, 0, NULL, "ping_pong_fair_pairs.c:65:24");
    for (int i = 0; i < 2 * PAIRS + 1; i++) {
        ferro_task_join(tasks[i], NULL, "t.join()", "ping_pong_fair_pairs.c:67:9");
    }
    printf("stopped\n");
}

int main(void) { return ferro_sched_main(ferro_main); }

// env: FERRO_THREADS=4
// expect:
// timer fired
// stopped
