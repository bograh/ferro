// Sorting with a function that compares: numbers, then records by a key
// that repeats, with equal ones left in order.
#include <algorithm>
#include <cstdint>
#include <iostream>
#include <vector>

struct Rec {
    int64_t key;
    int64_t id;
};

static int64_t next(int64_t seed) {
    return (seed * 1103515245 + 12345) % 2147483648;
}

int main() {
    size_t n = 400000;
    int64_t seed = 42;
    std::vector<int64_t> nums;
    std::vector<Rec> recs;
    for (size_t i = 0; i < n; i++) {
        seed = next(seed);
        nums.push_back(seed);
        recs.push_back({.key = seed / 65536 % 1000, .id = int64_t(i)});
    }
    // Where equal numbers go can't be seen.
    std::sort(nums.begin(), nums.end(), [](int64_t a, int64_t b) { return a < b; });
    std::stable_sort(recs.begin(), recs.end(),
                     [](const Rec &a, const Rec &b) { return a.key < b.key; });

    int64_t sum = 0;
    for (size_t i = 0; i < n; i++) {
        sum = (sum * 31 + nums[i] + recs[i].id) % 1000000007;
    }
    std::cout << sum << '\n';
}
