#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Two goroutines pass a number back and forth over unbuffered channels. */

enum { ROUNDS = 100000 };

static ferro_chan *ping, *pong;

static void player(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t v;
    while (ferro_chan_recv(ping, &v, "ping.recv()", "ping_pong.c:14:12")) {
        v++;
        ferro_chan_send(pong, &v, "pong.send(..)", "ping_pong.c:16:9");
    }
    ferro_chan_release_receiver(ping);
    ferro_chan_release_sender(pong);
}

static void ferro_main(void) {
    ping = ferro_chan_new(0, sizeof(int64_t), NULL, "ping_pong.c:23:12");
    pong = ferro_chan_new(0, sizeof(int64_t), NULL, "ping_pong.c:24:12");
    ferro_task *t = ferro_go(player, NULL, 0, NULL, "ping_pong.c:25:21");
    int64_t v = 0;
    int64_t start = ferro_now_ms();
    for (int i = 0; i < ROUNDS; i++) {
        v++;
        ferro_chan_send(ping, &v, "ping.send(..)", "ping_pong.c:30:9");
        ferro_chan_recv(pong, &v, "pong.recv()", "ping_pong.c:31:9");
    }
    int64_t ms = ferro_now_ms() - start;
    printf("%lld\n", (long long)v);
    fprintf(stderr, "round trip: %lld ns\n", (long long)(ms * 1000000 / ROUNDS));
    /* The last sender is gone: the player's recv gives "closed". */
    ferro_chan_release_sender(ping);
    ferro_task_join(t, NULL, "t.join()", "ping_pong.c:38:5");
    printf("joined\n");
    printf("%s\n", ferro_chan_recv(pong, &v, "pong.recv()", "ping_pong.c:40:20") ? "value" : "closed");
    ferro_chan_release_receiver(pong);
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// 200000
// joined
// closed
