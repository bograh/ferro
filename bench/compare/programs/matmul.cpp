// Nested vectors: multiplies two square matrices of floats.
#include <cstdint>
#include <iostream>
#include <utility>
#include <vector>

using Matrix = std::vector<std::vector<double>>;

static Matrix matrix(size_t n, size_t seed) {
    Matrix m;
    for (size_t i = 0; i < n; i++) {
        std::vector<double> row;
        for (size_t j = 0; j < n; j++) {
            row.push_back(double((i * seed + j) % 10));
        }
        m.push_back(std::move(row));
    }
    return m;
}

static Matrix multiply(const Matrix &a, const Matrix &b, size_t n) {
    Matrix c;
    for (size_t i = 0; i < n; i++) {
        std::vector<double> row;
        for (size_t j = 0; j < n; j++) {
            double sum = 0.0;
            for (size_t k = 0; k < n; k++) {
                sum += a[i][k] * b[k][j];
            }
            row.push_back(sum);
        }
        c.push_back(std::move(row));
    }
    return c;
}

int main() {
    size_t n = 450;
    Matrix a = matrix(n, 3);
    Matrix b = matrix(n, 7);
    Matrix c = multiply(a, b, n);
    double trace = 0.0;
    for (size_t i = 0; i < n; i++) {
        trace += c[i][i];
    }
    std::cout << int64_t(trace) << '\n';
}
