// Nested arrays: multiplies two square matrices of floats.
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static void *allocate(size_t size) {
    void *p = malloc(size);
    if (!p) abort();
    return p;
}

static double **matrix(size_t n, size_t seed) {
    double **m = allocate(n * sizeof *m);
    for (size_t i = 0; i < n; i++) {
        m[i] = allocate(n * sizeof *m[i]);
        for (size_t j = 0; j < n; j++) {
            m[i][j] = (double)((i * seed + j) % 10);
        }
    }
    return m;
}

static double **multiply(double **a, double **b, size_t n) {
    double **c = allocate(n * sizeof *c);
    for (size_t i = 0; i < n; i++) {
        c[i] = allocate(n * sizeof *c[i]);
        for (size_t j = 0; j < n; j++) {
            double sum = 0.0;
            for (size_t k = 0; k < n; k++) {
                sum += a[i][k] * b[k][j];
            }
            c[i][j] = sum;
        }
    }
    return c;
}

static void release(double **m, size_t n) {
    for (size_t i = 0; i < n; i++) free(m[i]);
    free(m);
}

int main(void) {
    size_t n = 450;
    double **a = matrix(n, 3);
    double **b = matrix(n, 7);
    double **c = multiply(a, b, n);
    double trace = 0.0;
    for (size_t i = 0; i < n; i++) {
        trace += c[i][i];
    }
    printf("%" PRId64 "\n", (int64_t)trace);
    release(a, n);
    release(b, n);
    release(c, n);
}
