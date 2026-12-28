// Text: splits lines into words and parses each one as a number.
#include <ctype.h>
#include <errno.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

// The words are parsed where they are: `strtoll` stops at a space.
static bool sum(const char *line, int64_t *total) {
    *total = 0;
    for (;;) {
        while (isspace((unsigned char)*line)) {
            line++;
        }
        if (*line == '\0') {
            return true;
        }
        char *end;
        errno = 0;
        long long n = strtoll(line, &end, 10);
        if (end == line || errno != 0 || (*end != '\0' && !isspace((unsigned char)*end))) {
            return false;
        }
        *total += n;
        line = end;
    }
}

int main(void) {
    const char *lines[] = {
        "4 8 15 16 23 42 108 1024 -7 99",
        "3 1 4 1 5 9 2 6 5 35",
        "1000000 -250000 12 7 88 -3 41 60 71 5",
    };
    int64_t total = 0;
    for (int i = 0; i < 200000; i++) {
        for (size_t l = 0; l < sizeof lines / sizeof lines[0]; l++) {
            int64_t n;
            if (sum(lines[l], &n)) {
                total += n;
            } else {
                puts("not a number");
            }
        }
    }
    printf("%" PRId64 "\n", total);
}
