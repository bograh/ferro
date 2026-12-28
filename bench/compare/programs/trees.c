// Allocation: builds, walks and frees many small binary trees.
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct Tree {
    struct Tree *left;
    struct Tree *right;
} Tree;

static Tree *build(int64_t depth) {
    Tree *t = malloc(sizeof *t);
    if (!t) abort();
    t->left = depth == 0 ? NULL : build(depth - 1);
    t->right = depth == 0 ? NULL : build(depth - 1);
    return t;
}

static int64_t count(const Tree *t) {
    int64_t n = 1;
    if (t->left) {
        n += count(t->left);
    }
    if (t->right) {
        n += count(t->right);
    }
    return n;
}

static void release(Tree *t) {
    if (!t) return;
    release(t->left);
    release(t->right);
    free(t);
}

int main(void) {
    Tree *keep = build(18);
    int64_t total = 0;
    for (int i = 0; i < 2000; i++) {
        Tree *t = build(10);
        total += count(t);
        release(t);
    }
    printf("%" PRId64 " %" PRId64 "\n", total, count(keep));
    release(keep);
}
