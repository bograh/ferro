/* Ferro runtime: goroutines, channels, mutexes and timers.
 *
 * Only programs that use goroutines get this. Their generated C has the
 * line `#define FERRO_SCHED 1`; the driver sees it, compiles
 * `ferro_sched.c` with the program, passes `-DFERRO_SCHED=1` to every file
 * and links with `-lpthread`. `ferro_rt.h` includes this header in those
 * builds only, so a program without goroutines is built as before.
 *
 * Linux on x86-64 only. Works with gcc, clang and tcc 0.9.27, which has no
 * `_Atomic`, no `<stdatomic.h>` and no thread-local variables. The runtime
 * uses none of these.
 *
 * How generated code uses it:
 *
 *   - `main` hands over to the scheduler, which runs the program's main
 *     function as goroutine 0, on a stack of its own:
 *
 *         int main(void) { return ferro_sched_main(ferro_main); }
 *
 *   - Every function starts with `FERRO_STACK_CHECK(loc)`, or
 *     `FERRO_STACK_CHECK_FRAME(size, loc)` when its locals may be large;
 *     all but C's `main`, which runs on the thread's own stack.
 *
 *   - Every blocking call takes `what` and `loc`: what the source says,
 *     such as "rx.recv()", and its position, "main.fe:12:9". The deadlock
 *     report shows them. Both must be string literals or otherwise live
 *     for the whole program.
 *
 * Everything here is called from goroutine code, never from a signal
 * handler. Goroutines run until they wait; nothing interrupts them. */
#ifndef FERRO_SCHED_H
#define FERRO_SCHED_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* ----- sanitizers --------------------------------------------------------- */

#if defined(__SANITIZE_ADDRESS__)
#define FERRO_ASAN 1
#endif
#if defined(__SANITIZE_THREAD__)
#define FERRO_TSAN 1
#endif
#if defined(__has_feature)
#if __has_feature(address_sanitizer)
#ifndef FERRO_ASAN
#define FERRO_ASAN 1
#endif
#endif
#if __has_feature(thread_sanitizer)
#ifndef FERRO_TSAN
#define FERRO_TSAN 1
#endif
#endif
#endif
#ifndef FERRO_ASAN
#define FERRO_ASAN 0
#endif
#ifndef FERRO_TSAN
#define FERRO_TSAN 0
#endif

/* ----- atomics ---------------------------------------------------------------
 * On 64-bit words. gcc and clang use their built-ins; tcc uses a few lines
 * of assembly, which on x86-64 give the same orderings: every `lock`
 * instruction is a full barrier, and plain loads and stores already have
 * acquire and release order. The empty `asm` with a "memory" clobber keeps
 * the C compiler from moving memory accesses across it.
 *
 * For `Rc` counts (spec section 4.1):
 *   clone:          ferro_atomic_add_relaxed(count, 1)
 *   drop:           if (ferro_atomic_sub_release(count, 1) == 1) {
 *                       ferro_atomic_fence_acquire(); ...drop the value...
 *                   }
 *   Rc.try_unwrap:  ferro_atomic_cas_acquire(count, 1, 0)
 *   Rc.count:       ferro_atomic_load_acquire(count)
 * and only once `ferro_threads_started()`; before that, plain arithmetic. */

#if defined(__TINYC__)
#define FERRO_COMPILER_BARRIER() __asm__ volatile("" : : : "memory")

