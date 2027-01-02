# v0.5 background: where a debug build spends its time

Measured on 2026-12-31 on the 4-core benchmark machine: AMD EPYC, 4 vCPUs, Debian 13, gcc 14.2, tcc 0.9.27 (the one CI installs), GNU ld 2.44, Go 1.27.5. Ferro at `e34f9cb` (v0.4.0), built with `cargo build --release`. The machine was otherwise idle (load average under 0.6 before each run).

The script is [`measure.py`](measure.py); its raw output is in [`data/`](data/). Each number is the median of 7 or 9 builds (5 for `big.fe`), in milliseconds. To run it again: build `ferro` in release mode, then `python3 measure.py examples|big|modules|programs|base` from the root of a checkout.

## 1. How a debug build works today

```
.fe ─► parse ─► typecheck ─► lower ─► borrowck ─► drops ─► growth ─► specialize ─► codegen (C text) ─► cc ─► executable
       └──────────────────────── "front end" ──────────────────────────────────┘
```

- `ferro_driver::build_c` writes `main.c`, `ferro_rt.h` and `ferro_rt.c` to a temporary directory and runs **one** C compiler command on both C files, with `-lm`. A program that uses goroutines also gets `ferro_sched.c` and `ferro_sched.h`, `-DFERRO_SCHED=1` and `-lpthread`. So `ferro_rt.c` (835 lines) is compiled on every build, and `ferro_sched.c` (2,011 lines, with the assembly stack switch) on every build of a program that uses goroutines. A program without goroutines doesn't compile the scheduler.
- The C compiler is `$CC`, else `tcc` if it is on `PATH` (debug only), else `cc`. Debug is `-O0 -g`; release is `-O2`.
- Panic positions don't come from debug information: the C passes a string such as `"main.fe:12:9"` to each check (`ferro_add_i64(a, b, loc)`). `#line` directives only serve debuggers and the C compiler's own messages.

To split `cc` into its parts, `measure.py` compiles `main.c`, `ferro_rt.c` and `ferro_sched.c` separately with `-c`, then links the objects, with the same flags as the driver.

## 2. The examples (tcc, the default debug compiler)

| Program | C lines | Front end | Writing C | tcc `main.c` | tcc runtime | tcc scheduler | Link | **`ferro build`** |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| fizzbuzz | 164 | 0.19 | 0.08 | 3.73 | 4.92 | – | 2.07 | **8.0** |
| shapes | 557 | 0.29 | 0.17 | 4.17 | 4.23 | – | 1.79 | **8.5** |
| bintree | 1,341 | 0.56 | 0.25 | 4.29 | 4.45 | – | 1.80 | **9.1** |
| rc | 1,117 | 0.55 | 0.26 | 4.05 | 4.75 | – | 1.85 | **9.6** |
| traits | 2,892 | 0.70 | 0.46 | 4.96 | 4.35 | – | 1.83 | **10.0** |
| closures | 1,909 | 0.72 | 0.38 | 4.40 | 4.69 | – | 2.07 | **10.4** |
| pipeline | 1,705 | 0.90 | 0.35 | 4.32 | 4.19 | – | 1.86 | **10.4** |
| generics | 3,469 | 0.83 | 0.54 | 4.78 | 3.98 | – | 1.78 | **11.0** |
| wordfreq | 2,691 | 1.35 | 0.47 | 5.50 | 4.61 | – | 2.10 | **11.3** |
| json_tokenizer | 2,827 | 1.10 | 0.52 | 4.89 | 4.37 | – | 1.92 | **11.4** |
| search | 4,710 | 1.45 | 0.80 | 6.01 | 4.63 | – | 2.17 | **12.5** |
| hashmap | 5,505 | 1.60 | 0.88 | 5.82 | 4.47 | – | 2.14 | **13.3** |
| sieve | 986 | 0.46 | 0.26 | 4.52 | 4.41 | 9.62 | 1.94 | **16.9** |
| workers | 1,414 | 0.64 | 0.36 | 5.16 | 4.66 | 9.97 | 2.25 | **17.8** |
| wordcount/ | 3,780 | 2.02 | 0.71 | 5.95 | 4.39 | 9.33 | 1.92 | **20.3** |

