#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Many senders and many receivers on one channel, buffered and not. Each
 * value arrives once, and values from one sender arrive in order. */

enum { PRODUCERS = 4, CONSUMERS = 4, EACH = 20000 };

static ferro_chan *ch, *results;

static void produce(void *arg, void *result) {
    (void)result;
    int64_t id = *(int64_t *)arg;
    for (int64_t i = 0; i < EACH; i++) {
        int64_t v = id * EACH + i;
        ferro_chan_send(ch, &v, "tx.send(..)", "mpmc.c:16:9");
    }
    ferro_chan_release_sender(ch);
}

static void consume(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t last[PRODUCERS];
    for (int i = 0; i < PRODUCERS; i++) last[i] = -1;
    int64_t v, sum = 0, bad = 0;
    while (ferro_chan_recv(ch, &v, "rx.recv()", "mpmc.c:27:12")) {
        int64_t p = v / EACH, i = v % EACH;
        if (i <= last[p]) bad++;
        last[p] = i;
        sum += v;
    }
    ferro_chan_release_receiver(ch);
    int64_t out[2] = {sum, bad};
    ferro_chan_send(results, out, "results.send(..)", "mpmc.c:35:5");
    ferro_chan_release_sender(results);
}

static void run(int64_t cap) {
    ch = ferro_chan_new(cap, sizeof(int64_t), NULL, "mpmc.c:40:10");
    results = ferro_chan_new(0, 2 * sizeof(int64_t), NULL, "mpmc.c:41:15");
    for (int64_t i = 0; i < CONSUMERS; i++) {
        ferro_chan_clone_receiver(ch);
        ferro_chan_clone_sender(results);
        ferro_task_release(ferro_go(consume, NULL, 0, NULL, "mpmc.c:45:28"));
    }
    for (int64_t i = 0; i < PRODUCERS; i++) {
        int64_t *arg = ferro_alloc(sizeof *arg);
        *arg = i;
        ferro_chan_clone_sender(ch);
        ferro_task_release(ferro_go(produce, arg, 0, NULL, "mpmc.c:51:28"));
    }
    ferro_chan_release_sender(ch);
    ferro_chan_release_receiver(ch);
    ferro_chan_release_sender(results);
    int64_t out[2], sum = 0, bad = 0;
    while (ferro_chan_recv(results, out, "results.recv()", "mpmc.c:57:12")) {
        sum += out[0];
        bad += out[1];
    }
    ferro_chan_release_receiver(results);
    int64_t n = PRODUCERS * EACH;
    printf("capacity %lld: sum %s, out of order %lld\n", (long long)cap,
           sum == n * (n - 1) / 2 ? "right" : "wrong", (long long)bad);
}

static void ferro_main(void) {
    run(0);
    run(1);
    run(64);
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// capacity 0: sum right, out of order 0
// capacity 1: sum right, out of order 0
// capacity 64: sum right, out of order 0
