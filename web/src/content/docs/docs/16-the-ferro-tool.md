---
title: The ferro tool
description: "The run, build, check, test and fmt commands, their flags and exit statuses."
sidebar:
  label: 16. The ferro tool
---

```
ferro <command> [path] [options]
ferro run [path] [options] [--] [arguments for the program]...
ferro fmt [--check] [<file.fe> | <directory> | -]...
```

| Command | What it does |
|---|---|
| `ferro run` | Compiles to a temporary executable and runs it, with the [arguments](#arguments-for-the-program) after the path. The exit status is the program's own. |
| `ferro build` | Compiles to an executable in the current directory, named after the file or directory. At the root of a [module](23-packages.md) it is named after that. |
| `ferro check` | Reports errors and warnings without generating code. This is the fastest way to check a program. |
| `ferro test` | Runs the [tests](24-testing.md) in the `_test.fe` files of a directory, or of every package of a module. |
| `ferro fmt` | Rewrites source files in the Ferro style: the files and directories given, or everything in the current directory and below ([chapter 22](22-formatting.md)). `ferro fmt --check` only lists the files that would change. |

`ferro --help` prints a summary of all this, and `ferro --version` prints the version.

## Files and directories

The path says what to compile:

| Path | The program |
|---|---|
| None | The current directory: `ferro run`. For `ferro test`, every package of the [module](23-packages.md) that it is in |
| A directory | All `.fe` files directly in it, together: `ferro run wordcount` |
| A `.fe` file | That one file: `ferro run hello.fe`. Not for `ferro test` |

The files of a directory see each other's functions, types and traits, whichever file or line comes first. Nothing has to be imported. A name can only be declared once in the whole directory (E0212).

```
wordcount/
    main.fe         fn main() { ... }
    counter.fe      type Counter struct { ... }
    counter_test.fe
```

```console
$ cd wordcount
$ ferro run               # main.fe and counter.fe
$ ferro build             # writes ./wordcount
$ ferro check main.fe     # only main.fe: it doesn't know Counter
$ ferro test              # all three
```

- Directories inside it aren't part of the program unless it [imports](23-packages.md) them, and files whose names start with a `.` never are.
- Files whose names end in `_test.fe` are only for [`ferro test`](24-testing.md). The other commands leave them out.
- `run` and `build` need one `main` function. `ferro check` of a directory and `ferro test` don't. A file on its own is always a whole program, so `ferro check counter.fe` reports that `main` is missing (E0211).
- A directory that holds separate programs, each with a `main`, doesn't compile as a whole: `main` is declared several times (E0212). Name the file: `ferro run fizzbuzz.fe`.
- Errors and panics name a file relative to the directory, or to the root of the module: `panic at counter.fe:12:9`.
- `ferro build wordcount` from the directory above can't write an executable called `wordcount` there, because the directory has that name. Give it another one with `-o`.

A file whose name doesn't end in `.fe` is a usage error (exit status 2), so a mistyped `ferro build main` can't write the executable over your source. For the same reason, `build` refuses an output path that is one of the source files.

## Options

`run`, `build`, `check` and `test` print warnings to stderr. Warnings don't change the exit status.

`ferro run` runs the program in the current directory, with the same standard input, output and error, so `printf '1\n2\n' | ferro run sum.fe` feeds it two lines for [`read_line`](15-input-and-files.md#read_line), and [`read_file`](15-input-and-files.md#read_file) finds relative paths from where you ran `ferro`.

| Option | Meaning |
|---|---|
| `--timings` | Print the time spent in each compiler stage to stderr. |
| `--color=<when>` | When to colour errors and warnings, and the results of tests: `auto` (the default), `always` or `never`. |

This one is for `check`:

| Option | Meaning |
|---|---|
| `--all` | Check every package of the [module](23-packages.md) that the path is in, and not only one with its imports. |

These are for `run`, `build` and `test`:

| Option | Meaning |
|---|---|
| `--release` | Optimize (`-O2`) and let integer overflow wrap ([chapter 5](05-printing-panics-and-overflow.md#runtime-checks)). |
| `--cc=<path>` | The C compiler to use. The default is `$CC`, then `tcc` (debug builds only, when installed), then `cc`. A relative path, such as `./tools/mycc`, is found from the directory you ran `ferro` in. |

These are only for `run` and `build`:

| Option | Meaning |
|---|---|
| `-o <path>` | Only for `build`: where to write the executable. It must be a file `ferro` can write: its directory must exist and allow it, and it can't be a directory or a source file. Otherwise the error is ``cannot write `<path>`: <reason>`` (an empty path is a usage error). |
| `--emit=c` | Also write the generated C to `<name>.c` in the current directory, for curiosity or debugging. The name is that of the file or directory. |

And these only for `test`:

| Option | Meaning |
|---|---|
| `--filter <text>` | Only run the tests with this text in their names. |
| `--jobs <n>` | Run at most this many tests at once. The default is the number of cores. |
| `--timeout=<seconds>` | Stop a test that runs for longer, and count it as failed. The default is 60. |

`ferro fmt` takes `--color`, and one of its own:

| Option | Meaning |
|---|---|
| `--check` | Change nothing, and list the files that aren't in the style. |

An option for another command is a usage error: `ferro check --emit=c` would write no file.

### Arguments for the program

`ferro run` passes the arguments after the path on to the program, which reads them with [`std.process.args()`](04-functions-and-control-flow.md#ending-the-program):

```console
$ ferro run greet.fe Ada          # args() is ["Ada"]
$ ferro run . a b                 # the current directory; ["a", "b"]
$ ferro run greet.fe -- -v        # ["-v"]
$ ferro run -- -v                 # the current directory; ["-v"]
$ ferro run greet.fe --release a  # built with --release; ["a"]
```

- Options before the first argument are `ferro`'s. From the first argument on, everything is the program's, options too.
- If the first argument starts with `-`, write `--` before it. Without one, `ferro run greet.fe -v` is a usage error that says so.
- `build`, `check` and `test` take no arguments for the program: one after the path is a usage error.

With `--color=auto`, `ferro` colours what it prints only when that goes to a terminal, so output piped to a file or another program stays plain. It also respects the [`NO_COLOR`](https://no-color.org) convention: if the `NO_COLOR` environment variable is set to anything but the empty string, `auto` prints no colour. `--color=always` colours even then.

## Environment variables

| Variable | Meaning |
|---|---|
| `CC` | The C compiler, if `--cc` doesn't name one |
| `NO_COLOR` | Set to anything but the empty string, `--color=auto` prints no colour |
| `FERRO_THREADS` | Read by a program with [goroutines](25-goroutines.md#threads) when it runs: how many threads run them. The default is the number of cores. `ferro test` sets it to 2 for each test, unless it is set already |

## How it compiles

```
.fe files → lex → parse → type check → FIR (control-flow graph) → C → C compiler → executable
```

Ferro currently generates C and hands it to a C compiler, so you need `cc` (gcc or clang) installed. Installing `tcc` makes debug builds much faster. A native backend that skips C for debug builds is *planned* for v0.5.

The generated C always compiles, so if the C compiler rejects it, `ferro` reports an internal compiler error that names the compiler (exit status 101). If `--cc` or `$CC` points at something unusual, that may be the cause. A C compiler that can't be started at all is an ordinary error (exit status 1).

The compiler runs on a thread with a large stack, so very deeply nested code, such as a generated sum of thousands of terms, compiles.

### Debugging

Debug builds (the default) pass `-g` to the C compiler, and the generated C has `#line` directives that point each statement of a function body back at the `.fe` line it came from, by its absolute path. So a debugger shows your Ferro source, not the C:

```
$ ferro build main.fe
$ gdb ./main
(gdb) break main.fe:12
(gdb) run
```

Breakpoints, stepping and backtraces use `.fe` lines. So do the stack traces in sanitizer reports. Code that has no `.fe` source, such as the generated helpers for vectors and drops, keeps the lines of the C file itself: with `--emit=c` they are real lines of `<name>.c`. Release builds have no debug information.

## Exit status

| Status | Meaning |
|---|---|
| 0 | Success |
| 1 | The program has compile errors, a test failed, a file could not be read or written, a directory has no `.fe` files, a `ferro.mod` is missing or can't be understood, or the C compiler could not be started. For `ferro fmt`: a file has syntax errors, or isn't in the style (`--check`) |
| 2 | Bad command-line usage, including a source file whose name doesn't end in `.fe`, and an option that the command doesn't have |
| 101 | An internal compiler error (a bug in ferro; please report it), or `ferro run` of a program that panicked |
| Other | `ferro run` only: the status the program gave [`std.process.exit`](04-functions-and-control-flow.md#ending-the-program) |
| 128 + n | `ferro run` only: the program was killed by signal number `n` (for example 143 for SIGTERM) |
