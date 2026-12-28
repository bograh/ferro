---
title: The ferro tool
description: "The run, build, check and fmt commands, their flags and exit statuses."
sidebar:
  label: 16. The ferro tool
---

```
ferro <command> <file.fe> [options]
ferro fmt [--check] [<file.fe> | <directory> | -]...
```

| Command | What it does |
|---|---|
| `ferro run main.fe` | Compiles to a temporary executable and runs it. The exit status is the program's own. |
| `ferro build main.fe` | Compiles to an executable named after the file (`./main`). |
| `ferro check main.fe` | Reports errors and warnings without generating code. This is the fastest way to check a program. |
| `ferro fmt` | Rewrites source files in the Ferro style: the files and directories given, or everything in the current directory and below ([chapter 22](22-formatting.md)). `ferro fmt --check` only lists the files that would change. |

The source file's name must end in `.fe`; anything else is a usage error (exit status 2), so a mistyped `ferro build main` can't write the executable over your source. For the same reason, `build` refuses an `-o` path that is the source file itself.

`run`, `build` and `check` print warnings to stderr. Warnings don't change the exit status.

`ferro run` runs the program in the current directory, with the same standard input, output and error, so `printf '1\n2\n' | ferro run sum.fe` feeds it two lines for [`read_line`](15-input-and-files.md#read_line), and [`read_file`](15-input-and-files.md#read_file) finds relative paths from where you ran `ferro`.

Of the options below, `ferro fmt` takes only `--check` and `--color`.

| Option | Meaning |
|---|---|
| `--release` | Optimize (`-O2`) and let integer overflow wrap ([chapter 5](05-printing-panics-and-overflow.md#runtime-checks)). |
| `-o <path>` | Output path for `build`. It must be a file `ferro` can write: its directory must exist and allow it, and it can't be a directory or the source file. Otherwise the error is ``cannot write `<path>`: <reason>`` (an empty path is a usage error). |
| `--emit=c` | Also write the generated C to `<name>.c` in the current directory, for curiosity or debugging. |
| `--timings` | Print the time spent in each compiler stage to stderr. |
| `--cc=<path>` | The C compiler to use. The default is `$CC`, then `tcc` (debug builds only, when installed), then `cc`. A relative path, such as `./tools/mycc`, is found from the directory you ran `ferro` in. |
| `--check` | `ferro fmt` only: change nothing, and list the files that aren't in the style. |
| `--color=<when>` | When to colour errors and warnings: `auto` (the default), `always` or `never`. |

With `--color=auto`, `ferro` colours its diagnostics only when stderr is a terminal, so output piped to a file or another program stays plain. It also respects the [`NO_COLOR`](https://no-color.org) convention: if the `NO_COLOR` environment variable is set to anything but the empty string, `auto` prints no colour. `--color=always` colours even then.

## How it compiles

```
main.fe → lex → parse → type check → FIR (control-flow graph) → C → C compiler → executable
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
| 1 | The program has compile errors, a file could not be read or written, or the C compiler could not be started. For `ferro fmt`: a file has syntax errors, or isn't in the style (`--check`) |
| 2 | Bad command-line usage, including a source file whose name doesn't end in `.fe` |
| 101 | An internal compiler error (a bug in ferro; please report it), or `ferro run` of a program that panicked |
| 128 + n | `ferro run` only: the program was killed by signal number `n` (for example 143 for SIGTERM) |
