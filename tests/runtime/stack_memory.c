#define FERRO_SCHED 1
#include "ferro_rt.h"

#include <stdlib.h>
#include <unistd.h>

/* 500 goroutines each have a 1 MiB frame and write only its low 256 KiB,
 * far below the top of the stack. Once they are done, their stacks must
 * not stay in memory. With FERRO_TEST_LIMITS set (in the release pass),
 * memory may grow by less than 40 MiB; it grew by 120 MiB when the
 * runtime missed such frames. */

enum { N = 500, FRAME = 1 << 20, USED = 256 << 10 };

/* Resident memory in MiB. */
static long rss_mib(void) {
    FILE *f = fopen("/proc/self/statm", "r");
    long size = 0, pages = 0;
    if (f == NULL) return -1;
    if (fscanf(f, "%ld %ld", &size, &pages) != 2) pages = -1;
    fclose(f);
    return pages * sysconf(_SC_PAGESIZE) / (1 << 20);
}

__attribute__((noinline)) static void deep(void) {
    FERRO_STACK_CHECK_FRAME(FRAME, "stack_memory.c:26:5");
    volatile char frame[FRAME];
    for (int i = 0; i < USED; i += 64) frame[i] = 1;
    (void)frame[0];
    ferro_sleep_ms(50);
}

static void worker(void *arg, void *result) {
    (void)arg;
    (void)result;
    deep();
}

static void ferro_main(void) {
    ferro_task *tasks[N];
    long before = rss_mib();
    for (int i = 0; i < N; i++) tasks[i] = ferro_go(worker, NULL, 0, NULL, "stack_memory.c:41:44");
    for (int i = 0; i < N; i++) ferro_task_join(tasks[i], NULL, "t.join()", "stack_memory.c:42:33");
    long grown = rss_mib() - before;
    printf("done\n");
    fprintf(stderr, "stack memory: grew by %ld MiB\n", grown);
    if (getenv("FERRO_TEST_LIMITS") != NULL && grown >= 40) {
        printf("too much memory: %ld MiB\n", grown);
    }
}

int main(void) { return ferro_sched_main(ferro_main); }

// alone
// expect:
// done
