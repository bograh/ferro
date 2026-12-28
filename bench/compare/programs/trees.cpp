// Allocation: builds, walks and frees many small binary trees.
#include <cstdint>
#include <iostream>
#include <memory>

struct Tree {
    std::unique_ptr<Tree> left;
    std::unique_ptr<Tree> right;
};

static std::unique_ptr<Tree> build(int64_t depth) {
    auto t = std::make_unique<Tree>();
    if (depth > 0) {
        t->left = build(depth - 1);
        t->right = build(depth - 1);
    }
    return t;
}

static int64_t count(const Tree &t) {
    int64_t n = 1;
    if (t.left) {
        n += count(*t.left);
    }
    if (t.right) {
        n += count(*t.right);
    }
    return n;
}

int main() {
    auto keep = build(18);
    int64_t total = 0;
    for (int i = 0; i < 2000; i++) {
        auto t = build(10);
        total += count(*t);
    }
    std::cout << total << " " << count(*keep) << '\n';
}
