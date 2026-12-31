#define FERRO_SCHED 1
#define _GNU_SOURCE
#include "ferro_rt.h"

#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

/* Hammers the run queues: stealing, rings that overflow, workers that go
 * idle and are woken, blocking calls that hand their share on, timers
 * while every other thread is busy, and the deadlock check, which must
 * not fire. The program runs itself once with
 * each of 1, 2, 4 and 8 threads, and checks that every run prints the same
 * sums and ends with status 0. */

enum { ROUNDS = 6, DEPTH = 10, RING_SIZE = 64, LAPS = 300, ADDERS = 8, ADDS = 3000 };

/* ----- a tree of goroutines that join their children ----- */

static void tree(void *arg, void *result) {
    int64_t depth = *(int64_t *)arg;
    if (depth == 0) {
        *(int64_t *)result = 1;
        return;
    }
    ferro_task *kids[2];
    for (int i = 0; i < 2; i++) {
        int64_t *a = ferro_alloc(sizeof *a);
        *a = depth - 1;
        kids[i] = ferro_go(tree, a, sizeof(int64_t), NULL, "stress_sched.c:29:19");
    }
    int64_t sum = 1, r;
    for (int i = 0; i < 2; i++) {
        ferro_task_join(kids[i], &r, "t.join()", "stress_sched.c:33:9");
        sum += r;
    }
    *(int64_t *)result = sum;
}

/* ----- a ring of goroutines that pass a token ----- */

typedef struct hop {
    ferro_chan *in, *out;
} hop;

static void pass_on(void *arg, void *result) {
    hop *l = arg;
    int64_t v;
    while (ferro_chan_recv(l->in, &v, "rx.recv()", "stress_sched.c:48:12")) {
        if (v % 7 == 0) ferro_sleep_ms(0);
        if (!ferro_chan_send(l->out, &(int64_t){v + 1}, "tx.send(..)", "stress_sched.c:50:14")) {
            break;
        }
    }
    ferro_chan_release_receiver(l->in);
    ferro_chan_release_sender(l->out);
    (void)result;
}

static int64_t token_ring(void) {
    ferro_chan *ch[RING_SIZE + 1];
    for (int i = 0; i <= RING_SIZE; i++) {
        ch[i] = ferro_chan_new(i % 3 == 0 ? 1 : 0, sizeof(int64_t), NULL, "stress_sched.c:61:17");
    }
    ferro_task *t[RING_SIZE];
    for (int i = 0; i < RING_SIZE; i++) {
        hop *l = ferro_alloc(sizeof *l);
        l->in = ch[i];
        l->out = ch[i + 1];
        t[i] = ferro_go(pass_on, l, 0, NULL, "stress_sched.c:68:16");
    }
    int64_t v = 0, total = 0;
    for (int lap = 0; lap < LAPS; lap++) {
        ferro_chan_send(ch[0], &v, "tx.send(..)", "stress_sched.c:72:9");
        ferro_chan_recv(ch[RING_SIZE], &v, "rx.recv()", "stress_sched.c:73:9");
        total += v;
    }
    ferro_chan_release_sender(ch[0]);
    ferro_chan_release_receiver(ch[RING_SIZE]);
    for (int i = 0; i < RING_SIZE; i++) ferro_task_join(t[i], NULL, "t.join()", "stress_sched.c:78:41");
    return total;
}

/* ----- goroutines that share a counter, with yields and blocking calls ----- */

static ferro_mutex m;
static int64_t counter; /* only changed with `m` held */

static void add(void *arg, void *result) {
    int64_t id = *(int64_t *)arg;
    (void)result;
    for (int i = 0; i < ADDS; i++) {
        ferro_mutex_lock(&m, "m.lock(..)", "stress_sched.c:91:9");
        counter++;
        ferro_mutex_unlock(&m);
        if (i % 97 == (int)id) ferro_sleep_ms(0);
        if (i % 499 == (int)id) {
            /* A call that blocks the thread, as reading a line does. */
            ferro_block_enter();
            usleep(200);
            ferro_block_exit();
        }
    }
}

/* ----- many short bursts, so that workers go idle and are woken ----- */

static void one(void *arg, void *result) {
    ferro_chan *c = *(ferro_chan **)arg;
    ferro_chan_send(c, &(int64_t){1}, "tx.send(..)", "stress_sched.c:108:5");
    ferro_chan_release_sender(c);
    (void)result;
}

