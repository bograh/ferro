// Sorting with a function that compares: numbers, then records by a key
// that repeats, with equal ones left in order.
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct {
    int64_t key;
    int64_t id;
} Rec;

static int64_t next(int64_t seed) {
    return (seed * 1103515245 + 12345) % 2147483648;
}

static int by_number(const void *pa, const void *pb) {
    int64_t a = *(const int64_t *)pa;
    int64_t b = *(const int64_t *)pb;
    return (a > b) - (a < b);
}

// `qsort` doesn't promise to keep equal items in order, so `id` decides.
static int by_key(const void *pa, const void *pb) {
    const Rec *a = pa;
    const Rec *b = pb;
    if (a->key != b->key) {
        return a->key < b->key ? -1 : 1;
    }
    return (a->id > b->id) - (a->id < b->id);
}

int main(void) {
    size_t n = 400000;
    int64_t seed = 42;
    int64_t *nums = malloc(n * sizeof *nums);
    Rec *recs = malloc(n * sizeof *recs);
    if (!nums || !recs) abort();
    for (size_t i = 0; i < n; i++) {
        seed = next(seed);
        nums[i] = seed;
        recs[i] = (Rec){.key = seed / 65536 % 1000, .id = (int64_t)i};
    }
    qsort(nums, n, sizeof *nums, by_number);
    qsort(recs, n, sizeof *recs, by_key);

    int64_t sum = 0;
    for (size_t i = 0; i < n; i++) {
        sum = (sum * 31 + nums[i] + recs[i].id) % 1000000007;
    }
    printf("%" PRId64 "\n", sum);
    free(nums);
    free(recs);
}