The last column is `--timings`' total. The parts measured separately add up to a little more than the one `tcc` call, which shares its start-up. Wall time from the shell is about 1 ms more (`ferro check examples/fizzbuzz.fe` takes 0.74 ms in all; `true` takes 0.21 ms).

**What it says:** on every example, the front end and writing C together take under 3 ms. The rest is tcc: about 3.5 ms to compile almost nothing in `main.c`, 4.5 ms for the runtime, 9.5 ms for the scheduler, and 2 ms to link. **Half to three quarters of a small build is compiling the same runtime again.**

## 3. The examples with gcc -O0 (what users without tcc get)

| Program | gcc `main.c` | gcc runtime | gcc scheduler | Link | **`ferro build`** |
|---|---:|---:|---:|---:|---:|
| fizzbuzz | 21.4 | 58.6 | – | 11.7 | **85.9** |
| bintree | 34.4 | 55.4 | – | 12.6 | **101.9** |
| traits | 83.6 | 55.9 | – | 12.3 | **151.1** |
| hashmap | 143.2 | 56.4 | – | 12.2 | **219.2** |
| sieve | 44.2 | 56.1 | 94.4 | 11.9 | **207.5** |
| wordcount/ | 117.1 | 56.0 | 93.7 | 12.1 | **278.5** |

(Every example is in `data/examples.jsonl`.) gcc is 8 to 25 times slower than tcc. Its link alone, through the `gcc` driver and GNU ld, takes 10 to 12 ms: more than tcc's whole build of fizzbuzz.

## 4. Large programs

`big.fe` is `bench/gen.py`'s 50,000-line program. `modulesN` is `bench/compare/modules.py`'s program of N modules, which exists in Go too.

| Program | Ferro lines | C lines | Front end | Writing C | `main.c` (tcc) | Runtime (tcc) | Link (tcc) | **tcc build** | `main.c` (gcc -O0) | **gcc build** |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| modules1 | 55 | 608 | 0.4 | 0.2 | 3.7 | 4.0 | 1.7 | **8.6** | 30 | **95** |
| modules100 | 5,104 | 52,781 | 11.2 | 6.5 | 22.9 | 4.2 | 3.0 | **44.2** | 1,178 | **1,259** |
| modules1000 | 51,004 | 527,081 | 138 | 76 | 263 | 4.9 | 17.6 | **478** | 13,366 | **13,402** |
| big.fe | 50,124 | 526,598 | 173 | 86 | 192 | 3.9 | 12.1 | **451** | 8,955 | **9,454** |

The front end of `big.fe`, stage by stage: parse 18, typecheck 40, lower 42, borrowck 33, drops 40 (173 in all). `ferro check big.fe` takes 197 ms from the shell.

**What it says:**

- Ferro writes about **10 lines of C per line of Ferro**. The generated helpers (drop, clone, eq, hash, debug printing, `Vec` functions) are most of it.
- On 50,000 lines with tcc, the front end is 29 to 38% of the build, writing C 16 to 19%, tcc 43 to 55%, and the link 3 to 4%.
- With gcc, the C compiler is 95% or more of the build at every size.

## 5. Against `go build`

Measured as `bench/compare/run.py` does: one constant in the program changes before each build, so Go can't reuse its last build of the program, but its cache of the standard library is warm. Wall time of `go build -o out file.go`.

| Program | Ferro + tcc | Ferro + gcc -O0 | `go build` | `go build -gcflags='-N -l'` |
|---|---:|---:|---:|---:|
| modules1 (55 lines) | **9.3** | 95 | 90 (103 in a second run) | 88 |
| modules100 (5,104 lines) | **48** | 1,259 | 275 (259) | 212 |
| modules1000 (51,004 lines) | **511** | 13,402 | 2,724 (2,783) | 1,956 |
| fannkuch | **9.5** | 96 | 82 | |
| mandelbrot | **10.0** | 91 | 91 | |
| matmul | **9.3** | 97 | 97 | |
| sort | **9.6** | 101 | 103 | |
| text | **9.7** | 94 | 98 | |
| trees | **9.1** | 89 | 93 | |