/* Adds `v` and returns the value before. */
static inline uint64_t ferro_atomic_add_relaxed(uint64_t *p, uint64_t v) {
    __asm__ volatile("lock xaddq %0, %1" : "+r"(v), "+m"(*p) : : "memory");
    return v;
}
/* Subtracts `v` and returns the value before. */
static inline uint64_t ferro_atomic_sub_release(uint64_t *p, uint64_t v) {
    v = (uint64_t)0 - v;
    __asm__ volatile("lock xaddq %0, %1" : "+r"(v), "+m"(*p) : : "memory");
    return v;
}
static inline void ferro_atomic_fence_acquire(void) { FERRO_COMPILER_BARRIER(); }
static inline uint64_t ferro_atomic_load_acquire(const uint64_t *p) {
    uint64_t v = *(const volatile uint64_t *)p;
    FERRO_COMPILER_BARRIER();
    return v;
}
static inline uint64_t ferro_atomic_load_relaxed(const uint64_t *p) {
    return *(const volatile uint64_t *)p;
}
static inline void ferro_atomic_store_release(uint64_t *p, uint64_t v) {
    FERRO_COMPILER_BARRIER();
    *(volatile uint64_t *)p = v;
}
/* Stores `v` and returns the value before. */
static inline uint64_t ferro_atomic_exchange_acquire(uint64_t *p, uint64_t v) {
    __asm__ volatile("xchgq %0, %1" : "+r"(v), "+m"(*p) : : "memory");
    return v;
}
/* Replaces `expected` with `desired`; returns whether it did. */
static inline bool ferro_atomic_cas_acquire(uint64_t *p, uint64_t expected, uint64_t desired) {
    uint64_t before;
    __asm__ volatile("lock cmpxchgq %2, %1"
                     : "=a"(before), "+m"(*p)
                     : "r"(desired), "0"(expected)
                     : "memory");
    return before == expected;
}
#else
static inline uint64_t ferro_atomic_add_relaxed(uint64_t *p, uint64_t v) {
    return __atomic_fetch_add(p, v, __ATOMIC_RELAXED);
}
/* ThreadSanitizer doesn't understand a lone fence, so under it the
 * subtraction itself acquires as well. */
static inline uint64_t ferro_atomic_sub_release(uint64_t *p, uint64_t v) {
#if FERRO_TSAN
    return __atomic_fetch_sub(p, v, __ATOMIC_ACQ_REL);
#else
    return __atomic_fetch_sub(p, v, __ATOMIC_RELEASE);
#endif
}
static inline void ferro_atomic_fence_acquire(void) {
#if !FERRO_TSAN
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
#endif
}
static inline uint64_t ferro_atomic_load_acquire(const uint64_t *p) {
    return __atomic_load_n(p, __ATOMIC_ACQUIRE);
}
static inline uint64_t ferro_atomic_load_relaxed(const uint64_t *p) {
    return __atomic_load_n(p, __ATOMIC_RELAXED);
}
static inline void ferro_atomic_store_release(uint64_t *p, uint64_t v) {
    __atomic_store_n(p, v, __ATOMIC_RELEASE);
}
static inline uint64_t ferro_atomic_exchange_acquire(uint64_t *p, uint64_t v) {
    return __atomic_exchange_n(p, v, __ATOMIC_ACQUIRE);
}
static inline bool ferro_atomic_cas_acquire(uint64_t *p, uint64_t expected, uint64_t desired) {
    return __atomic_compare_exchange_n(p, &expected, desired, false, __ATOMIC_ACQUIRE,
                                       __ATOMIC_RELAXED);
}
#endif

/* Set by the first `ferro_go`, before it starts a thread, and never
 * cleared. Until then the program has one thread. */
extern uint64_t ferro_threads_started_flag;
static inline bool ferro_threads_started(void) {
    return ferro_atomic_load_relaxed(&ferro_threads_started_flag) != 0;
}

/* ----- stacks ----------------------------------------------------------------
 * Each goroutine, `main` included, runs on a slot of FERRO_STACK_SIZE
 * bytes, aligned to its size. Only the pages it touches take memory. The
 * goroutine's record is at the top of the slot and its stack grows down
 * from there; the lowest FERRO_STACK_RESERVE bytes are left for the C
 * library. There is no guard page: functions check the stack pointer. */
#define FERRO_STACK_SIZE ((uintptr_t)8 << 20)
#define FERRO_STACK_RESERVE ((uintptr_t)64 << 10)
/* A free slot keeps this much of the top of its stack in memory. */
#define FERRO_STACK_KEEP ((uintptr_t)64 << 10)

