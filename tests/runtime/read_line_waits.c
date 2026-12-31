#define FERRO_SCHED 1
#include "ferro_rt.h"

#include <unistd.h>

/* With one thread, `main` waits for a line while another goroutine runs:
 * the goroutine writes the line `main` waits for. */

static int input[2];

static void writer(void *arg, void *result) {
    (void)arg;
    (void)result;
    printf("goroutine runs\n");
    ferro_sleep_ms(20);
    if (write(input[1], "hello\nworld\n", 12) != 12) return;
    close(input[1]);
}

static void ferro_main(void) {
    ferro_task *t = ferro_go(writer, NULL, 0, NULL, "read_line_waits.c:21:21");
    ferro_string line;
    while (ferro_read_line(&line)) {
        printf("main read %.*s\n", (int)line.len, line.ptr);
        ferro_string_drop(&line);
    }
    printf("end of input\n");
    ferro_task_join(t, NULL, "t.join()", "read_line_waits.c:28:5");
}

int main(void) {
    if (pipe(input) != 0 || dup2(input[0], 0) != 0) return 1;
    return ferro_sched_main(ferro_main);
}

// env: FERRO_THREADS=1
// expect:
// goroutine runs
// main read hello
// main read world
// end of input
