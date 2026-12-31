#define FERRO_SCHED 1
#define _DEFAULT_SOURCE /* for usleep */
#include "ferro_rt.h"

#include <pthread.h>
#include <unistd.h>

/* No deadlock while a goroutine sleeps, or while `main` waits for input:
 * either may still wake the others. The input comes from a thread of the
 * test's own, outside the scheduler, 50 ms after the goroutine has slept
 * and waits on a channel. Once both have happened and every goroutine
 * waits on a channel, it is a deadlock. */

static ferro_chan *c;
static int input[2], go_ahead[2];

static void *write_later(void *arg) {
    (void)arg;
    char byte;
    if (read(go_ahead[0], &byte, 1) != 1) return NULL;
    usleep(50 * 1000);
    if (write(input[1], "hello\n", 6) != 6) return NULL;
    close(input[1]);
    return NULL;
}

static void sleeps(void *arg, void *result) {
    (void)arg;
    (void)result;
    ferro_sleep_ms(50);
    printf("slept\n");
    if (write(go_ahead[1], "x", 1) != 1) return;
    int64_t v;
    ferro_chan_recv(c, &v, "rx.recv()", "deadlock_after_sleep.c:29:5");
}

static void ferro_main(void) {
    c = ferro_chan_new(0, sizeof(int64_t), NULL, "deadlock_after_sleep.c:33:9");
    ferro_task_release(ferro_go(sleeps, NULL, 0, NULL, "deadlock_after_sleep.c:34:24"));
    ferro_string line;
    if (ferro_read_line(&line)) {
        printf("read %.*s\n", (int)line.len, line.ptr);
        ferro_string_drop(&line);
    }
    int64_t v;
    ferro_chan_recv(c, &v, "rx.recv()", "deadlock_after_sleep.c:41:5");
}

int main(void) {
    pthread_t t;
    if (pipe(input) != 0 || pipe(go_ahead) != 0 || dup2(input[0], 0) != 0) return 1;
    pthread_create(&t, NULL, write_later, NULL);
    return ferro_sched_main(ferro_main);
}

// expect:
// slept
// read hello
// expect-exit: 101
// expect-stderr: deadlock: every goroutine is waiting
// expect-stderr:   goroutine 0 (main)  rx.recv() at deadlock_after_sleep.c:41:5
// expect-stderr:   goroutine 1         rx.recv() at deadlock_after_sleep.c:29:5
// stderr: exact
