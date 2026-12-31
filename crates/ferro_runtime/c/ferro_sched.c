/* Ferro runtime: the scheduler. See ferro_sched.h for the interface.
 *
 * M:N scheduling. A few threads, the workers, run the goroutines. Each
 * worker has a loop on its thread's own stack, the scheduler context. It
 * switches to a goroutine, which runs until it waits, then switches back.
 * Waiting is `park`: the goroutine says what the worker must do once it is
 * off the goroutine's stack (usually: unlock the channel it waits on), and
 * switches. Whoever wakes it calls `ready`, which queues it again.
 *
 * Locks:
 *   - S.lock, a pthread mutex: the run queue, the counts of workers, the
 *     list of goroutines. Taken and released in the same context.
 *   - Spinlocks on each channel, task and mutex, and on the timers. A
 *     goroutine that parks holds one across the switch; the worker
 *     releases it. Spinlocks have no owner, so that is allowed (and
 *     ThreadSanitizer doesn't mind).
 *   Order: a spinlock, then S.lock. Never two spinlocks, except all the
 *   channels of a `select`, in address order. The timers' spinlock and
 *   stack_lock are taken alone; code that holds S.lock reads `T.next`
 *   instead of taking the timers' lock.
 *
 * Nothing here blocks the thread while it holds a spinlock, and no lock is
 * held while a goroutine is switched out, apart from that moment. */
#define _GNU_SOURCE

#include "ferro_rt.h"

#include <errno.h>
#include <inttypes.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#if FERRO_ASAN
void __sanitizer_start_switch_fiber(void **fake_stack_save, const void *bottom, size_t size);
void __sanitizer_finish_switch_fiber(void *fake_stack_save, const void **bottom_old,
                                     size_t *size_old);
void __asan_unpoison_memory_region(void const volatile *addr, size_t size);
#endif
#if FERRO_TSAN
void *__tsan_get_current_fiber(void);
void *__tsan_create_fiber(unsigned flags);
void __tsan_destroy_fiber(void *fiber);
void __tsan_switch_to_fiber(void *fiber, unsigned flags);
#endif

uint64_t ferro_threads_started_flag;

/* ----- the switch ------------------------------------------------------------
 * `ferro_ctx_switch(&save, to)` pushes the registers the C calling
 * convention says a function keeps (rbx, rbp, r12 to r15, and the control
 * words of SSE and x87), stores the stack pointer in `save`, loads `to`
 * and pops the same from there. It returns into whatever pushed them: a
 * call of `ferro_ctx_switch` on the other stack, or for a new goroutine,
 * `g_entry`. Six pushes and eight bytes of control words keep the stack
 * aligned to 16 bytes as it was at the call. tcc's assembler doesn't know
 * the four instructions for the control words, so they are given as
 * bytes. tcc wants the declaration first. */
void ferro_ctx_switch(void **save, void *to);
__asm__(".pushsection .text\n"
        ".globl ferro_ctx_switch\n"
        ".type ferro_ctx_switch, @function\n"
        "ferro_ctx_switch:\n"
        "    pushq %rbp\n"
        "    pushq %rbx\n"
        "    pushq %r12\n"
        "    pushq %r13\n"
        "    pushq %r14\n"
        "    pushq %r15\n"
        "    subq $8, %rsp\n"
        "    .byte 0x0f, 0xae, 0x1c, 0x24\n" /* stmxcsr (%rsp) */
        "    .byte 0xd9, 0x7c, 0x24, 0x04\n" /* fnstcw 4(%rsp) */
        "    movq %rsp, (%rdi)\n"
        "    movq %rsi, %rsp\n"
        "    .byte 0x0f, 0xae, 0x14, 0x24\n" /* ldmxcsr (%rsp) */
        "    .byte 0xd9, 0x6c, 0x24, 0x04\n" /* fldcw 4(%rsp) */
        "    addq $8, %rsp\n"
        "    popq %r15\n"
        "    popq %r14\n"
        "    popq %r13\n"
        "    popq %r12\n"
        "    popq %rbx\n"
        "    popq %rbp\n"
        "    ret\n"
        ".size ferro_ctx_switch, .-ferro_ctx_switch\n"
        ".popsection\n");

/* The control words a new goroutine starts with: the defaults of SSE
 * (0x1F80) and x87 (0x037F). */
#define INITIAL_CONTROL_WORDS ((uint64_t)0x1F80 | ((uint64_t)0x037F << 32))

/* ----- small things ------------------------------------------------------- */

static void cpu_relax(void) { __asm__ volatile("pause" : : : "memory"); }

static void spin_lock(uint64_t *l) {
    unsigned n = 0;
    while (ferro_atomic_exchange_acquire(l, 1) != 0) {
        while (ferro_atomic_load_relaxed(l) != 0) {
            if (++n < 100) {
                cpu_relax();
            } else {
                sched_yield();
            }
        }
    }
}

static void spin_unlock(uint64_t *l) { ferro_atomic_store_release(l, 0); }

#define NEVER INT64_MAX

static int64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

static _Noreturn void fatal(const char *msg) {
    fflush(stdout);
    fprintf(stderr, "fatal error in the Ferro runtime: %s\n", msg);
    _Exit(101);
}

/* ----- goroutines --------------------------------------------------------- */

typedef struct worker worker;
typedef struct ferro_g ferro_g;
typedef struct ferro_waiter waiter;

/* What a goroutine asks its worker to do once it is switched out. */
enum action {
    ACT_NONE,     /* nothing: it waits for whoever holds it */
    ACT_UNLOCK,   /* unlock the spinlock `action_arg` */
    ACT_UNLOCK_N, /* unlock the `action_n` spinlocks in the array `action_arg` */
    ACT_SLEEP,    /* unlock the timers, and wake a worker to watch them */
    ACT_YIELD,    /* queue it again */
    ACT_EXIT,     /* it ended: free it */
};

/* A goroutine. It lives at the top of its stack slot. */
struct ferro_g {
    void *sp;       /* saved stack pointer while switched out */
    int64_t id;
    worker *worker; /* the worker that runs it */
    void (*fn)(void *arg, void *result);
    void *arg;
    ferro_task *task;
    ferro_g *next;          /* in the run queue */
    bool live;              /* started and not ended */
    bool deep;              /* its stack went below the kept part */
    const char *what, *loc; /* where it waits */
    uint64_t rand;                /* for `select` */
#if FERRO_ASAN
    void *asan_fake_stack;
#endif
#if FERRO_TSAN
    void *tsan_fiber;
#endif
};

/* The record's size, a multiple of 64 so the stack below starts aligned. */
#define RECORD_SIZE ((sizeof(ferro_g) + 63) / 64 * 64)

static ferro_g *slot_g(uintptr_t addr) {
    return (ferro_g *)((addr & ~(FERRO_STACK_SIZE - 1)) + FERRO_STACK_SIZE - RECORD_SIZE);
}

/* The running goroutine. Only valid on a goroutine's stack. */
static ferro_g *cur_g(void) { return slot_g(ferro_stack_pointer()); }

static char *g_slot(ferro_g *g) { return (char *)g + RECORD_SIZE - FERRO_STACK_SIZE; }

