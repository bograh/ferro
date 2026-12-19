# 5. Printing, panics and overflow

## Printing

| Function | Writes to | Adds a newline |
|---|---|---|
| `print(fmt, args...)` | stdout | no |
| `println(fmt, args...)` | stdout | yes |
| `eprintln(fmt, args...)` | stderr | yes |

The first argument must be a **string literal** containing a format string:

- `{}` is replaced by the next argument;
- `{:?}` is accepted too, and today prints the same as `{}` (it will show debug output for structs and enums once those exist);
- `{{` and `}}` print a literal `{` or `}`.

```ferro
println("{} + {} = {}", 2, 3, 2 + 3)    // 2 + 3 = 5
println("{{}} {}", true)                 // {} true
```

The number of placeholders must match the number of arguments (E0217). Arguments can be `int` or `bool`; `()` cannot be printed (E0218).

## `panic`

`panic("message")` stops the program immediately:

```
panic at main.fe:3:9: message
```

The message goes to stderr, anything already printed to stdout is flushed first, and the process exits with status **101**. `panic` takes exactly one string literal.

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
| `-x` where `x` is the minimum `int` | panics | wraps (stays the minimum) |
| `minimum / -1`, `minimum % -1` | panics | `minimum` / `0` |
| shift by a negative amount or by ≥ 64 | panics | the amount is masked to 0–63 |

Like Rust, debug builds catch overflow bugs while you develop, and release builds don't pay for the checks.
