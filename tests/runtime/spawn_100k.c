#define FERRO_SCHED 1
#include "ferro_rt.h"

#include <stdlib.h>
#include <sys/resource.h>

/* 100,000 goroutines, each sending one value, all alive at once: main
 * starts them all before it receives. With FERRO_TEST_LIMITS set (in the
 * release pass), this must take less than a second and a gigabyte. */

enum { N = 100000 };

static ferro_chan *ch;

static void send_one(void *arg, void *result) {
    (void)result;
    int64_t v = *(int64_t *)arg;
    ferro_chan_send(ch, &v, "tx.send(..)", "spawn_100k.c:18:5");
    ferro_chan_release_sender(ch);
}

static void ferro_main(void) {
    int64_t start = ferro_now_ms();
    ch = ferro_chan_new(0, sizeof(int64_t), NULL, "spawn_100k.c:24:10");
    for (int64_t i = 0; i < N; i++) {
        int64_t *arg = ferro_alloc(sizeof *arg);
        *arg = i;
        ferro_chan_clone_sender(ch);
        ferro_task_release(ferro_go(send_one, arg, 0, NULL, "spawn_100k.c:29:28"));
    }
    ferro_chan_release_sender(ch);
    int64_t v, sum = 0, count = 0;
    while (ferro_chan_recv(ch, &v, "rx.recv()", "spawn_100k.c:33:12")) {
        sum += v;
        count++;
    }
    ferro_chan_release_receiver(ch);
    int64_t ms = ferro_now_ms() - start;
    struct rusage ru;
    getrusage(RUSAGE_SELF, &ru);
    long mib = ru.ru_maxrss / 1024;
    printf("count %lld sum %lld\n", (long long)count, (long long)sum);
    fprintf(stderr, "spawn 100k: %lld ms, max RSS %ld MiB\n", (long long)ms, mib);
    if (getenv("FERRO_TEST_LIMITS") != NULL) {
        if (ms >= 1000) printf("too slow: %lld ms\n", (long long)ms);
        if (mib >= 1024) printf("too much memory: %ld MiB\n", mib);
    }
}

int main(void) { return ferro_sched_main(ferro_main); }

// alone
// expect:
// count 100000 sum 4999950000
