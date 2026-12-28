// Floating point: escape times over a grid of the Mandelbrot set.
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

static int64_t escape(double cr, double ci, int64_t limit) {
    double x = 0.0;
    double y = 0.0;
    int64_t i = 0;
    while (i < limit && x * x + y * y <= 4.0) {
        double t = x * x - y * y + cr;
        y = 2.0 * x * y + ci;
        x = t;
        i += 1;
    }
    return i;
}

int main(void) {
    int64_t n = 700;
    int64_t total = 0;
    for (int64_t row = 0; row < n; row++) {
        for (int64_t col = 0; col < n; col++) {
            double cr = 3.0 * (double)col / (double)n - 2.0;
            double ci = 2.0 * (double)row / (double)n - 1.0;
            total += escape(cr, ci, 400);
        }
    }
    printf("%" PRId64 "\n", total);
}
