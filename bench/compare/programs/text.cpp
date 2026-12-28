// Text: splits lines into words and parses each one as a number.
#include <algorithm>
#include <charconv>
#include <cstdint>
#include <expected>
#include <iostream>
#include <string>
#include <string_view>
#include <system_error>
#include <vector>

static std::expected<int64_t, std::errc> sum(std::string_view line) {
    constexpr std::string_view spaces = " \t\n\v\f\r";
    int64_t total = 0;
    size_t start = line.find_first_not_of(spaces);
    while (start != line.npos) {
        size_t end = std::min(line.find_first_of(spaces, start), line.size());
        std::string_view word = line.substr(start, end - start);
        int64_t n = 0;
        auto [rest, error] = std::from_chars(word.begin(), word.end(), n);
        if (error != std::errc() || rest != word.end()) {
            return std::unexpected(std::errc::invalid_argument);
        }
        total += n;
        start = line.find_first_not_of(spaces, end);
    }
    return total;
}

int main() {
    std::vector<std::string> lines = {
        "4 8 15 16 23 42 108 1024 -7 99",
        "3 1 4 1 5 9 2 6 5 35",
        "1000000 -250000 12 7 88 -3 41 60 71 5",
    };
    int64_t total = 0;
    for (int i = 0; i < 200000; i++) {
        for (const std::string &line : lines) {
            if (auto n = sum(line)) {
                total += *n;
            } else {
                std::cout << "not a number\n";
            }
        }
    }
    std::cout << total << '\n';
}