`go build -toolexec` shows where Go's time goes (10 ms resolution): on the small programs `compile` takes 0 to 10 ms and `link` 50 to 60 ms; on modules100, compile 180 and link 60; on modules1000, compile 2,560 and link 140. `go version` alone takes 1.7 ms.

**What it says:**

- **With tcc, Ferro's debug builds are already faster than `go build`**: about 10 times on small programs, 5.7 times on 5,000 lines and 5.3 times on 51,000 lines (3.8 times against Go without optimizations).
- **With gcc -O0, they are slower**: about the same on small programs, 4.6 times slower on 5,000 lines and 4.9 times on 51,000.
- Go's floor is about 85 ms, mostly its linker. Ferro's floor with tcc is about 8 ms, mostly compiling the runtime.

So the v0.1 goal holds today, but only where tcc 0.9.27 is installed, and tcc is the part of the toolchain that v0.4 had to work around most (no `_Thread_local`, no `_Atomic`, no `<stdatomic.h>`; its last release is from 2017).

## 6. Linking

The objects of fizzbuzz and big.fe (compiled by gcc), linked alone, 15 runs each:

| Linker | fizzbuzz | big.fe |
|---|---:|---:|
| `gcc -o out *.o -lm` (PIE) | 10.0 | 36.2 |
| `gcc -no-pie` | 9.7 | 35.6 |
| `ld` (GNU ld.bfd) called directly, with crt1/crti/crtn | 10.1 | 28.9 |
| `tcc -o out *.o -lm` | **1.9** | **11.3** |
| `gcc -static` (from `measure.py`) | 20–28 | 49–55 |

GNU ld costs about 10 ms before it does anything; the `gcc` driver adds nothing measurable on small programs. tcc's built-in linker, which only does what a C program needs, is 5 times faster on small programs and 2.5 times on large ones. Neither lld nor mold is installed on the machine, and neither can be assumed on a user's.

## 7. How fast the debug programs run

`bench/compare/programs/`, median of 5 runs, in milliseconds:

| Program | tcc | gcc -O0 | gcc -O2 (release) | Go |
|---|---:|---:|---:|---:|
| fannkuch | 1,203 | 1,120 | 178 | 170 |
| mandelbrot | 664 | 663 | 106 | 109 |
| matmul | 706 | 666 | 61 | 175 |
| sort | 131 | 130 | 44 | 128 |
| text | 423 | 324 | 143 | 65 |
| trees | 195 | 137 | 84 | 76 |

tcc's code is as fast as gcc -O0's on loops of arithmetic, and up to 1.4 times slower where the program spends its time in the runtime (`text`, `trees`), which tcc compiles without optimization too. Both keep every variable in memory. Go's code is optimized, so a debug build of Ferro runs 1 to 9 times slower than Go's.

## 8. What a native backend can and can't win

From these numbers, on this machine:

| | Today (tcc) | What a native backend removes | What stays |
|---|---|---|---|
| fizzbuzz | 8.0 ms | Compiling the runtime (4.9), tcc's start-up and `main.c` (3.7); the link drops to about 1 ms with a linker of our own, or rises to about 10 ms with GNU ld | Front end 0.2, process start ~1 |
| wordcount/ | 20.3 ms | Runtime and scheduler (13.7), `main.c` (6.0) | Front end 2.0 |
| big.fe | 451 ms | Writing and parsing 527,000 lines of C (86 + 192) | Front end 173, emitting machine code, link |

- **It can win:** small builds, by not compiling the runtime each time (that alone needs no new backend); large builds, by not writing and parsing C; the dependency on tcc for fast debug builds, and on any C compiler for debug builds if it also links.
- **It can't win:** the front end, which becomes the larger part of a large build (173 of the ~250 ms left on big.fe); run-time speed, which without register allocation stays at tcc's and gcc -O0's level; release builds, which stay with gcc or clang -O2.
- **The link decides small builds.** With GNU ld, a native build of fizzbuzz would take about 11 ms, slower than tcc's 8 ms today. Only a linker of our own, or writing the executable directly, gets it to a few milliseconds.
