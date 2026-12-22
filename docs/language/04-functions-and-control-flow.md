# 4. Functions and control flow

## Functions

```ferro
fn add(a: int, b: int) -> int {
    a + b
}

fn greet(times: int) {          // no `->`: returns ()
    println("hi x{}", times)
}
```

- Parameter types and the return type are always written out; types are inferred only inside function bodies.
- The body's final expression is the return value. `return expr` returns early.
- Functions may be declared in any order and may call each other recursively.
- Every program needs `fn main()`, with no parameters and no return type.
- Functions are not values yet: you can call `f(1)` but not store `f` in a variable (*planned*).

## `if` / `else`

`if` is an expression. The condition must be a `bool`, with no parentheses needed, and the braces are required:

```ferro
let sign = if n < 0 { -1 } else if n == 0 { 0 } else { 1 }
```

If you use an `if` as a value, both branches must have the same type. An `if` without an `else` has type `()`.

## `while`

```ferro
var i = 0
while i < 10 {
    i += 1
}
```

## `loop`

`loop` repeats forever until a `break`. A `break` can carry a value, which becomes the value of the `loop`:

```ferro
var n = 0
let first_square_over_50 = loop {
    n += 1
    if n * n > 50 { break n }
}
```

`break value` is only allowed in `loop`, not in `while` (error E0210).

## `break` and `continue`

`break` leaves the innermost loop and `continue` jumps to its next iteration. Using either outside a loop is error E0209.

## Diverging expressions

`return`, `break`, `continue` and `panic(...)` never produce a value; their type is written `!`. They fit wherever any type is expected, which is what makes this work:

```ferro
fn check(n: int) -> int {
    if n > 100 { panic("too big") }
    n
}

let x = if ok { 1 } else { return 0 }
```

That includes function arguments: `add(1, return n)` evaluates `1`, then returns `n` without calling `add`. An expression that needs a value of type `!` to finish has type `!` itself, so `Box.new(return 3)` fits where a `Box[int]` is expected.

`match`, `if let` and `while let` are described in [chapter 9](09-pattern-matching.md).

*Planned:* `for` loops over ranges and collections (Plan 4).
