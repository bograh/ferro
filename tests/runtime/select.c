#define FERRO_SCHED 1
#include "ferro_rt.h"

/* `select` with and without `default`, on closed channels, with many arms,
 * its fairness, and many goroutines selecting on the same channels. */

static ferro_chan *a, *b;

static void send_later(void *arg, void *result) {
    (void)result;
    ferro_chan *c = arg == NULL ? b : a;
    ferro_sleep_ms(20);
    int64_t v = 42;
    ferro_chan_send(c, &v, "tx.send(..)", "select.c:14:5");
}

enum { ARMS = 12 };
static ferro_chan *many[ARMS];

static void send_on_10(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t v = 10;
    ferro_chan_send(many[10], &v, "tx.send(..)", "select.c:24:5");
}

enum { SENDERS = 3, SELECTORS = 4, EACH = 10000 };
static ferro_chan *chans[SENDERS], *totals;

static void sender(void *arg, void *result) {
    (void)result;
    int64_t id = *(int64_t *)arg;
    for (int64_t i = 1; i <= EACH; i++) ferro_chan_send(chans[id], &i, "tx.send(..)", "select.c:33:42");
    ferro_chan_release_sender(chans[id]);
}

/* Selects until every channel is closed; closed arms are taken out. */
static void selector(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t vals[SENDERS], sum = 0;
    ferro_select_arm arms[SENDERS];
    int n = SENDERS;
    for (int i = 0; i < n; i++) arms[i] = (ferro_select_arm){chans[i], &vals[i], false};
    while (n > 0) {
        int i = ferro_select(arms, n, false, "select", "select.c:46:17");
        if (arms[i].ok) {
            sum += *(int64_t *)arms[i].out;
        } else {
            arms[i] = arms[--n];
        }
    }
    for (int i = 0; i < SENDERS; i++) ferro_chan_release_receiver(chans[i]);
    ferro_chan_send(totals, &sum, "totals.send(..)", "select.c:54:5");
    ferro_chan_release_sender(totals);
}

static void ferro_main(void) {
    int64_t va, vb;
    a = ferro_chan_new(1, sizeof va, NULL, "select.c:60:9");
    b = ferro_chan_new(1, sizeof vb, NULL, "select.c:61:9");
    ferro_select_arm arms[2] = {{a, &va, false}, {b, &vb, false}};

    printf("nothing ready: %d\n", ferro_select(arms, 2, true, "select", "select.c:64:35"));
    ferro_task_release(ferro_go(send_later, NULL, 0, NULL, "select.c:65:24"));
    int i = ferro_select(arms, 2, false, "select", "select.c:66:13");
    printf("waited for arm %d: %lld\n", i, (long long)vb);

    /* Fairness: both arms are always ready. */
    int64_t counts[2] = {0, 0};
    int64_t v = 0;
    ferro_chan_send(a, &v, "tx.send(..)", "select.c:72:5");
    ferro_chan_send(b, &v, "tx.send(..)", "select.c:73:5");
    for (int k = 0; k < 10000; k++) {
        i = ferro_select(arms, 2, true, "select", "select.c:75:13");
        counts[i]++;
        ferro_chan_send(arms[i].chan, &v, "tx.send(..)", "select.c:77:9");
    }
    printf("fair: %s\n", counts[0] > 4500 && counts[1] > 4500 ? "yes" : "no");
    fprintf(stderr, "picks: %lld %lld\n", (long long)counts[0], (long long)counts[1]);

    /* A closed arm is ready, and gives no value. */
    ferro_chan_recv(a, &va, "rx.recv()", "select.c:83:5");
    ferro_chan_release_sender(a);
    i = ferro_select(arms, 1, false, "select", "select.c:85:9");
    printf("closed arm %d: ok %s\n", i, arms[0].ok ? "true" : "false");
    ferro_chan_release_receiver(a);
    ferro_chan_release_sender(b);
    ferro_chan_release_receiver(b);

    /* More arms than fit on the stack. */
    ferro_select_arm marms[ARMS];
    int64_t mvals[ARMS];
    for (int k = 0; k < ARMS; k++) {
        many[k] = ferro_chan_new(0, sizeof(int64_t), NULL, "select.c:95:19");
        marms[k] = (ferro_select_arm){many[k], &mvals[k], false};
    }
    ferro_task_release(ferro_go(send_on_10, NULL, 0, NULL, "select.c:98:24"));
    i = ferro_select(marms, ARMS, false, "select", "select.c:99:9");
    printf("arm %d of %d: %lld\n", i, ARMS, (long long)mvals[i]);
    for (int k = 0; k < ARMS; k++) {
        ferro_chan_release_sender(many[k]);
        ferro_chan_release_receiver(many[k]);
    }

    /* Many goroutines select on the same channels at once. */
    totals = ferro_chan_new(0, sizeof(int64_t), NULL, "select.c:107:14");
    for (int k = 0; k < SENDERS; k++) chans[k] = ferro_chan_new(k, sizeof(int64_t), NULL, "select.c:108:50");
    for (int s = 0; s < SELECTORS; s++) {
        for (int k = 0; k < SENDERS; k++) ferro_chan_clone_receiver(chans[k]);
        ferro_chan_clone_sender(totals);
        ferro_task_release(ferro_go(selector, NULL, 0, NULL, "select.c:112:28"));
    }
    for (int64_t k = 0; k < SENDERS; k++) {
        int64_t *arg = ferro_alloc(sizeof *arg);
        *arg = k;
        ferro_task_release(ferro_go(sender, arg, 0, NULL, "select.c:117:28"));
        ferro_chan_release_receiver(chans[k]);
    }
    ferro_chan_release_sender(totals);
    int64_t sum = 0;
    while (ferro_chan_recv(totals, &v, "totals.recv()", "select.c:122:12")) sum += v;
    ferro_chan_release_receiver(totals);
    printf("selected sum: %lld\n", (long long)sum);

    /* Nothing to wait for, with a default. */
    printf("no arms: %d\n", ferro_select(NULL, 0, true, "select", "select.c:127:29"));
}

int main(void) { return ferro_sched_main(ferro_main); }

// expect:
// nothing ready: -1
// waited for arm 1: 42
// fair: yes
// closed arm 0: ok false
// arm 10 of 12: 10
// selected sum: 150015000
// no arms: -1
