---
title: Printing, panics and overflow
description: "print, println, format strings, panic and the checks made at run time."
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
println("{} + {} = {}", 2, 3, 2 + 3)    // 2 + 3 = 5
println("{{}} {}", true)                 // {} true
```

The format string must be written in place: a `String` variable is E0215 (print it with `println("{}", s)`). The number of placeholders must match the number of arguments (E0217). `{}` accepts numbers, `bool`, `char` and `String`; `{:?}` accepts every type. Using `{}` on any other type, such as a tuple, a struct or an `Option`, is error E0218.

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

These match what Rust prints for the same values.

## `panic`

`panic("message")` stops the program immediately:

```
panic at main.fe:3:9: message
```

The message goes to stderr, anything already printed to stdout is flushed first, and the process exits with status **101** at once, without dropping the values that are still alive. `panic` takes exactly one string literal; to panic with a `String` you built, print it with `eprintln("{}", s)` first.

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