static inline uintptr_t ferro_stack_pointer(void) {
    uintptr_t sp;
    __asm__ volatile("movq %%rsp, %0" : "=r"(sp));
    return sp;
}

/* Panics with "stack overflow". */
_Noreturn void ferro_stack_overflow(const char *loc);

/* The checks below call this once the stack goes below the part a free
 * slot keeps: `height` is where the frame starts, above the slot's base,
 * and `frame` its size. It panics with "stack overflow" if the frame
 * reaches into the lowest FERRO_STACK_RESERVE bytes, and otherwise notes
 * that the slot must give memory back when it is free. */
void ferro_stack_deep(uintptr_t height, uintptr_t frame, const char *loc);

/* At the start of a function: panics if the stack pointer is less than
 * FERRO_STACK_RESERVE above the base of its slot. The slot is aligned, so
 * the low bits of the stack pointer are its height above the base. It is
 * one comparison while the stack is in the kept part. */
#define FERRO_STACK_CHECK(loc)                                                    \
    do {                                                                          \
        uintptr_t ferro_height_ = ferro_stack_pointer() & (FERRO_STACK_SIZE - 1); \
        if (ferro_height_ < FERRO_STACK_SIZE - FERRO_STACK_KEEP)                  \
            ferro_stack_deep(ferro_height_, 0, loc);                              \
    } while (0)

/* The same for a function whose locals may take `frame` bytes or more. It
 * measures from the frame address, which is above the locals, so a frame
 * that reaches below the slot is caught before it is written. Such a
 * function must not be inlined, which could make its frame larger than
 * `frame`. The driver turns off gcc's stack clash protection in these
 * builds: it touches every page of a large frame before this check. */
#define FERRO_STACK_CHECK_FRAME(frame, loc)                                         \
    do {                                                                            \
        uintptr_t ferro_height_ =                                                   \
            (uintptr_t)__builtin_frame_address(0) & (FERRO_STACK_SIZE - 1);         \
        if (ferro_height_ < FERRO_STACK_SIZE - FERRO_STACK_KEEP + (uintptr_t)(frame)) \
            ferro_stack_deep(ferro_height_, (uintptr_t)(frame), loc);               \
    } while (0)

/* ----- starting and ending ------------------------------------------------ */

/* Runs `main_fn` as goroutine 0 and never returns. When `main_fn` returns,
 * the program ends with status 0 at once, whatever the other goroutines
 * do: stdout is locked, so no line is cut, and flushed. Reads
 * FERRO_THREADS, the number of threads that run goroutines; the default is
 * the number of cores. */
int ferro_sched_main(void (*main_fn)(void));

/* The number of the running goroutine: 0 for `main`, then 1, 2, ... in
 * the order they start. -1 outside a goroutine. */
int64_t ferro_goroutine_id(void);

/* Called by the panics of `ferro_rt.c` just before they print. The first
 * panic wins: it returns with stdout locked, so no other line is printed
 * after its own. A panic that comes later, in any goroutine, stops its
 * thread for good. */
void ferro_sched_panic_claim(void);

/* ----- goroutines and tasks ----------------------------------------------- */

typedef struct ferro_task ferro_task;

/* `go`: starts a goroutine that calls `fn(arg, result)`. `arg` holds what
 * it is given; it is allocated with `ferro_alloc` (or is NULL), belongs to
 * the goroutine, and is freed with `ferro_free` after `fn` returns. `fn`
 * writes its result, `result_size` bytes, to `result`. Returns the task,
 * with one handle. `drop_result` (or NULL) drops a result that nobody
 * joined. Panics if there is no memory for a stack. */
ferro_task *ferro_go(void (*fn)(void *arg, void *result), void *arg, size_t result_size,
                     void (*drop_result)(void *result), const char *loc);
