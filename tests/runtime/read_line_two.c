#define FERRO_SCHED 1
#include "ferro_rt.h"

#include <pthread.h>
#include <string.h>
#include <unistd.h>

/* Two goroutines read lines at once. Each gets whole lines, and together
 * they get all of them. A thread writes the input in small pieces that
 * end in the middle of lines. */

enum { LINES = 5000 };

static int input[2];
static ferro_chan *results;

static void *write_input(void *arg) {
    (void)arg;
    char line[64];
    for (int i = 0; i < LINES; i++) {
        int n = snprintf(line, sizeof line, "line %d abcdefghijklmnopqrstuvwxyz\n", i);
        if (write(input[1], line, 10) != 10) return NULL;
        if (write(input[1], line + 10, (size_t)(n - 10)) != n - 10) return NULL;
    }
    close(input[1]);
    return NULL;
}

static void reader(void *arg, void *result) {
    (void)arg;
    (void)result;
    int64_t out[3] = {0, 0, 0}; /* lines, sum of numbers, bad lines */
    ferro_string line;
    while (ferro_read_line(&line)) {
        char buf[64];
        int n;
        size_t len = line.len < sizeof buf - 1 ? line.len : sizeof buf - 1;
        memcpy(buf, line.ptr, len);
        buf[len] = '\0';
        char rest[64];
        if (sscanf(buf, "line %d %63s", &n, rest) == 2 &&
            strcmp(rest, "abcdefghijklmnopqrstuvwxyz") == 0) {
            out[0]++;
            out[1] += n;
        } else {
            out[2]++;
        }
        ferro_string_drop(&line);
    }
    ferro_chan_send(results, out, "results.send(..)", "read_line_two.c:50:5");
    ferro_chan_release_sender(results);
}

static void ferro_main(void) {
    results = ferro_chan_new(0, 3 * sizeof(int64_t), NULL, "read_line_two.c:55:15");
    for (int i = 0; i < 2; i++) {
        ferro_chan_clone_sender(results);
        ferro_task_release(ferro_go(reader, NULL, 0, NULL, "read_line_two.c:58:28"));
    }
    ferro_chan_release_sender(results);
    int64_t out[3], total[3] = {0, 0, 0};
    while (ferro_chan_recv(results, out, "results.recv()", "read_line_two.c:61:12")) {
        for (int i = 0; i < 3; i++) total[i] += out[i];
    }
    ferro_chan_release_receiver(results);
    printf("lines %lld, sum %lld, bad %lld\n", (long long)total[0], (long long)total[1],
           (long long)total[2]);
}

int main(void) {
    pthread_t t;
    if (pipe(input) != 0 || dup2(input[0], 0) != 0) return 1;
    pthread_create(&t, NULL, write_input, NULL);
    return ferro_sched_main(ferro_main);
}

// expect:
// lines 5000, sum 12497500, bad 0
