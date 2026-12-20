#include "ferro_rt.h"

#include <inttypes.h>
#include <stdlib.h>

void ferro_panic(const char *msg, const char *loc) {
    fflush(stdout);
    fprintf(stderr, "panic at %s: %s\n", loc, msg);
    exit(101);
}

void ferro_write_str(FILE *f, const char *s, size_t len) { fwrite(s, 1, len, f); }

void ferro_write_i64(FILE *f, int64_t v) { fprintf(f, "%" PRId64, v); }

void ferro_write_bool(FILE *f, bool v) { fputs(v ? "true" : "false", f); }

void ferro_write_newline(FILE *f) { fputc('\n', f); }