/* A thread that runs goroutines. */
struct worker {
    void *sched_sp; /* the scheduler context while a goroutine runs */
    enum action action;
    void *action_arg;
    int action_n;
    ferro_g *runnext;  /* the goroutine it runs next; see `ready` */
    bool runnext_seen; /* a watcher saw it there */
    int64_t slice_start; /* when its time slice started, or 0 */
    int inherited;       /* `runnext` picks since it took one from the queue */
    bool blocking;     /* its goroutine is in a blocking call */
    worker *next;
#if FERRO_ASAN
    void *asan_fake_stack;
    const void *stack_bottom;
    size_t stack_size;
#endif
#if FERRO_TSAN
    void *tsan_fiber;
#endif
};

static struct {
    pthread_mutex_t lock;
    pthread_cond_t work;  /* idle workers wait here */
    pthread_cond_t share; /* goroutines leaving a blocking call wait here */
    int nprocs;           /* workers that may run goroutines at once */
    int nrunning;         /* workers running a goroutine */
    int nblocking;        /* goroutines in a blocking call */
    int nidle;            /* workers waiting on `work` */
    int nwaking;          /* of those, signalled and not yet awake */
    int nspinning;        /* workers looking for work before they sleep */
    int nfiring;          /* workers firing timers */
    int nshare_wait;      /* goroutines waiting on `share` */
    int nrunnext;         /* workers with a `runnext` */
    bool watcher;         /* an idle worker watches the `runnext`s */
    ferro_g *runq_head, *runq_tail;
    uint64_t runq_len; /* read by spinning workers without the lock */
    worker *workers;
    void (*main_fn)(void);
} S = {PTHREAD_ADAPTIVE_MUTEX_INITIALIZER_NP};

/* Set by whatever ends the program first: a panic, a deadlock or `main`. */
static uint64_t ending;
static uint64_t next_id = 1;

/* ----- stack slots -----------------------------------------------------------
 * Areas of AREA_SLOTS slots are reserved without access, and made readable
 * and writable CHUNK_SLOTS slots at a time as they are first used. Slots
 * that are free again wait in a pool. A free slot keeps the top KEEP_BYTES
 * of its stack in memory and gives the rest back. Beyond POOL_WARM free
 * slots, it gives all of it back. Giving memory back is a system call
 * that can take several microseconds, so it is done as little as
 * possible. */
#define AREA_SLOTS 1024
#define CHUNK_SLOTS 64
#define KEEP_BYTES FERRO_STACK_KEEP
#define POOL_WARM 1024
#define MAX_AREAS 16384

static pthread_mutex_t stack_lock = PTHREAD_MUTEX_INITIALIZER;
static char *areas[MAX_AREAS];
static uint64_t nareas;
static char *area_next, *area_end, *area_ready;
static char **pool;
static size_t pool_len, pool_cap;

/* Whether `addr` is in a slot. */
static bool in_slot(uintptr_t addr) {
    uint64_t n = ferro_atomic_load_acquire(&nareas);
    for (uint64_t i = 0; i < n; i++) {
        uintptr_t base = (uintptr_t)areas[i];
        if (addr - base < (uintptr_t)AREA_SLOTS * FERRO_STACK_SIZE) return true;
    }
    return false;
}