/* `t.join()`: waits for the goroutine to end, copies its result to `out`,
 * and releases the handle. */
void ferro_task_join(ferro_task *t, void *out, const char *what, const char *loc);
/* Drops the handle without joining. The goroutine goes on alone. */
void ferro_task_release(ferro_task *t);

/* ----- channels --------------------------------------------------------------
 * A channel of values of `elem_size` bytes, which are copied in and out
 * with memcpy. Handles are counted: senders and receivers separately. When
 * the last sender is released, receivers get what is left and then
 * "closed". When the last receiver is released, senders get "no
 * receivers", and the values left in the channel are dropped. Any number
 * of goroutines may send and receive at once. */
typedef struct ferro_chan ferro_chan;

/* `chan[T](cap)`: a channel with one sender and one receiver handle, both
 * this pointer. Capacity 0 makes each send wait for a receiver. Panics if
 * `cap` is negative. `drop_elem` (or NULL) drops a value that nobody
 * received. */
ferro_chan *ferro_chan_new(int64_t cap, size_t elem_size, void (*drop_elem)(void *elem),
                           const char *loc);
void ferro_chan_clone_sender(ferro_chan *c);
void ferro_chan_clone_receiver(ferro_chan *c);
void ferro_chan_release_sender(ferro_chan *c);
void ferro_chan_release_receiver(ferro_chan *c);
/* `tx.send(v)`: waits for room, or for a receiver, and moves `*elem` in;
 * returns true. Returns false, leaving `*elem` to the caller, when every
 * receiver is gone. */
bool ferro_chan_send(ferro_chan *c, void *elem, const char *what, const char *loc);
/* `rx.recv()`: waits for a value and moves it to `*out`; returns true.
 * Returns false once every sender is gone and nothing is left. */
bool ferro_chan_recv(ferro_chan *c, void *out, const char *what, const char *loc);

/* One arm of a `select`: receive from `chan` into `*out`. `ok` is set to
 * what `ferro_chan_recv` would have returned. */
typedef struct ferro_select_arm {
    ferro_chan *chan;
    void *out;
    bool ok;
} ferro_select_arm;
/* `select`: receives on one of the `n` arms and returns its index. When
 * several are ready, one is picked at random. With `has_default`, returns
 * -1 if none is ready; otherwise waits. */
int ferro_select(ferro_select_arm *arms, int n, bool has_default, const char *what,
                 const char *loc);

/* ----- mutexes ---------------------------------------------------------------
 * A mutex of goroutines: one that waits lets others run. Held by a
 * goroutine, not a thread. Zero-initialized memory is an unlocked mutex.
 * The fields are the runtime's. */
struct ferro_waiter;
typedef struct ferro_mutex {
    uint64_t lock;
    void *owner;
    struct ferro_waiter *head, *tail;
} ferro_mutex;

void ferro_mutex_init(ferro_mutex *m);
/* Waits for `m`. Panics with "mutex already locked by this goroutine" if
 * the running goroutine holds it. */
void ferro_mutex_lock(ferro_mutex *m, const char *what, const char *loc);
/* Lets go of `m`, which the running goroutine holds. The longest waiter
 * gets it next. */
void ferro_mutex_unlock(ferro_mutex *m);

/* ----- time --------------------------------------------------------------- */

/* Waits `ms` milliseconds while other goroutines run. */
void ferro_sleep_ms(int64_t ms);
/* A channel of `ferro_unit` that gets one value after `ms` milliseconds,
 * and is closed after it. Returns its only receiver handle. */
ferro_chan *ferro_after_ms(int64_t ms);
/* Milliseconds on a clock that never goes back. */
int64_t ferro_now_ms(void);

/* ----- blocking calls --------------------------------------------------------
 * Around a call that may block the thread, such as reading stdin: the
 * thread hands its share of the goroutines to another thread until the
 * call returns. No other runtime function may be called in between. */
void ferro_block_enter(void);
void ferro_block_exit(void);

#endif