static int64_t bursts(void) {
    int64_t got = 0;
    for (int round = 0; round < 100; round++) {
        ferro_chan *c = ferro_chan_new(0, sizeof(int64_t), NULL, "stress_sched.c:116:25");
        int n = 1 + round % 9;
        for (int i = 0; i < n; i++) {
            ferro_chan_clone_sender(c);
            ferro_chan **a = ferro_alloc(sizeof *a);
            *a = c;
            ferro_task_release(ferro_go(one, a, 0, NULL, "stress_sched.c:120:32"));
        }
        ferro_chan_release_sender(c);
        int64_t v;
        while (ferro_chan_recv(c, &v, "rx.recv()", "stress_sched.c:124:16")) got += v;
        ferro_chan_release_receiver(c);
        /* Wait with a timer, or for nothing, so the workers sleep. */
        if (round % 3 == 0) {
            ferro_chan *t = ferro_after_ms(1);
            ferro_select_arm arm = {t, &(ferro_unit){0}, false};
            ferro_select(&arm, 1, false, "select", "stress_sched.c:130:13");
            ferro_chan_release_receiver(t);
        } else if (round % 3 == 1) {
            ferro_sleep_ms(1);
        }
    }
    return got;
}

/* ----- goroutines that never wait, while `main` sleeps on a timer ----- */

static uint64_t stop;

static void busy(void *arg, void *result) {
    (void)arg;
    (void)result;
    while (ferro_atomic_load_acquire(&stop) == 0) {
    }
}

/* Keeps every thread but one busy; `main` must still wake up. */
static int64_t sleep_while_busy(void) {
    int threads = atoi(getenv("FERRO_THREADS"));
    int64_t rounds = 0;
    for (int round = 0; round < 20; round++) {
        ferro_atomic_store_release(&stop, 0);
        ferro_task *t[8];
        for (int i = 0; i < threads - 1; i++) {
            t[i] = ferro_go(busy, NULL, 0, NULL, "stress_sched.c:163:20");
        }
        ferro_sleep_ms(round % 4);
        ferro_atomic_store_release(&stop, 1);
        for (int i = 0; i < threads - 1; i++) ferro_task_join(t[i], NULL, "t.join()", "stress_sched.c:167:48");
        rounds++;
    }
    return rounds;
}

static void ferro_main(void) {
    ferro_mutex_init(&m);
    int64_t trees = 0;
    for (int round = 0; round < ROUNDS; round++) {
        int64_t *a = ferro_alloc(sizeof *a);
        *a = DEPTH;
        int64_t r;
        ferro_task_join(ferro_go(tree, a, sizeof(int64_t), NULL, "stress_sched.c:146:25"), &r,
                        "t.join()", "stress_sched.c:146:9");
        trees += r;
    }
    printf("trees %lld\n", (long long)trees);
    printf("ring %lld\n", (long long)token_ring());
    ferro_task *t[ADDERS];
    for (int64_t i = 0; i < ADDERS; i++) {
        int64_t *a = ferro_alloc(sizeof *a);
        *a = i;
        t[i] = ferro_go(add, a, 0, NULL, "stress_sched.c:155:16");
    }
    for (int i = 0; i < ADDERS; i++) ferro_task_join(t[i], NULL, "t.join()", "stress_sched.c:157:38");
    printf("counter %lld\n", (long long)counter);
    printf("bursts %lld\n", (long long)bursts());
    printf("busy %lld\n", (long long)sleep_while_busy());
}

/* Runs this program again with FERRO_THREADS=`threads`; returns its
 * output, or exits on a failure. */
static void run_child(const char *threads, char *out, size_t size) {
    int fds[2];
    if (pipe(fds) != 0) abort();
    pid_t pid = fork();
    if (pid < 0) abort();
    if (pid == 0) {
        dup2(fds[1], 1);
        close(fds[0]);
        close(fds[1]);
        setenv("FERRO_THREADS", threads, 1);
        setenv("STRESS_CHILD", "1", 1);
        execl("/proc/self/exe", "stress_sched", (char *)NULL);
        _exit(127);
    }
    close(fds[1]);
    size_t len = 0;
    ssize_t n;
    while (len + 1 < size && (n = read(fds[0], out + len, size - 1 - len)) > 0) len += (size_t)n;
    out[len] = '\0';
    close(fds[0]);
    int status;
    waitpid(pid, &status, 0);
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        printf("FERRO_THREADS=%s: ended with status %d\n%s", threads,
               WIFEXITED(status) ? WEXITSTATUS(status) : -1, out);
        exit(1);
    }
}

int main(void) {
    if (getenv("STRESS_CHILD") != NULL) {
        /* A run that hangs is killed, and fails. */
        alarm(60);
        return ferro_sched_main(ferro_main);
    }
    static const char *threads[] = {"1", "2", "4", "8"};
    char first[256], out[256];
    run_child(threads[0], first, sizeof first);
    for (int i = 1; i < 4; i++) {
        run_child(threads[i], out, sizeof out);
        if (strcmp(out, first) != 0) {
            printf("FERRO_THREADS=%s printed\n%sbut FERRO_THREADS=1 printed\n%s", threads[i], out,
                   first);
            return 1;
        }
    }
    fputs(first, stdout);
    return 0;
}

// expect:
// trees 12282
// ring 2889600
// counter 24000
// bursts 496
// busy 20