/* A fresh slot, or NULL when there is no memory for one. */
static char *slot_alloc(void) {
    char *slot = NULL;
    pthread_mutex_lock(&stack_lock);
    if (pool_len > 0) {
        slot = pool[--pool_len];
        goto done;
    }
    if (area_next == area_end) {
        size_t size = (size_t)AREA_SLOTS * FERRO_STACK_SIZE;
        if (nareas == MAX_AREAS) goto done;
        char *p = mmap(NULL, size + FERRO_STACK_SIZE, PROT_NONE,
                       MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
        if (p == MAP_FAILED) goto done;
        /* Align to the slot size and give back the ends. */
        char *base = (char *)(((uintptr_t)p + FERRO_STACK_SIZE - 1) & ~(FERRO_STACK_SIZE - 1));
        if (base > p) munmap(p, (size_t)(base - p));
        if (base + size < p + size + FERRO_STACK_SIZE) {
            munmap(base + size, (size_t)(p + size + FERRO_STACK_SIZE - (base + size)));
        }
        /* A huge page would make a small stack take 2 MiB. */
        madvise(base, size, MADV_NOHUGEPAGE);
        areas[nareas] = base;
        ferro_atomic_store_release(&nareas, nareas + 1);
        area_next = area_ready = base;
        area_end = base + size;
    }
    if (area_next == area_ready) {
        size_t size = (size_t)CHUNK_SLOTS * FERRO_STACK_SIZE;
        if (mprotect(area_ready, size, PROT_READ | PROT_WRITE) != 0) goto done;
        area_ready += size;
    }
    slot = area_next;
    area_next += FERRO_STACK_SIZE;
done:
    pthread_mutex_unlock(&stack_lock);
    return slot;
}

static int compare_slots(const void *a, const void *b) {
    uintptr_t x = (uintptr_t) * (char *const *)a, y = (uintptr_t) * (char *const *)b;
    return (x > y) - (x < y);
}

/* Adds `n` slots to the pool. Needs stack_lock. */
static void pool_add(char **slots, size_t n) {
    if (pool_len + n > pool_cap) {
        size_t cap = pool_cap < 64 ? 64 : pool_cap;
        while (cap < pool_len + n) cap *= 2;
        char **grown = realloc(pool, cap * sizeof *pool);
        if (grown == NULL) fatal("out of memory");
        pool = grown;
        pool_cap = cap;
    }
    memcpy(pool + pool_len, slots, n * sizeof *slots);
    pool_len += n;
}

/* Slots beyond POOL_WARM wait here with only their kept part in memory,
 * and give that back in one go, so that slots next to each other take one
 * system call. */
#define COLD_BATCH 256
static char *cold[COLD_BATCH];
static size_t ncold;

#if FERRO_ASAN
/* Clears what ASan knows about the pages of [from, to) that are in
 * memory: the frames that never returned left their red zones behind.
 * Only those pages had frames, and clearing the rest would fill ASan's
 * own map of them. */
static void unpoison_used(char *from, char *to) {
    unsigned char in[(FERRO_STACK_SIZE - KEEP_BYTES) / 4096];
    size_t pages = (size_t)(to - from) / 4096;
    if (mincore(from, (size_t)(to - from), in) != 0) {
        __asan_unpoison_memory_region(from, (size_t)(to - from));
        return;
    }
    for (size_t i = 0; i < pages;) {
        if (!(in[i] & 1)) {
            i++;
            continue;
        }
        size_t j = i + 1;
        while (j < pages && (in[j] & 1)) j++;
        __asan_unpoison_memory_region(from + i * 4096, (j - i) * 4096);
        i = j;
    }
}
#endif

/* Puts a slot back in the pool. Called in the scheduler context. `deep`
 * says the stack checks saw it go below the kept part; then that part is
 * given back. Frames that skip the checks, in the C library, or a small
 * function's locals, may touch a few pages just below it, which stay. */
static void slot_free(char *slot, bool deep) {
    char *keep = slot + FERRO_STACK_SIZE - KEEP_BYTES;
#if FERRO_ASAN
    __asan_unpoison_memory_region(keep, KEEP_BYTES - RECORD_SIZE);
    if (deep) unpoison_used(slot, keep);
#endif
    if (deep) madvise(slot, (size_t)(keep - slot), MADV_DONTNEED);
    char *batch[COLD_BATCH];
    pthread_mutex_lock(&stack_lock);
    if (pool_len < POOL_WARM) {
        pool_add(&slot, 1);
        pthread_mutex_unlock(&stack_lock);
        return;
    }
    cold[ncold++] = slot;
    if (ncold < COLD_BATCH) {
        pthread_mutex_unlock(&stack_lock);
        return;
    }
    memcpy(batch, cold, sizeof batch);
    ncold = 0;
    pthread_mutex_unlock(&stack_lock);
    qsort(batch, COLD_BATCH, sizeof batch[0], compare_slots);
    for (size_t i = 0; i < COLD_BATCH;) {
        size_t j = i + 1;
        while (j < COLD_BATCH && batch[j] == batch[j - 1] + FERRO_STACK_SIZE) j++;
        madvise(batch[i], (j - i) * FERRO_STACK_SIZE, MADV_DONTNEED);
        i = j;
    }
    pthread_mutex_lock(&stack_lock);
    pool_add(batch, COLD_BATCH);
    pthread_mutex_unlock(&stack_lock);
}

/* ----- switching ---------------------------------------------------------- */

static void g_entry(void);

/* Lays out a new goroutine's stack, just below its record, so that the
 * first switch to it returns into `g_entry` as if `g_entry` were called. */
static void g_init_stack(ferro_g *g) {
    uint64_t *sp = (uint64_t *)(void *)g;
    *--sp = 0; /* g_entry's return address: none */
    *--sp = (uint64_t)(uintptr_t)g_entry;
    for (int i = 0; i < 6; i++) *--sp = 0; /* rbp, rbx, r12 to r15 */
    *--sp = INITIAL_CONTROL_WORDS;
    g->sp = sp;
}

/* From a worker's scheduler context to `g`. Returns when `g` parks. */
static void switch_to_g(worker *w, ferro_g *g) {
#if FERRO_ASAN
    __sanitizer_start_switch_fiber(&w->asan_fake_stack, g_slot(g),
                                   FERRO_STACK_SIZE - RECORD_SIZE);
#endif
#if FERRO_TSAN
    __tsan_switch_to_fiber(g->tsan_fiber, 0);
#endif
    ferro_ctx_switch(&w->sched_sp, g->sp);
#if FERRO_ASAN
    __sanitizer_finish_switch_fiber(w->asan_fake_stack, NULL, NULL);
#endif
}

/* From `g` to its worker's scheduler context. Returns when `g` runs
 * again, maybe on another worker. */
static void switch_to_sched(ferro_g *g, bool exiting) {
    worker *w = g->worker;
#if FERRO_ASAN
    /* NULL frees the fake stack of a goroutine that ends. */
    __sanitizer_start_switch_fiber(exiting ? NULL : &g->asan_fake_stack, w->stack_bottom,
                                   w->stack_size);
#endif
#if FERRO_TSAN
    __tsan_switch_to_fiber(w->tsan_fiber, 0);
#endif
    ferro_ctx_switch(&g->sp, w->sched_sp);
#if FERRO_ASAN
    __sanitizer_finish_switch_fiber(g->asan_fake_stack, NULL, NULL);
#endif
    (void)exiting;
}

/* Stops running `g` until someone calls `ready(g)`. The worker does `act`
 * once it is off `g`'s stack. */
static void park(ferro_g *g, enum action act, void *arg, int n) {
    worker *w = g->worker;
    w->action = act;
    w->action_arg = arg;
    w->action_n = n;
    switch_to_sched(g, act == ACT_EXIT);
}

static _Noreturn void lose(void) {
    for (;;) pause();
}

/* ----- the run queue ---------------------------------------------------------
 * All of these need S.lock. */

/* Whether an idle worker should be woken for new work. Not if one is
 * spinning, since it will find the work. At most one is on its way at a
 * time: a woken worker that finds more work wakes the next one. The caller signals `S.work` after it unlocks S.lock, so that the
 * woken worker doesn't wait for the lock at once. */
static bool want_worker(void) {
    if (S.nspinning > 0 || S.nidle <= S.nwaking) return false;
    S.nwaking++;
    return true;
}

static void wake_worker(bool wake) {
    if (wake) pthread_cond_signal(&S.work);
}

static void runq_push(ferro_g *g) {
    g->next = NULL;
    if (S.runq_tail != NULL) {
        S.runq_tail->next = g;
    } else {
        S.runq_head = g;
    }
    S.runq_tail = g;
    ferro_atomic_store_release(&S.runq_len, S.runq_len + 1);
}

static ferro_g *runq_pop(void) {
    ferro_g *g = S.runq_head;
    if (g != NULL) {
        S.runq_head = g->next;
        if (S.runq_head == NULL) S.runq_tail = NULL;
        ferro_atomic_store_release(&S.runq_len, S.runq_len - 1);
    }
    return g;
}

/* Makes `g` runnable. `w` is the worker of the goroutine that calls, or
 * NULL. Like Go, the woken goroutine runs next on that worker: a goroutine
 * that wakes another usually waits soon after, and then the two take turns
 * on one thread without waking any other. If it doesn't wait, an idle
 * worker watches, and takes the woken goroutine after 1 to 2 ms. */
static void ready(ferro_g *g, worker *w) {
    bool wake = false;
    pthread_mutex_lock(&S.lock);
    if (w != NULL && !w->blocking) {
        ferro_g *old = w->runnext;
        w->runnext = g;
        w->runnext_seen = false;
        if (old != NULL) {
            runq_push(old);
            wake = want_worker();
        } else {
            S.nrunnext++;
            if (!S.watcher) wake = want_worker();
        }
    } else {
        runq_push(g);
        wake = want_worker();
    }
    pthread_mutex_unlock(&S.lock);
    wake_worker(wake);
}

/* Moves to the run queue each `runnext` that was there at the last look. */
static void steal_stale(void) {
    for (worker *x = S.workers; x != NULL; x = x->next) {
        if (x->runnext == NULL) continue;
        if (x->runnext_seen) {
            runq_push(x->runnext);
            x->runnext = NULL;
            S.nrunnext--;
        } else {
            x->runnext_seen = true;
        }
    }
}

/* ----- timers ----------------------------------------------------------------
 * One heap, ordered by time and then by when they were added. A timer
 * wakes a goroutine (`sleep_ms`) or sends on a channel (`after_ms`). */

typedef struct timer {
    int64_t when;
    uint64_t seq;
    ferro_g *g;
    ferro_chan *chan;
} timer;

static struct {
    uint64_t lock;
    timer *heap;
    size_t len, cap;
    uint64_t seq;
    uint64_t next; /* the earliest `when`, or NEVER; read without the lock */
} T = {0, NULL, 0, 0, 0, (uint64_t)NEVER};

static bool timer_before(const timer *a, const timer *b) {
    return a->when < b->when || (a->when == b->when && a->seq < b->seq);
}

/* Needs T.lock. */
static void timer_add(int64_t when, ferro_g *g, ferro_chan *c) {
    if (T.len == T.cap) {
        size_t cap = T.cap < 16 ? 16 : T.cap * 2;
        timer *grown = realloc(T.heap, cap * sizeof *grown);
        if (grown == NULL) fatal("out of memory");
        T.heap = grown;
        T.cap = cap;
    }
    timer t = {when, T.seq++, g, c};
    size_t i = T.len++;
    while (i > 0 && timer_before(&t, &T.heap[(i - 1) / 2])) {
        T.heap[i] = T.heap[(i - 1) / 2];
        i = (i - 1) / 2;
    }
    T.heap[i] = t;
    ferro_atomic_store_release(&T.next, (uint64_t)T.heap[0].when);
}

/* Needs T.lock and a timer. */
static timer timer_pop(void) {
    timer top = T.heap[0];
    timer last = T.heap[--T.len];
    size_t i = 0;
    for (;;) {
        size_t c = 2 * i + 1;
        if (c >= T.len) break;
        if (c + 1 < T.len && timer_before(&T.heap[c + 1], &T.heap[c])) c++;
        if (!timer_before(&T.heap[c], &last)) break;
        T.heap[i] = T.heap[c];
        i = c;
    }
    if (T.len > 0) T.heap[i] = last;
    ferro_atomic_store_release(&T.next, T.len > 0 ? (uint64_t)T.heap[0].when : (uint64_t)NEVER);
    return top;
}

/* Whether a timer waits. Without T.lock, so S.lock may be held. */
static bool timers_pending(void) {
    return (int64_t)ferro_atomic_load_acquire(&T.next) != NEVER;
}

/* The time `ms` milliseconds from now. */
static int64_t deadline_after(int64_t ms) {
    int64_t now = now_ns();
    if (ms > (NEVER - 1 - now) / 1000000) return NEVER - 1;
    return now + ms * 1000000;
}

static void chan_send_now(ferro_chan *c, const void *elem, worker *w);
static void chan_release_sender(ferro_chan *c, worker *w);

/* Fires the timers that are due. In a scheduler context, without locks. */
static void fire_timers(void) {
    enum { BATCH = 64 };
    timer due[BATCH];
    size_t n;
    do {
        n = 0;
        int64_t now = now_ns();
        spin_lock(&T.lock);
        while (n < BATCH && T.len > 0 && T.heap[0].when <= now) due[n++] = timer_pop();
        spin_unlock(&T.lock);
        for (size_t i = 0; i < n; i++) {
            if (due[i].g != NULL) {
                ready(due[i].g, NULL);
            } else {
                ferro_unit unit = 0;
                chan_send_now(due[i].chan, &unit, NULL);
                chan_release_sender(due[i].chan, NULL);
            }
        }
    } while (n == BATCH);
}

/* ----- workers ------------------------------------------------------------ */

/* Whether nothing can ever happen again. Needs S.lock. */
static bool deadlocked(void) {
    if (S.runq_head != NULL || S.nrunnext > 0 || S.nrunning > 0 || S.nblocking > 0 ||
        S.nfiring > 0 || ferro_atomic_load_relaxed(&ending) != 0) {
        return false;
    }
    return !timers_pending();
}

static _Noreturn void report_deadlock(void);
static void g_free(ferro_g *g);

/* Runs `g` until it parks, then does what it asked for. */
static void run_g(worker *w, ferro_g *g) {
    g->worker = w;
    w->action = ACT_NONE;
    switch_to_g(w, g);
    switch (w->action) {
    case ACT_NONE: break;
    case ACT_UNLOCK: spin_unlock(w->action_arg); break;
    case ACT_UNLOCK_N: {
        /* `g` may run again as soon as the first is unlocked, but it locks
         * them all again in the same order before it goes on, so each
         * element is read before `g` can get past it. */
        uint64_t **locks = w->action_arg;
        int n = w->action_n;
        for (int i = 0; i < n; i++) spin_unlock(locks[i]);
        break;
    }
    case ACT_SLEEP: {
        spin_unlock(&T.lock);
        /* An idle worker may wait for a later timer. */
        pthread_mutex_lock(&S.lock);
        bool wake = want_worker();
        pthread_mutex_unlock(&S.lock);
        wake_worker(wake);
        break;
    }
    case ACT_YIELD: {
        pthread_mutex_lock(&S.lock);
        runq_push(g);
        bool wake = want_worker();
        pthread_mutex_unlock(&S.lock);
        wake_worker(wake);
        break;
    }
    case ACT_EXIT: g_free(g); break;
    }
}

static void wait_until(pthread_cond_t *c, int64_t deadline) {
    if (deadline == NEVER) {
        pthread_cond_wait(c, &S.lock);
        return;
    }
    struct timespec ts;
    ts.tv_sec = (time_t)(deadline / 1000000000);
    ts.tv_nsec = (long)(deadline % 1000000000);
    pthread_cond_timedwait(c, &S.lock, &ts);
}

/* A goroutine taken from `runnext` runs in the time slice of the one
 * before it. When the slice is over, the queue gets a turn: otherwise two
 * goroutines that wake each other would keep a worker for good. */
#define SLICE_NS 10000000
#define SLICE_PICKS 61

/* Whether the queue gets a turn before the `runnext` of `w`. The clock
 * starts at the first look, so a slice that nobody waits for costs
 * nothing. Needs S.lock. */
static bool slice_over(worker *w) {
    if (w->inherited >= SLICE_PICKS) return true;
    int64_t now = now_ns();
    if (w->slice_start == 0) w->slice_start = now;
    return now - w->slice_start >= SLICE_NS;
}

/* How long a watcher waits before it looks at the `runnext`s again. */
#define WATCH_NS 1000000
/* How long a worker without work spins before it sleeps. Waking a thread
 * can take tens of microseconds, longer than a goroutine often runs. */
#define SPIN_NS 50000

/* Spins until there may be work: a queued goroutine or a timer that is
 * due. Without S.lock. */
static void spin_for_work(void) {
    int64_t until = now_ns() + SPIN_NS;
    for (;;) {
        for (int i = 0; i < 64; i++) {
            if (ferro_atomic_load_relaxed(&S.runq_len) != 0) return;
            cpu_relax();
        }
        int64_t now = now_ns();
        if (now >= until || now >= (int64_t)ferro_atomic_load_relaxed(&T.next)) return;
    }
}

static _Noreturn void worker_loop(worker *w) {
    bool spun = false;
    pthread_mutex_lock(&S.lock);
    for (;;) {
        if (ferro_atomic_load_relaxed(&ending) != 0) {
            for (;;) pthread_cond_wait(&S.work, &S.lock);
        }
        int64_t next = (int64_t)ferro_atomic_load_relaxed(&T.next);
        if (next != NEVER && now_ns() >= next) {
            S.nfiring++;
            pthread_mutex_unlock(&S.lock);
            fire_timers();
            pthread_mutex_lock(&S.lock);
            S.nfiring--;
            continue;
        }
        ferro_g *g = NULL;
        /* A goroutine back from a blocking call gets the next free share. */
        if (S.nshare_wait == 0 && S.nrunning < S.nprocs) {
            if (w->runnext != NULL) {
                g = w->runnext;
                w->runnext = NULL;
                S.nrunnext--;
                w->inherited++;
                if (S.runq_head != NULL && slice_over(w)) {
                    runq_push(g);
                    g = NULL;
                }
            }
            if (g == NULL) {
                g = runq_pop();
                if (g != NULL) {
                    w->slice_start = 0;
                    w->inherited = 0;
                }
            }
        }
        if (g != NULL) {
            spun = false;
            S.nrunning++;
            /* Pass the wake-up on while there is more to do. */
            bool wake = S.runq_head != NULL && S.nrunning < S.nprocs && want_worker();
            pthread_mutex_unlock(&S.lock);
            wake_worker(wake);
            run_g(w, g);
            pthread_mutex_lock(&S.lock);
            S.nrunning--;
            if (S.nshare_wait > 0) pthread_cond_signal(&S.share);
            continue;
        }
        if (deadlocked()) {
            pthread_mutex_unlock(&S.lock);
            report_deadlock();
        }
        /* Up to half the workers spin before they sleep, as in Go. */
        if (!spun && 2 * S.nspinning < S.nprocs && S.nshare_wait == 0 &&
            S.nrunning < S.nprocs) {
            spun = true;
            S.nspinning++;
            pthread_mutex_unlock(&S.lock);
            spin_for_work();
            pthread_mutex_lock(&S.lock);
            S.nspinning--;
            continue;
        }
        spun = false;
        int64_t deadline = next;
        bool watching = false;
        if (S.nrunnext > 0 && !S.watcher) {
            S.watcher = watching = true;
            int64_t t = now_ns() + WATCH_NS;
            if (t < deadline) deadline = t;
        }
        S.nidle++;
        wait_until(&S.work, deadline);
        S.nidle--;
        if (S.nwaking > 0) S.nwaking--;
        if (watching) {
            S.watcher = false;
            steal_stale();
        }
    }
}

static void worker_init_sanitizers(worker *w) {
#if FERRO_ASAN
    pthread_attr_t a;
    void *addr;
    size_t size;
    if (pthread_getattr_np(pthread_self(), &a) == 0) {
        if (pthread_attr_getstack(&a, &addr, &size) == 0) {
            w->stack_bottom = addr;
            w->stack_size = size;
        }
        pthread_attr_destroy(&a);
    }
#endif
#if FERRO_TSAN
    w->tsan_fiber = __tsan_get_current_fiber();
#endif
    (void)w;
}

static worker *worker_new(void) {
    worker *w = calloc(1, sizeof *w);
    if (w == NULL) fatal("out of memory");
    pthread_mutex_lock(&S.lock);
    w->next = S.workers;
    S.workers = w;
    pthread_mutex_unlock(&S.lock);
    return w;
}

static void *worker_thread(void *arg) {
    worker *w = arg;
    worker_init_sanitizers(w);
    worker_loop(w);
}

/* Starts one more worker. */
static void start_thread(void) {
    /* Before the thread exists, so it sees the flag. */
    ferro_atomic_store_release(&ferro_threads_started_flag, 1);
    worker *w = worker_new();
    pthread_attr_t a;
    pthread_t t;
    pthread_attr_init(&a);
    pthread_attr_setdetachstate(&a, PTHREAD_CREATE_DETACHED);
    if (pthread_create(&t, &a, worker_thread, w) != 0) fatal("cannot start a thread");
    pthread_attr_destroy(&a);
}

/* Whether the first goroutine has started the workers. Needs S.lock. */
static bool workers_started;

static int threads_from_env(void) {
    const char *s = getenv("FERRO_THREADS");
    if (s != NULL && *s != '\0') {
        char *end;
        long n = strtol(s, &end, 10);
        if (*end == '\0' && n > 0) return n > 1024 ? 1024 : (int)n;
    }
    long n = sysconf(_SC_NPROCESSORS_ONLN);
    return n < 1 ? 1 : n > 1024 ? 1024 : (int)n;
}

/* ----- goroutines --------------------------------------------------------- */

/* A goroutine on a fresh stack, not yet queued. */
static ferro_g *g_new(const char *loc) {
    char *slot = slot_alloc();
    if (slot == NULL) ferro_panic("out of memory for stacks", loc);
    ferro_g *g = (ferro_g *)(void *)(slot + FERRO_STACK_SIZE - RECORD_SIZE);
    memset(g, 0, sizeof *g);
#if FERRO_TSAN
    g->tsan_fiber = __tsan_create_fiber(0);
#endif
    g_init_stack(g);
    return g;
}

static void g_free(ferro_g *g) {
    g->live = false;
#if FERRO_TSAN
    __tsan_destroy_fiber(g->tsan_fiber);
#endif
    slot_free(g_slot(g), g->deep);
}

/* Gives `g` its number and queues it. */
static void g_start(ferro_g *g, bool is_main) {
    g->id = is_main ? 0 : (int64_t)ferro_atomic_add_relaxed(&next_id, 1);
    g->rand = ((uint64_t)g->id + 1) * 0x9E3779B97F4A7C15u ^ (uint64_t)(uintptr_t)g;
    if (g->rand == 0) g->rand = 1;
    g->live = true;
    pthread_mutex_lock(&S.lock);
    runq_push(g);
    bool wake = want_worker();
    pthread_mutex_unlock(&S.lock);
    wake_worker(wake);
}

static uint64_t next_rand(ferro_g *g) {
    uint64_t x = g->rand;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    g->rand = x;
    return x * 0x2545F4914F6CDD1Du;
}

int64_t ferro_goroutine_id(void) {
    uintptr_t sp = ferro_stack_pointer();
    return in_slot(sp) ? slot_g(sp)->id : -1;
}

/* ----- tasks -------------------------------------------------------------- */

struct ferro_task {
    uint64_t refs; /* the handle and the goroutine */
    uint64_t lock;
    bool done, joined;
    ferro_g *joiner;
    void (*drop)(void *);
    size_t size;
};

/* The result follows the task, aligned to 16. */
#define TASK_HEADER ((sizeof(ferro_task) + 15) / 16 * 16)

static void *task_result(ferro_task *t) { return (char *)t + TASK_HEADER; }

static void task_unref(ferro_task *t) {
    if (ferro_atomic_sub_release(&t->refs, 1) != 1) return;
    ferro_atomic_fence_acquire();
    if (t->done && !t->joined && t->drop != NULL) t->drop(task_result(t));
    ferro_free(t);
}

static void task_finish(ferro_task *t, worker *w) {
    spin_lock(&t->lock);
    t->done = true;
    ferro_g *joiner = t->joiner;
    spin_unlock(&t->lock);
    if (joiner != NULL) ready(joiner, w);
    task_unref(t);
}

ferro_task *ferro_go(void (*fn)(void *arg, void *result), void *arg, size_t result_size,
                     void (*drop_result)(void *result), const char *loc) {
    ferro_task *t = ferro_alloc(TASK_HEADER + result_size);
    memset(t, 0, sizeof *t);
    t->refs = 2;
    t->drop = drop_result;
    t->size = result_size;
    ferro_g *g = g_new(loc);
    g->fn = fn;
    g->arg = arg;
    g->task = t;
    pthread_mutex_lock(&S.lock);
    bool start = !workers_started;
    workers_started = true;
    pthread_mutex_unlock(&S.lock);
    if (start) {
        ferro_atomic_store_release(&ferro_threads_started_flag, 1);
        for (int i = 1; i < S.nprocs; i++) start_thread();
    }
    g_start(g, false);
    return t;
}

void ferro_task_join(ferro_task *t, void *out, const char *what, const char *loc) {
    ferro_g *g = cur_g();
    spin_lock(&t->lock);
    if (!t->done) {
        t->joiner = g;
        g->what = what;
        g->loc = loc;
        park(g, ACT_UNLOCK, &t->lock, 0);
    } else {
        spin_unlock(&t->lock);
    }
    t->joined = true;
    if (t->size > 0) memcpy(out, task_result(t), t->size);
    task_unref(t);
}

void ferro_task_release(ferro_task *t) { task_unref(t); }

static _Noreturn void main_returned(void);

/* Where a new goroutine starts, on its own stack. */
static void g_entry(void) {
    ferro_g *g = cur_g();
#if FERRO_ASAN
    __sanitizer_finish_switch_fiber(NULL, NULL, NULL);
#endif
    if (g->id == 0) {
        S.main_fn();
        main_returned();
    }
    g->fn(g->arg, g->task != NULL ? task_result(g->task) : NULL);
    ferro_free(g->arg);
    task_finish(g->task, g->worker);
    park(g, ACT_EXIT, NULL, 0);
    fatal("a goroutine ran after it ended");
}

/* ----- waiting in queues -------------------------------------------------- */

/* A `select` that waits on several channels. The first to claim it wins. */
typedef struct select_state {
    uint64_t done;
    int fired;
} select_state;

/* A goroutine waiting in a channel's or a mutex's queue. Lives on its
 * stack, and is only touched under the lock of that queue. */
struct ferro_waiter {
    ferro_g *g;
    void *elem; /* where the value comes from, or goes */
    waiter *prev, *next;
    select_state *sel; /* NULL unless in a `select` */
    waiter *wake_next;
    int index; /* the arm, in a `select` */
    bool queued;
    bool ok; /* whether a value came, or went */
};

typedef struct waitq {
    waiter *head, *tail;
} waitq;

static void wq_push(waitq *q, waiter *w) {
    w->next = NULL;
    w->prev = q->tail;
    if (q->tail != NULL) {
        q->tail->next = w;
    } else {
        q->head = w;
    }
    q->tail = w;
    w->queued = true;
}

static void wq_remove(waitq *q, waiter *w) {
    if (w->prev != NULL) {
        w->prev->next = w->next;
    } else {
        q->head = w->next;
    }
    if (w->next != NULL) {
        w->next->prev = w->prev;
    } else {
        q->tail = w->prev;
    }
    w->queued = false;
}

static waiter *wq_pop(waitq *q) {
    waiter *w = q->head;
    if (w != NULL) wq_remove(q, w);
    return w;
}

/* Whether the waker may wake `w`: false for a `select` that another
 * channel already woke. */
static bool claim(waiter *w) {
    return w->sel == NULL || ferro_atomic_cas_acquire(&w->sel->done, 0, 1);
}

/* ----- channels ----------------------------------------------------------- */

struct ferro_chan {
    uint64_t lock;
    uint64_t senders, receivers, refs; /* refs = senders + receivers */
    size_t size, cap;
    size_t head, len; /* the values waiting in `buf`, a ring */
    char *buf;
    void (*drop)(void *);
    bool closed;       /* the last sender is gone */
    bool no_receivers; /* the last receiver is gone */
    waitq recvq, sendq;
};

static void copy(void *to, const void *from, size_t n) {
    if (n > 0) memcpy(to, from, n);
}

static char *chan_at(ferro_chan *c, size_t i) {
    return c->buf + (c->head + i) % c->cap * c->size;
}

ferro_chan *ferro_chan_new(int64_t cap, size_t elem_size, void (*drop_elem)(void *elem),
                           const char *loc) {
    if (cap < 0) ferro_panic("channel capacity is negative", loc);
    ferro_chan *c = ferro_alloc(sizeof *c);
    memset(c, 0, sizeof *c);
    c->senders = c->receivers = 1;
    c->refs = 2;
    c->size = elem_size;
    c->cap = (size_t)cap;
    c->drop = drop_elem;
    if (cap > 0) {
        /* Too large a buffer fails as out of memory. */
        size_t bytes = elem_size != 0 && c->cap > SIZE_MAX / elem_size ? SIZE_MAX
                                                                       : c->cap * elem_size;
        c->buf = ferro_alloc(bytes);
    }
    return c;
}

/* Sends without waiting: 1 if `*elem` went in, 0 if every receiver is
 * gone, -1 if it must wait. `*wake` is a receiver to make runnable after
 * unlocking. Needs the channel's lock. */
static int send_locked(ferro_chan *c, const void *elem, ferro_g **wake) {
    *wake = NULL;
    if (c->no_receivers) return 0;
    waiter *r;
    while ((r = wq_pop(&c->recvq)) != NULL) {
        if (!claim(r)) continue;
        copy(r->elem, elem, c->size);
        r->ok = true;
        if (r->sel != NULL) r->sel->fired = r->index;
        *wake = r->g;
        return 1;
    }
    if (c->len < c->cap) {
        copy(chan_at(c, c->len), elem, c->size);
        c->len++;
        return 1;
    }
    return -1;
}

/* Receives without waiting: 1 if a value went to `*out`, 0 if the channel
 * is closed and empty, -1 if it must wait. Needs the channel's lock. */
static int recv_locked(ferro_chan *c, void *out, ferro_g **wake) {
    *wake = NULL;
    /* Senders wait only when the buffer is full. */
    waiter *s = wq_pop(&c->sendq);
    if (s != NULL) {
        if (c->cap == 0) {
            copy(out, s->elem, c->size);
        } else {
            copy(out, chan_at(c, 0), c->size);
            copy(chan_at(c, 0), s->elem, c->size); /* the new last value */
            c->head = (c->head + 1) % c->cap;
        }
        s->ok = true;
        *wake = s->g;
        return 1;
    }
    if (c->len > 0) {
        copy(out, chan_at(c, 0), c->size);
        c->head = (c->head + 1) % c->cap;
        c->len--;
        return 1;
    }
    return c->closed ? 0 : -1;
}

static void chan_send_now(ferro_chan *c, const void *elem, worker *w) {
    ferro_g *wake;
    spin_lock(&c->lock);
    send_locked(c, elem, &wake);
    spin_unlock(&c->lock);
    if (wake != NULL) ready(wake, w);
}

bool ferro_chan_send(ferro_chan *c, void *elem, const char *what, const char *loc) {
    ferro_g *g = cur_g();
    ferro_g *wake;
    spin_lock(&c->lock);
    int r = send_locked(c, elem, &wake);
    if (r >= 0) {
        spin_unlock(&c->lock);
        if (wake != NULL) ready(wake, g->worker);
        return r == 1;
    }
    waiter me;
    memset(&me, 0, sizeof me);
    me.g = g;
    me.elem = elem;
    wq_push(&c->sendq, &me);
    g->what = what;
    g->loc = loc;
    park(g, ACT_UNLOCK, &c->lock, 0);
    return me.ok;
}

bool ferro_chan_recv(ferro_chan *c, void *out, const char *what, const char *loc) {
    ferro_g *g = cur_g();
    ferro_g *wake;
    spin_lock(&c->lock);
    int r = recv_locked(c, out, &wake);
    if (r >= 0) {
        spin_unlock(&c->lock);
        if (wake != NULL) ready(wake, g->worker);
        return r == 1;
    }
    waiter me;
    memset(&me, 0, sizeof me);
    me.g = g;
    me.elem = out;
    wq_push(&c->recvq, &me);
    g->what = what;
    g->loc = loc;
    park(g, ACT_UNLOCK, &c->lock, 0);
    return me.ok;
}

void ferro_chan_clone_sender(ferro_chan *c) {
    ferro_atomic_add_relaxed(&c->senders, 1);
    ferro_atomic_add_relaxed(&c->refs, 1);
}

void ferro_chan_clone_receiver(ferro_chan *c) {
    ferro_atomic_add_relaxed(&c->receivers, 1);
    ferro_atomic_add_relaxed(&c->refs, 1);
}

/* Drops the `n` values from the `head`th slot of the buffer. */
static void drop_values(ferro_chan *c, size_t head, size_t n) {
    if (c->drop == NULL) return;
    for (size_t i = 0; i < n; i++) c->drop(c->buf + (head + i) % c->cap * c->size);
}

static void chan_unref(ferro_chan *c) {
    if (ferro_atomic_sub_release(&c->refs, 1) != 1) return;
    ferro_atomic_fence_acquire();
    drop_values(c, c->head, c->len);
    ferro_free(c->buf);
    ferro_free(c);
}

/* Takes every waiter out of `q` and returns those it may wake, with
 * `ok` false, linked by `wake_next`. Needs the channel's lock. */
static waiter *fail_all(waitq *q) {
    waiter *first = NULL, *last = NULL, *w;
    while ((w = wq_pop(q)) != NULL) {
        if (!claim(w)) continue;
        w->ok = false;
        if (w->sel != NULL) w->sel->fired = w->index;
        w->wake_next = NULL;
        if (last != NULL) {
            last->wake_next = w;
        } else {
            first = w;
        }
        last = w;
    }
    return first;
}

/* Wakes the waiters `fail_all` returned. Each is read before it is woken:
 * after that it may be gone. */
static void wake_list(waiter *w, worker *by) {
    while (w != NULL) {
        waiter *next = w->wake_next;
        ready(w->g, by);
        w = next;
    }
}

static void chan_release_sender(ferro_chan *c, worker *w) {
    if (ferro_atomic_sub_release(&c->senders, 1) == 1) {
        spin_lock(&c->lock);
        c->closed = true;
        waiter *list = fail_all(&c->recvq);
        spin_unlock(&c->lock);
        wake_list(list, w);
    }
    chan_unref(c);
}

static void chan_release_receiver(ferro_chan *c, worker *w) {
    if (ferro_atomic_sub_release(&c->receivers, 1) == 1) {
        spin_lock(&c->lock);
        c->no_receivers = true;
        waiter *list = fail_all(&c->sendq);
        /* Nobody can receive these now. Sends fail from here on, so the
         * buffer stays as it is while they are dropped, without the lock:
         * a value's drop may use this channel. */
        size_t head = c->head, n = c->len;
        c->len = 0;
        spin_unlock(&c->lock);
        wake_list(list, w);
        drop_values(c, head, n);
    }
    chan_unref(c);
}

void ferro_chan_release_sender(ferro_chan *c) { chan_release_sender(c, cur_g()->worker); }

void ferro_chan_release_receiver(ferro_chan *c) { chan_release_receiver(c, cur_g()->worker); }

/* ----- select ------------------------------------------------------------- */

static void lock_all(uint64_t **locks, int n) {
    for (int i = 0; i < n; i++) spin_lock(locks[i]);
}

static void unlock_all(uint64_t **locks, int n) {
    for (int i = 0; i < n; i++) spin_unlock(locks[i]);
}

int ferro_select(ferro_select_arm *arms, int n, bool has_default, const char *what,
                 const char *loc) {
    ferro_g *g = cur_g();
    if (n <= 0) {
        if (has_default) return -1;
        g->what = what;
        g->loc = loc;
        park(g, ACT_NONE, NULL, 0); /* for good: nothing can wake it */
        fatal("a select without arms woke up");
    }
    enum { SMALL = 8 };
    waiter small_waiters[SMALL];
    uint64_t *small_locks[SMALL];
    int small_order[SMALL];
    waiter *ws = small_waiters;
    uint64_t **locks = small_locks;
    int *order = small_order;
    void *heap = NULL;
    if (n > SMALL) {
        size_t un = (size_t)n;
        heap = ferro_alloc(un * (sizeof(waiter) + sizeof(uint64_t *) + sizeof(int)));
        ws = heap;
        locks = (uint64_t **)(void *)(ws + un);
        order = (int *)(void *)(locks + un);
    }
    /* The order to look at the arms in: random, so none is preferred. */
    for (int i = 0; i < n; i++) order[i] = i;
    for (int i = n - 1; i > 0; i--) {
        int j = (int)(next_rand(g) % (uint64_t)(i + 1));
        int t = order[i];
        order[i] = order[j];
        order[j] = t;
    }
    /* The channels' locks, in address order, each once. */
    int nl = 0;
    for (int i = 0; i < n; i++) {
        uint64_t *l = &arms[i].chan->lock;
        int k = nl;
        while (k > 0 && (uintptr_t)locks[k - 1] > (uintptr_t)l) k--;
        if (k > 0 && locks[k - 1] == l) continue;
        memmove(locks + k + 1, locks + k, (size_t)(nl - k) * sizeof *locks);
        locks[k] = l;
        nl++;
    }
    lock_all(locks, nl);
    for (int k = 0; k < n; k++) {
        int i = order[k];
        ferro_g *wake;
        int r = recv_locked(arms[i].chan, arms[i].out, &wake);
        if (r >= 0) {
            arms[i].ok = r == 1;
            unlock_all(locks, nl);
            if (wake != NULL) ready(wake, g->worker);
            ferro_free(heap);
            return i;
        }
    }
    if (has_default) {
        unlock_all(locks, nl);
        ferro_free(heap);
        return -1;
    }
    select_state sel = {0, -1};
    for (int i = 0; i < n; i++) {
        memset(&ws[i], 0, sizeof ws[i]);
        ws[i].g = g;
        ws[i].elem = arms[i].out;
        ws[i].sel = &sel;
        ws[i].index = i;
        wq_push(&arms[i].chan->recvq, &ws[i]);
    }
    g->what = what;
    g->loc = loc;
    park(g, ACT_UNLOCK_N, locks, nl);
    /* Woken by one arm. Take the others out of their queues. */
    lock_all(locks, nl);
    for (int i = 0; i < n; i++) {
        if (ws[i].queued) wq_remove(&arms[i].chan->recvq, &ws[i]);
    }
    unlock_all(locks, nl);
    int fired = sel.fired;
    arms[fired].ok = ws[fired].ok;
    ferro_free(heap);
    return fired;
}

/* ----- mutexes ------------------------------------------------------------ */

void ferro_mutex_init(ferro_mutex *m) { memset(m, 0, sizeof *m); }

void ferro_mutex_lock(ferro_mutex *m, const char *what, const char *loc) {
    ferro_g *g = cur_g();
    spin_lock(&m->lock);
    if (m->owner == NULL) {
        m->owner = g;
        spin_unlock(&m->lock);
        return;
    }
    if (m->owner == g) {
        spin_unlock(&m->lock);
        ferro_panic("mutex already locked by this goroutine", loc);
    }
    waiter me;
    memset(&me, 0, sizeof me);
    me.g = g;
    waitq q = {m->head, m->tail};
    wq_push(&q, &me);
    m->head = q.head;
    m->tail = q.tail;
    g->what = what;
    g->loc = loc;
    /* `ferro_mutex_unlock` makes this goroutine the owner. */
    park(g, ACT_UNLOCK, &m->lock, 0);
}

void ferro_mutex_unlock(ferro_mutex *m) {
    ferro_g *g = cur_g();
    spin_lock(&m->lock);
    waitq q = {m->head, m->tail};
    waiter *w = wq_pop(&q);
    m->head = q.head;
    m->tail = q.tail;
    ferro_g *next = w != NULL ? w->g : NULL;
    m->owner = next;
    spin_unlock(&m->lock);
    if (next != NULL) ready(next, g->worker);
}

/* ----- time --------------------------------------------------------------- */

int64_t ferro_now_ms(void) { return now_ns() / 1000000; }

void ferro_sleep_ms(int64_t ms) {
    ferro_g *g = cur_g();
    if (ms <= 0) {
        park(g, ACT_YIELD, NULL, 0);
        return;
    }
    spin_lock(&T.lock);
    timer_add(deadline_after(ms), g, NULL);
    park(g, ACT_SLEEP, NULL, 0);
}

ferro_chan *ferro_after_ms(int64_t ms) {
    worker *w = cur_g()->worker;
    ferro_chan *c = ferro_chan_new(1, sizeof(ferro_unit), NULL, "<runtime>");
    if (ms <= 0) {
        ferro_unit unit = 0;
        chan_send_now(c, &unit, w);
        chan_release_sender(c, w);
        return c;
    }
    spin_lock(&T.lock);
    timer_add(deadline_after(ms), NULL, c);
    spin_unlock(&T.lock);
    pthread_mutex_lock(&S.lock);
    bool wake = want_worker();
    pthread_mutex_unlock(&S.lock);
    wake_worker(wake);
    return c;
}

/* ----- blocking calls ----------------------------------------------------- */

void ferro_block_enter(void) {
    worker *w = cur_g()->worker;
    pthread_mutex_lock(&S.lock);
    S.nrunning--;
    S.nblocking++;
    w->blocking = true;
    if (w->runnext != NULL) {
        runq_push(w->runnext);
        w->runnext = NULL;
        S.nrunnext--;
    }
    if (S.nshare_wait > 0) pthread_cond_signal(&S.share);
    /* Some thread must take this one's share. Before the first goroutine,
     * nothing else can run, unless a timer is due to send. */
    bool need = false, wake = false;
    if (S.nidle > 0) {
        wake = want_worker();
    } else {
        need = workers_started || S.runq_head != NULL || timers_pending();
    }
    pthread_mutex_unlock(&S.lock);
    wake_worker(wake);
    if (need) start_thread();
}

void ferro_block_exit(void) {
    worker *w = cur_g()->worker;
    pthread_mutex_lock(&S.lock);
    while (S.nrunning >= S.nprocs) {
        S.nshare_wait++;
        pthread_cond_wait(&S.share, &S.lock);
        S.nshare_wait--;
    }
    S.nblocking--;
    S.nrunning++;
    w->blocking = false;
    bool wake = S.runq_head != NULL && S.nrunning < S.nprocs && want_worker();
    pthread_mutex_unlock(&S.lock);
    wake_worker(wake);
}

/* ----- ending ------------------------------------------------------------- */

/* Whether this is the first thing to end the program. */
static bool claim_ending(void) { return ferro_atomic_cas_acquire(&ending, 0, 1); }

/* Holds stdout, so that no other line starts, and flushes it. */
static void stop_stdout(void) {
    flockfile(stdout);
    fflush(stdout);
}

static _Noreturn void main_returned(void) {
    if (!claim_ending()) lose();
    stop_stdout();
    _Exit(0);
}

void ferro_sched_panic_claim(void) {
    if (!claim_ending()) lose();
    stop_stdout();
}

void ferro_stack_overflow(const char *loc) { ferro_panic("stack overflow", loc); }

void ferro_stack_deep(uintptr_t height, uintptr_t frame, const char *loc) {
    if (height < FERRO_STACK_RESERVE + frame) ferro_stack_overflow(loc);
    cur_g()->deep = true;
}

/* The report lists at most this many goroutines. */
#define REPORT_MAX 20

static int compare_ids(const void *a, const void *b) {
    int64_t x = (*(ferro_g *const *)a)->id, y = (*(ferro_g *const *)b)->id;
    return (x > y) - (x < y);
}

/* Every live goroutine, in the order they started, in a new array. Every
 * goroutine waits, so their records stay as they are. */
static ferro_g **live_goroutines(size_t *n) {
    size_t len = 0, cap = 64;
    ferro_g **list = malloc(cap * sizeof *list);
    if (list == NULL) fatal("out of memory");
    pthread_mutex_lock(&stack_lock);
    for (uint64_t i = 0; i < nareas; i++) {
        char *end = i + 1 == nareas ? area_next : areas[i] + (size_t)AREA_SLOTS * FERRO_STACK_SIZE;
        for (char *slot = areas[i]; slot < end; slot += FERRO_STACK_SIZE) {
            ferro_g *g = slot_g((uintptr_t)slot);
            if (!g->live) continue;
            if (len == cap) {
                cap *= 2;
                ferro_g **grown = realloc(list, cap * sizeof *list);
                if (grown == NULL) fatal("out of memory");
                list = grown;
            }
            list[len++] = g;
        }
    }
    pthread_mutex_unlock(&stack_lock);
    qsort(list, len, sizeof *list, compare_ids);
    *n = len;
    return list;
}

static _Noreturn void report_deadlock(void) {
    if (!claim_ending()) lose();
    stop_stdout();
    flockfile(stderr);
    size_t total;
    ferro_g **list = live_goroutines(&total);
    int n = total < REPORT_MAX ? (int)total : REPORT_MAX;
    char names[REPORT_MAX][40];
    int name_width = 0, what_width = 0;
    for (int i = 0; i < n; i++) {
        int len;
        if (list[i]->id == 0) {
            len = snprintf(names[i], sizeof names[i], "goroutine 0 (main)");
        } else {
            len = snprintf(names[i], sizeof names[i], "goroutine %" PRId64, list[i]->id);
        }
        if (len > name_width) name_width = len;
        const char *what = list[i]->what != NULL ? list[i]->what : "?";
        if ((int)strlen(what) > what_width) what_width = (int)strlen(what);
    }
    fputs("deadlock: every goroutine is waiting\n", stderr);
    for (int i = 0; i < n; i++) {
        const char *what = list[i]->what != NULL ? list[i]->what : "?";
        const char *loc = list[i]->loc != NULL ? list[i]->loc : "?";
        fprintf(stderr, "  %-*s  %-*s at %s\n", name_width, names[i], what_width, what, loc);
    }
    if (total > (size_t)n) fprintf(stderr, "  and %zu more\n", total - (size_t)n);
    fflush(stderr);
    _Exit(101);
}

/* ----- starting ----------------------------------------------------------- */

int ferro_sched_main(void (*main_fn)(void)) {
    pthread_condattr_t a;
    pthread_condattr_init(&a);
    pthread_condattr_setclock(&a, CLOCK_MONOTONIC);
    pthread_cond_init(&S.work, &a);
    pthread_cond_init(&S.share, &a);
    pthread_condattr_destroy(&a);
    S.nprocs = threads_from_env();
    S.main_fn = main_fn;
    worker *w = worker_new();
    worker_init_sanitizers(w);
    ferro_g *g = g_new("<runtime>");
    g_start(g, true);
    worker_loop(w);
}
