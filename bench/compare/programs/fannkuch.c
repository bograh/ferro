// Integers and indexing: the fannkuch pancake-flipping puzzle.
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static int64_t flips(const int64_t *perm, int64_t *scratch, int64_t n) {
    for (int64_t i = 0; i < n; i++) {
        scratch[i] = perm[i];
    }
    int64_t count = 0;
    while (scratch[0] != 0) {
        int64_t lo = 0;
        int64_t hi = scratch[0];
        while (lo < hi) {
            int64_t t = scratch[lo];
            scratch[lo] = scratch[hi];
            scratch[hi] = t;
            lo += 1;
            hi -= 1;
        }
        count += 1;
    }
    return count;
}

int main(void) {
    int64_t n = 10;
    int64_t *perm = malloc((size_t)n * sizeof *perm);
    int64_t *scratch = calloc((size_t)n, sizeof *scratch);
    int64_t *counts = calloc((size_t)n, sizeof *counts);
    if (!perm || !scratch || !counts) abort();
    for (int64_t i = 0; i < n; i++) {
        perm[i] = i;
    }
    int64_t most = 0;
    int64_t checksum = 0;
    int64_t index = 0;
    for (;;) {
        int64_t f = flips(perm, scratch, n);
        if (f > most) {
            most = f;
        }
        if (index % 2 == 0) {
            checksum += f;
        } else {
            checksum -= f;
        }
        index += 1;
        // The next permutation: rotate longer and longer prefixes.
        int64_t r = 1;
        while (r < n) {
            int64_t first = perm[0];
            for (int64_t i = 0; i < r; i++) {
                perm[i] = perm[i + 1];
            }
            perm[r] = first;
            counts[r] += 1;
            if (counts[r] <= r) {
                break;
            }
            counts[r] = 0;
            r += 1;
        }
        if (r == n) {
            break;
        }
    }
    printf("%" PRId64 " %" PRId64 "\n", checksum, most);
    free(perm);
    free(scratch);
    free(counts);
}
