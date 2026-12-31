#define FERRO_SCHED 1
#include "ferro_rt.h"

/* `main` returns while other goroutines print as fast as they can. The
 * program ends at once, and no printed line is lost or cut. */

static void printer(void *arg, void *result) {
    (void)result;
    int64_t id = *(int64_t *)arg;
    for (int64_t n = 0;; n++) {
        printf("g %lld line %lld %s\n", (long long)id, (long long)n,
               "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
    }
}

static void ferro_main(void) {
    for (int64_t i = 1; i <= 3; i++) {
        int64_t *arg = ferro_alloc(sizeof *arg);
        *arg = i;
        ferro_task_release(ferro_go(printer, arg, 0, NULL, "main_exit_prints.c:20:28"));
    }
    ferro_sleep_ms(20);
    printf("main done\n");
}

int main(void) { return ferro_sched_main(ferro_main); }

// env: FERRO_THREADS=4
// check: whole-lines
