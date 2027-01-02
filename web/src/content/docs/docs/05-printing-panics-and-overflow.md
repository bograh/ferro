---
title: Printing, panics and overflow
description: "print, println, format, format strings, panic, assert and the checks made at run time."
sidebar:
  label: 5. Printing, panics and overflow
---

## Printing

| Function | Writes to | Adds a newline |
|---|---|---|
| `print(fmt, args...)` | stdout | no |
| `println(fmt, args...)` | stdout | yes |
| `eprintln(fmt, args...)` | stderr | yes |

To read input, see [Input and files](15-input-and-files.md).

The first argument must be a **string literal** containing a format string:

- `{}` is replaced by the next argument, formatted for display;
- `{:?}` is replaced by the next argument, formatted for debugging;
- `{{` and `}}` print a literal `{` or `}`.

```ferro
println("{} + {} = {}", 2, 3, 2 + 3)  // 2 + 3 = 5
println("{{}} {}", true)              // {} true
```

The format string must be written in place: a `String` variable is E0215 (print it with `println("{}", s)`). The number of placeholders must match the number of arguments (E0217). `{:?}` accepts every type. `{}` accepts numbers, `bool`, `char` and `String`, and your own structs and enums once they [say how they print](20-traits.md#printing-your-own-types). Using `{}` on any other type, such as a tuple, a vector or an `Option`, is error E0218.

The arguments are borrowed, not moved, and evaluated from left to right before anything is printed. The whole text, with the newline, is then written at once, and so is the message of a [`panic`](#panic). So lines that several [goroutines](25-goroutines.md) print at the same time never mix: each comes out whole.

### `format`

`format(fmt, args...)` follows the same rules, but returns the text as a [`String`](13-strings.md) instead of printing it:

```ferro
fn main() {
    let size = format("{}x{}", 640, 480)
    println("{} has {} characters", size, size.len())  // 640x480 has 7 characters
    println("{:?}", format("{:?}", vec['a', 'b']))     // "['a', 'b']"
}
```

It adds no newline. A function of your own called `format` takes its place, as with every built-in function.

### How values print

| Type | `{}` | `{:?}` |
|---|---|---|
| integers | `42`, `-7` | same |
| `bool` | `true` | same |
| `char` | `a` | `'a'`, with escapes: `'\n'`, `'\''`; other control characters (U+0000–U+001F and U+007F–U+009F) as `'\u{7f}'` |
| floats | shortest form that reads back exactly, never in scientific notation: `2`, `0.1`, `100000000000000000000`, `0.0000001` | always has a fractional part: `2.0`; scientific notation below `1e-4` or from `1e16` up: `1e20`, `1e-7` |
| special floats | `inf`, `-inf`, `NaN`, `-0` | `inf`, `-inf`, `NaN`, `-0.0` |
| `String` | the text: `hi` | quoted, with escapes: `"hi\n"`; see [Strings](13-strings.md#printing) |
| `()` | (not allowed) | `()` |
| [functions](21-closures.md) | (not allowed) | `<fn>` |
| your own types | what their [`to_string`](20-traits.md#printing-your-own-types) returns | the fields: `Point { x: 1, y: 2 }`; see [structs](07-structs-and-methods.md#printing) and [enums](08-enums.md#printing) |

The built-in formats match what Rust prints for the same values.

## `panic`

`panic("message")` stops the program immediately. It takes a format string and arguments by the rules of `println`:

```ferro
fn percent(part: int, whole: int) -> int {
    if whole <= 0 {
        panic("{} of {} is no percentage", part, whole)
    }
    part * 100 / whole
}

fn main() {
    println("{}", percent(1, 0))
}
```

```
panic at main.fe:3:9: 1 of 0 is no percentage
```

The message goes to stderr, anything already printed to stdout is flushed first, and the process exits with status **101** at once, without dropping the values that are still alive. To panic with a `String` you have, use a placeholder: `panic("{}", s)`.

- **The arguments are borrowed**, as for `println`. Every `to_string` of [your own types](20-traits.md#printing-your-own-types) runs before anything of the message is printed.
- **Without arguments, the message is printed as it is written.** `panic("expected {")` is fine and `panic("{}")` prints `{}`. With arguments, a literal brace is `{{` or `}}`.

## `assert` and `assert_eq`

Both check something that must be true, and panic if it isn't. They work in every program and in every build, `--release` too.

| Function | Panics if | The message shows |
|---|---|---|
| `assert(cond)` | the `bool` `cond` is false | the condition as you wrote it |
| `assert_eq(a, b)` | `a == b` is false | both values, with `{:?}` |

```ferro
fn main() {
    let v = vec[3, 1, 2]
    assert(!v.is_empty())
    assert_eq(v.len(), 3)
    assert_eq(v, vec[1, 2, 3])
}
```

```
panic at main.fe:5:5: assertion failed: `a == b`
  a: [3, 1, 2]
  b: [1, 2, 3]
```

In this message, `a` is the first argument and `b` the second. That of `assert(v[0] < v[1])` would be ``assertion failed: v[0] < v[1]``. A condition over several lines is shown on one, without its comments.

- **`assert_eq` compares like [`==`](03-expressions-and-operators.md).** Both arguments have the same type, which needs `Eq` (E0241), and your own `eq` is used if you wrote one. Two `NaN`s are not equal. Every type can be shown, so no other trait is needed.
- **It borrows its arguments**, so you can use them afterwards, and each is evaluated once. Don't write a `&`. If you have a reference `r`, compare `*r`.
- **The compiler doesn't learn anything from an `assert`.** After `assert(false)` the function still has to return a value; `panic` is the one that never returns, with [`std.process.exit`](04-functions-and-control-flow.md#ending-the-program) and [functions that return `!`](04-functions-and-control-flow.md#functions-that-never-return).
- [Tests](24-testing.md) are built on them.
- A function or a variable of your own called `assert` or `assert_eq` takes the place of the built-in one.

## Runtime checks

The following always panic, in every build:

| Operation | Message |
|---|---|
| `a / 0` | `attempt to divide by zero` |
| `a % 0` | `attempt to calculate the remainder with a divisor of zero` |

Integer overflow depends on the build mode:

| Operation | Debug build (default) | Release build (`--release`) |
|---|---|---|
| `+` `-` `*` overflow | panics (`attempt to add with overflow`, ...) | wraps around (two's complement) |
| `-x` where `x` is the type's minimum | panics | wraps (stays the minimum) |
| `minimum / -1`, `minimum % -1` | panics | `minimum` / `0` |
| shift by a negative amount or by at least the type's width | panics | the amount is masked to the width (e.g. 0–7 for `u8`) |

The checks apply to every integer type at its own width: `var x: u8 = 255; x += 1` panics in a debug build and gives `0` in a release build. Float arithmetic never panics. Conversions with `as_` never panic either (they truncate or saturate; see [chapter 2](02-values-and-variables.md#no-implicit-conversions)).

Like Rust, debug builds catch overflow bugs while you develop, and release builds don't pay for the checks.
