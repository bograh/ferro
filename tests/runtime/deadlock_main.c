#define FERRO_SCHED 1
#include "ferro_rt.h"

/* `main` waits for a value that nobody can send: main holds the only
 * sender. */

static void ferro_main(void) {
    printf("waiting\n");
    ferro_chan *c = ferro_chan_new(0, sizeof(int64_t), NULL, "deadlock_main.c:9:21");
    int64_t v;
    ferro_chan_recv(c, &v, "rx.recv()", "deadlock_main.c:11:5");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// waiting
// expect-exit: 101
// expect-stderr: deadlock: every goroutine is waiting
// expect-stderr:   goroutine 0 (main)  rx.recv() at deadlock_main.c:11:5
// stderr: exact
