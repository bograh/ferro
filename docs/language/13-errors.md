# 13. Error reference

Every compiler error and warning has a code. Errors print in this format:

```
error[E0201]: cannot find value `x` in this scope
 --> main.fe:2:5
  |
2 |     x
  |     ^ not found in this scope
```

The compiler reports as many independent errors as it can in one run.

Warnings (codes starting with `W`) print the same way, but with `warning[...]`. They don't stop the program from compiling. `ferro run`, `build` and `check` print them to stderr.

## Lexing (E00xx)

| Code | Meaning |
|---|---|
| E0001 | A character that isn't valid in Ferro source (e.g. `$`) |
| E0002 | A string literal with no closing `"` |
| E0003 | An integer literal too large for 64 bits |
| E0004 | An unknown escape sequence (e.g. `"\q"`) or a malformed `\u{...}` |
| E0005 | A character literal that isn't exactly one character (`''`, `'ab'`) |
| E0006 | A malformed number (e.g. `0x` with no digits, `12abc`) |

## Parsing (E01xx)

| Code | Meaning |
|---|---|
| E0101 | Expected one thing and found another. Common cases: two expressions on one line (`a b`), or a `let` without a name |
| E0102 | Expected an expression, e.g. after a trailing `+` |

## Names and types (E02xx)

| Code | Meaning |
|---|---|
| E0201 | Unknown variable or function name |
| E0202 | Mismatched types: the message says what was expected and what was found |
| E0203 | Wrong number of arguments in a function call |
| E0204 | Unknown type name |
| E0205 | An integer literal out of range for its type, e.g. `let x: u8 = 256` |
| E0206 | The same name used for two parameters of one function |
| E0207 | A function name used as a value without calling it |
| E0208 | Assignment to a `let` variable; declare it with `var` to make it mutable. Parameters and `self` can't be `var`: copy them into one first (`var s = self`) |
| E0209 | `break` or `continue` outside a loop |
| E0210 | `break` with a value inside `while` (only `loop` can produce a value) |
| E0211 | No `fn main()`, or `main` has parameters or a return type |
| E0212 | Two functions, or two types, with the same name, or a type named after a built-in type (`type int struct`) |
| E0213 | The left side of `=` is not a variable or a field of one |
| E0214 | Calling something that isn't a function |
| E0215 | `print`/`println`/`eprintln`/`panic` whose first argument isn't a string literal |
| E0216 | A malformed format string (an unclosed `{`, or a stray `}`) |
| E0217 | The number of placeholders doesn't match the number of arguments, or `panic` got more than one argument |
| E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()` |
| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true`, `-x` with `x: u8`, or `*x` where `x` isn't a reference |
| E0221 | A struct literal, or a struct pattern without `..`, that leaves out some fields |
| E0223 | A struct literal or struct pattern that gives the same field twice |
| E0224 | A field that doesn't exist, in a field access, struct literal or struct pattern |
| E0225 | Calling a method or associated function that doesn't exist |
| E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
| E0228 | A struct, or an enum variant, that declares the same field twice |
| E0229 | A struct or enum that contains itself, so its size would be infinite |
| E0230 | An `impl` block for a built-in type such as `int` |
| E0231 | A `self` parameter in a function outside an `impl` block |
| E0232 | A method called on the type (`Counter.get()`), or an associated function called on a value (`c.new()`) |
| E0233 | An enum that declares the same variant twice |
| E0234 | A variant that doesn't exist, e.g. `Shape.Triangle`, in an expression or a pattern |
| E0235 | A variant used in the wrong form: `Shape.Circle` without its fields, `Shape.Empty()` with parentheses, or a struct literal for an enum |
| E0299 | A feature that isn't supported yet (e.g. string values) |

## Ownership (E03xx)

| Code | Meaning |
|---|---|
| E0302 | Changing something you may not modify: `&mut x` or a `&mut self` method call on a `let` variable, or on something reached through a `&` reference; assigning through a `&` reference (`*r = 1`, `r.x = 1`, `self.x = 1` in a `&self` method) |
| E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`); `&x` anywhere but a call argument or a `match`/`if let`/`while let` scrutinee; a `let`/`var` variable or a tuple that would hold a reference |

The other ownership errors (moves and aliasing) arrive later in Plan 3.

## Patterns (E04xx)

| Code | Meaning |
|---|---|
| E0401 | A `match` that doesn't cover every value; the message lists missing values |
| E0403 | A `let` pattern that doesn't match every value, e.g. `let Circle(r) = s` |
| E0404 | An or-pattern whose alternatives bind different variables, e.g. `A(x) \| B` |
| E0405 | A variant pattern with the wrong number of fields, e.g. `Circle(a, b)` |
| E0406 | A pattern that binds the same name twice, e.g. `(x, x)` |
| E0407 | An empty range pattern (`10..=1`), or a range of `bool`s |

## Warnings (Wxxxx)

| Code | Meaning |
|---|---|
| W0402 | An unreachable `match` arm: the arms above it already match everything it matches |
| W0403 | An `if let` or `while let` whose pattern always matches |
