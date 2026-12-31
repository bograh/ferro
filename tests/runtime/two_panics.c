#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Two goroutines panic at the same moment: only one message is printed.
 * Closing the channel wakes both at once. */

static ferro_chan *start;

static void panics(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t v;
    ferro_chan_recv(start, &v, "rx.recv()", "two_panics.c:13:5");
    ferro_panic("boom", "two_panics.c:14:5");
}

static void ferro_main(void) {
    start = ferro_chan_new(0, sizeof(int64_t), NULL, "two_panics.c:18:13");
    for (int i = 0; i < 2; i++) {
        ferro_chan_clone_receiver(start);
        ferro_task_release(ferro_go(panics, NULL, 0, NULL, "two_panics.c:21:28"));
    }
    ferro_chan_release_receiver(start);
    ferro_sleep_ms(20);
    ferro_chan_release_sender(start);
    ferro_sleep_ms(10000);
    printf("not reached\n");
}

int main(void) { return ferro_sched_main(ferro_main); }

// env: FERRO_THREADS=4
// expect:
// expect-exit: 101
// expect-stderr: panic in goroutine * at two_panics.c:14:5: boom
// stderr: exact
