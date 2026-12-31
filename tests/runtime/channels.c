#define FERRO_SCHED 1
#include "ferro_rt.h"

/* Buffered and unbuffered channels, closing by releasing the last sender,
 * sending with no receivers, and dropping what nobody received. */

static int64_t drops;

static void count_drop(void *elem) {
    (void)elem;
    drops++;
}

static ferro_chan *ch, *done;

/* Sends 1, then says so on `done`. */
static void send_then_signal(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t v = 1;
    ferro_chan_send(ch, &v, "tx.send(..)", "channels.c:21:5");
    bool unit = true;
    ferro_chan_send(done, &unit, "done.send(..)", "channels.c:23:5");
    ferro_chan_release_sender(done);
}

static void send_three(void *arg, void *result) {
    (void)result;
    (void)arg;
    ferro_chan *c = ch;
    for (int64_t i = 0; i < 3; i++) ferro_chan_send(c, &i, "tx.send(..)", "channels.c:30:39");
    ferro_chan_release_sender(c);
}

/* Waits to send on a full channel until the last receiver is gone. */
static void send_blocked(void *arg, void *result) {
    (void)arg;
    bool *sent = result;
    int64_t v = 99;
    *sent = ferro_chan_send(ch, &v, "tx.send(..)", "channels.c:39:13");
    ferro_chan_release_sender(ch);
}

static void ferro_main(void) {
    int64_t v;

    /* Buffered: first in, first out, around the end of the ring. */
    ch = ferro_chan_new(3, sizeof v, NULL, "channels.c:47:10");
    for (int64_t round = 0; round < 3; round++) {
        for (int64_t i = 0; i < 3; i++) {
            v = round * 10 + i;
            ferro_chan_send(ch, &v, "tx.send(..)", "channels.c:51:13");
        }
        for (int i = 0; i < 2; i++) {
            ferro_chan_recv(ch, &v, "rx.recv()", "channels.c:54:13");
            printf("%lld ", (long long)v);
        }
        ferro_chan_recv(ch, &v, "rx.recv()", "channels.c:57:9");
        printf("%lld\n", (long long)v);
    }
    ferro_chan_release_sender(ch);
    printf("after close: %s\n", ferro_chan_recv(ch, &v, "rx.recv()", "channels.c:61:33") ? "value" : "closed");
    ferro_chan_release_receiver(ch);

    /* Unbuffered: a send waits for a receiver. */
    ch = ferro_chan_new(0, sizeof v, NULL, "channels.c:65:10");
    done = ferro_chan_new(1, sizeof(bool), NULL, "channels.c:66:12");
    ferro_task_release(ferro_go(send_then_signal, NULL, 0, NULL, "channels.c:67:24"));
    ferro_sleep_ms(20);
    bool unit;
    ferro_select_arm arm = {done, &unit, false};
    printf("sent before a receiver came: %s\n",
           ferro_select(&arm, 1, true, "select", "channels.c:72:12") == 0 ? "yes" : "no");
    ferro_chan_recv(ch, &v, "rx.recv()", "channels.c:73:5");
    ferro_chan_recv(done, &unit, "done.recv()", "channels.c:74:5");
    printf("received %lld, then the sender went on\n", (long long)v);
    printf("done closed: %s\n", ferro_chan_recv(done, &unit, "done.recv()", "channels.c:76:33") ? "no" : "yes");
    ferro_chan_release_receiver(done);
    ferro_chan_release_sender(ch);
    ferro_chan_release_receiver(ch);

    /* Closed only when the last of several senders is gone; what is left
     * still arrives. */
    ch = ferro_chan_new(10, sizeof v, NULL, "channels.c:83:10");
    ferro_chan_clone_sender(ch);
    ferro_chan_clone_sender(ch);
    ferro_task_release(ferro_go(send_three, NULL, 0, NULL, "channels.c:86:24"));
    ferro_task_release(ferro_go(send_three, NULL, 0, NULL, "channels.c:87:24"));
    ferro_chan_release_sender(ch);
    int64_t sum = 0, n = 0;
    while (ferro_chan_recv(ch, &v, "rx.recv()", "channels.c:90:12")) {
        sum += v;
        n++;
    }
    printf("%lld values, sum %lld, then closed\n", (long long)n, (long long)sum);
    ferro_chan_release_receiver(ch);

    /* No receivers: the send fails and the value stays with the sender. */
    ch = ferro_chan_new(1, sizeof v, NULL, "channels.c:98:10");
    ferro_chan_release_receiver(ch);
    v = 5;
    printf("send with no receivers: %s\n", ferro_chan_send(ch, &v, "tx.send(..)", "channels.c:101:44") ? "sent" : "failed");
    ferro_chan_release_sender(ch);

    /* A sender waiting on a full channel fails when the last receiver
     * goes, and the value left in the channel is dropped then. */
    ch = ferro_chan_new(1, sizeof v, count_drop, "channels.c:106:10");
    v = 7;
    ferro_chan_send(ch, &v, "tx.send(..)", "channels.c:108:5");
    ferro_chan_clone_sender(ch);
    ferro_task *t = ferro_go(send_blocked, NULL, sizeof(bool), NULL, "channels.c:110:21");
    ferro_sleep_ms(20);
    ferro_chan_release_receiver(ch);
    bool sent;
    ferro_task_join(t, &sent, "t.join()", "channels.c:114:5");
    printf("blocked send: %s, drops: %lld\n", sent ? "sent" : "failed", (long long)drops);
    ferro_chan_release_sender(ch);

    /* Values left when the last handle goes are dropped. */
    ch = ferro_chan_new(4, sizeof v, count_drop, "channels.c:119:10");
    for (int i = 0; i < 3; i++) ferro_chan_send(ch, &v, "tx.send(..)", "channels.c:120:33");
    ferro_chan_release_sender(ch);
    ferro_chan_release_receiver(ch);
    printf("drops: %lld\n", (long long)drops);

    /* Values of size 0. */
    ch = ferro_chan_new(2, 0, NULL, "channels.c:126:10");
    ferro_chan_send(ch, NULL, "tx.send(..)", "channels.c:127:5");
    printf("unit: %s\n", ferro_chan_recv(ch, NULL, "rx.recv()", "channels.c:128:26") ? "received" : "closed");
    ferro_chan_release_sender(ch);
    ferro_chan_release_receiver(ch);
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// 0 1 2
// 10 11 12
// 20 21 22
// after close: closed
// sent before a receiver came: no
// received 1, then the sender went on
// done closed: yes
// 6 values, sum 6, then closed
// send with no receivers: failed
// blocked send: failed, drops: 1
// drops: 4
// unit: received
