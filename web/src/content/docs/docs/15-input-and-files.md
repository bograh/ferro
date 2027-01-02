---
title: Input and files
description: "Reading standard input and files with read_line and read_file."
sidebar:
  label: 15. Input and files
---

Two built-in functions bring text into a program: `read_line` reads standard input one line at a time, and `read_file` reads a whole file. Both return a [`String`](13-strings.md) wrapped in an [`Option` or a `Result`](12-option-and-result.md), because there may be nothing left to read, or the file may not open.

| Function | Returns |
|---|---|
| `read_line()` | `Option[String]`: the next line of standard input, or `None` at the end of the input |
| `read_file(path: &String)` | `Result[String, String]`: the file's contents, or an error message |

Output goes the other way, through [`print`, `println` and `eprintln`](05-printing-panics-and-overflow.md).

```ferro
fn main() {
    var total = 0
    while let Some(line) = read_line() {
        match line.trim().parse_int() {
            Ok(n) => total += n,
            Err(e) => eprintln("skipping {:?}: {}", line, e),
        }
    }
    println("total: {}", total)
}
```

```console
$ printf '1\n2\nthree\n4\n' | ferro run sum.fe
skipping "three": invalid digit found in string
total: 7
```

## `read_line`

`read_line()` reads up to the end of the next line and returns it in a `Some`, **without the line ending**: both `"\n"` and `"\r\n"` are removed. An empty line gives `Some("")`. When the input has ended, it returns `None`, and keeps returning `None` if called again. A last line without a newline is still returned.

- **Loop with `while let`.** `while let Some(line) = read_line() { ... }` runs once per line and stops at the end of the input. Each `line` is a new `String` that the loop body owns: it can be kept, moved into a vector, or dropped.
- **Whitespace is kept.** Only the line ending is removed. Use `line.trim()` to drop spaces around the text, and `line.split_whitespace()` to split it into words.
- **Prompts show up.** Before it waits for input, `read_line` writes out anything printed so far, so `print("name? ")` followed by `read_line()` shows the prompt first.
- **Goroutines get whole lines.** When several [goroutines](25-goroutines.md) call `read_line` at once, each line goes to one of them, whole. While one waits for input, the others go on running. `read_file` doesn't stop them either.
- **Invalid UTF-8.** A `String` always holds UTF-8. Bytes in the input that aren't valid UTF-8 are replaced with U+FFFD (`�`), as Rust's `String::from_utf8_lossy` does.
- **Errors.** If standard input can't be read at all (for example, it is closed), `read_line` returns `None`, as at the end of the input.

`read_line()` takes no arguments (E0203).

## `read_file`

`read_file(&path)` reads the whole file at `path` into a `String`. It returns `Ok(text)` when it can, and otherwise `Err(message)`, where the message names the file and says what went wrong, in the form Rust's error messages use:

```ferro
fn main() {
    let path = "notes.txt"
    match read_file(&path) {
        Ok(text) => println("{} has {} bytes", path, text.len()),
        Err(e) => eprintln("error: {}", e),
    }
}
```

```console
$ ferro run notes.fe
error: notes.txt: No such file or directory (os error 2)
```

| Problem | Message |
|---|---|
| The file can't be opened or read | `<path>: <reason> (os error <n>)`, with the operating system's reason and error number: `No such file or directory (os error 2)`, `Permission denied (os error 13)`, `Is a directory (os error 21)` |
| The file isn't valid UTF-8 | `<path>: stream did not contain valid UTF-8` |
| The path contains a NUL character (`"\0"`) | `<path>: file name contained an unexpected NUL byte` |

- **The path is borrowed.** The parameter is a `&String`, so pass `&path`; the path stays usable after the call. Passing the `String` itself is E0202. A `&mut String`, or a reference to a box holding a string, works too, as for any [reference parameter](10-ownership.md#passing-references-to-functions). A literal can be borrowed in place: `read_file(&"notes.txt")`.
- **Relative paths** are relative to the directory the program runs in, not to the source file.
- **The text is kept as it is**, line endings included. Split it with `chars()` or `split_whitespace()`; there is no `lines()` method yet.
- **The error is a `String`**, so it can be printed with `{}`, and it works with the `?` operator in a function that returns `Result[T, String]`:

```ferro
fn word_count(path: &String) -> Result[int, String] {
    let text = read_file(path)?
    Ok(text.split_whitespace().len())
}
```

## Names

`read_line` and `read_file` are built-in functions, like `println`. A function of your own with the same name takes their place in your program. Like other functions, they can only be called: `let f = read_line` is E0207.

## Planned

- Writing files, appending, and reading files in pieces.
- `lines()` and other ways to split text.
- Environment variables. (The program's arguments are [`std.process.args()`](04-functions-and-control-flow.md#ending-the-program).)
- An error type richer than a message, with the kind of error to match on.
