#define FERRO_SCHED 1
#include "ferro_rt.h"

/* sleep_ms, after_ms and now_ms. */

static ferro_chan *order;

static void sleeper(void *arg, void *result) {
    (void)result;
    int64_t ms = *(int64_t *)arg;
    ferro_sleep_ms(ms);
    ferro_chan_send(order, &ms, "tx.send(..)", "timers.c:12:5");
    ferro_chan_release_sender(order);
}

static void ferro_main(void) {
    /* Each wakes after its own time, so they arrive shortest first. */
    order = ferro_chan_new(0, sizeof(int64_t), NULL, "timers.c:18:13");
    int64_t times[3] = {60, 20, 40};
    for (int i = 0; i < 3; i++) {
        int64_t *arg = ferro_alloc(sizeof *arg);
        *arg = times[i];
        ferro_chan_clone_sender(order);
        ferro_task_release(ferro_go(sleeper, arg, 0, NULL, "timers.c:24:28"));
    }
    ferro_chan_release_sender(order);
    int64_t ms;
    while (ferro_chan_recv(order, &ms, "rx.recv()", "timers.c:28:12")) printf("woke after %lld ms\n", (long long)ms);
    ferro_chan_release_receiver(order);

    /* Sleeping takes at least that long. */
    int64_t start = ferro_now_ms();
    ferro_sleep_ms(30);
    int64_t took = ferro_now_ms() - start;
    printf("slept long enough: %s\n", took >= 30 ? "yes" : "no");
    ferro_sleep_ms(0);
    ferro_sleep_ms(-5);
    printf("now_ms goes forward: %s\n", ferro_now_ms() >= start + 30 ? "yes" : "no");

    /* after_ms: not ready at once, ready after its time, then closed. The
     * clock starts before the timer, so time spent below counts. */
    start = ferro_now_ms();
    ferro_chan *t = ferro_after_ms(30);
    ferro_unit u;
    ferro_select_arm arm = {t, &u, false};
    printf("ready at once: %s\n", ferro_select(&arm, 1, true, "select", "timers.c:44:35") == 0 ? "yes" : "no");
    ferro_chan *never = ferro_chan_new(0, sizeof(ferro_unit), NULL, "timers.c:45:25");
    ferro_unit nu;
    ferro_select_arm arms[2] = {{never, &nu, false}, {t, &u, false}};
    int i = ferro_select(arms, 2, false, "select", "timers.c:49:13");
    printf("timeout arm %d after enough time: %s\n", i, ferro_now_ms() - start >= 30 ? "yes" : "no");
    printf("then: %s\n", ferro_chan_recv(t, &u, "t.recv()", "timers.c:51:26") ? "value" : "closed");
    ferro_chan_release_receiver(t);
    ferro_chan_release_sender(never);
    ferro_chan_release_receiver(never);

    /* after_ms(0) is ready at once; a dropped one still fires harmlessly. */
    t = ferro_after_ms(0);
    printf("after_ms(0): %s\n", ferro_chan_recv(t, &u, "t.recv()", "timers.c:58:33") ? "value" : "closed");
    ferro_chan_release_receiver(t);
    ferro_chan_release_receiver(ferro_after_ms(10));
    ferro_sleep_ms(20);
    printf("done\n");
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// woke after 20 ms
// woke after 40 ms
// woke after 60 ms
// slept long enough: yes
// now_ms goes forward: yes
// ready at once: no
// timeout arm 1 after enough time: yes
// then: closed
// after_ms(0): value
// done
