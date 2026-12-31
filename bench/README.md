# Compile-speed benchmark

This directory measures how fast `ferro check` is on a large program, and checks the 50 ms budget that [every release is checked against](../web/src/content/docs/docs/index.md#what-a-release-is-checked-against). It needs Python 3 and nothing beyond its standard library.

## Running it

From the repository root:

```console
$ python3 bench/run.py
```

The script does three things:

1. It builds `ferro` in release mode with `cargo build --release -p ferro_driver` (in `$CARGO_TARGET_DIR`, when that is set).
2. It generates a program of about 50 000 lines with `gen.py` and writes it to `bench/out/big.fe`. It runs `ferro check --timings` on that program 5 times, prints the median time of each compiler stage, and appends them as a row to `results.csv`.
3. It times `ferro check` on every program in `examples/`, taking the median wall-clock time of 10 runs. It prints `PASS` or `FAIL` for each against the 50 ms budget. The script exits with 1 if any example takes 50 ms or more, or doesn't check.

| Option | Meaning |
|---|---|
| `--lines N` | Generate a program of about `N` lines instead of 50 000. |
| `--no-record` | Don't append the result to `results.csv`. |

## The generated program

`python3 bench/gen.py [--lines N] [--generics] [-o PATH]` writes the program on its own. It repeats modules of 100 to 150 lines, numbering their names (`Item7`, `run_7`), until the program reaches the line count. Four kinds of module take turns: an inventory, an expression parser, a bank and word statistics. Each one uses:

- structs with methods;
- enums with data, and `match`;
- `Vec` and `String`;
- `Option` and `Result` with `?`;
- `for`, `while` and `loop`;
- `&` and `&mut` parameters;
- `Box` and `.clone()`.

With `--generics`, a fifth kind of module joins them. It has a map and a search tree with type parameters, `impl` blocks with bounds, and generic functions, each used with several types. `run.py` doesn't use this flag: without it, `gen.py` writes the same program as for v0.1, so the results stay comparable. To time the generic program:

```console
$ python3 bench/gen.py --generics -o bench/out/generic.fe
$ ferro check --timings bench/out/generic.fe
```

The constants in each module come from a random generator with a fixed seed, so the same arguments always give the same file. `main` calls every module and prints a checksum, so `ferro run bench/out/big.fe` works too, but compiling all 50 000 lines to an executable takes a while (under a minute).

The test harness runs `gen.py --lines 3000`, with and without `--generics`, and checks that each program compiles with no errors or warnings, builds, and runs. It skips those tests if `python3` isn't on `PATH`.

## Results

`results.csv` has one row per recorded run:

| Column | Meaning |
|---|---|
| `date` | When the run finished, in UTC (ISO 8601) |
| `commit` | The short commit SHA, with `+dirty` if the working tree had changes (other than to `results.csv`) |
| `lines` | The number of lines in the generated program |
| `parse_ms` … `drops_ms` | The median time of each stage that `ferro check` runs: parse, typecheck, lower, borrowck and drops |
| `total_ms` | The median total of those stages |

The results are tracked over time to spot regressions. They don't fail CI, because timings depend on the machine ([spec §5.5](../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md)). Only the 50 ms check on the examples gives the script a failing exit status.

## Comparing with Go, Rust, C and C++

`compare/` holds six programs written the same way in Ferro, Go, Rust, C and C++, and a generator for one large program in each language. This needs `go`, `rustc` and a C and a C++23 compiler (`$CC` and `$CXX`, or `cc` and `c++`) on `PATH`, and takes about five minutes:

```console
$ python3 bench/compare/run.py
```

It checks that all versions of each program print the same thing, times them, times debug and optimized builds of the large program, and writes the medians to `web/src/data/benchmarks.json`. The [benchmarks page](../web/src/content/docs/docs/benchmarks.mdx) shows those numbers and explains the method. Leave the machine idle while it runs.

| Option | Meaning |
|---|---|
| `--runs N` | Run each program `N` times instead of 15. |
| `--builds N` | Run each build `N` times instead of 5. |
| `--no-record` | Print the results without writing the file. |

## Goroutines and channels against Go

`compare/concurrency/` holds four programs written the same way in Ferro and Go: starting 100,000 goroutines, a million channel round trips between two goroutines, a pipeline of 1,000 goroutines, and a parallel word count. The word count is [`examples/wordcount`](../examples/wordcount/) itself, the finish line of the [v0.4 design](../docs/superpowers/specs/2026-12-31-ferro-v0.4-design.md), against `concurrency/wordcount.go`, the same program in Go. It counts about 100 MB of text, whose path it reads from standard input; the script writes that text once, with a fixed seed, to `bench/out/words.txt`. This needs `go` on `PATH`:

```console
$ python3 bench/compare/concurrency.py
```

It checks that both versions of each program print the same thing, times them, and writes the medians, the peak memory and Ferro's time divided by Go's to `web/src/data/concurrency.json`, which the benchmarks page and the landing page show. The target of v0.4 is a ratio of at most 3 on each program. Leave the machine idle while it runs.

| Option | Meaning |
|---|---|
| `--runs N` | Run each program `N` times instead of 21. |
| `--no-record` | Print the results without writing the file. |
