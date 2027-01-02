---
title: Functions and control flow
description: "fn, if, while, for over ranges, vectors and channels, loop, break, continue, return, functions that never return, and ending the program."
sidebar:
  label: 4. Functions and control flow
---

## Functions

```ferro
fn add(a: int, b: int) -> int {
    a + b
}

fn greet(times: int) {  // no `->`: returns ()
    println("hi x{}", times)
}
```

- Parameter types and the return type are always written out; types are inferred only inside function bodies.
- The body's final expression is the return value. `return expr` returns early.
- Functions may be declared in any order, in [any file of the program](16-the-ferro-tool.md#files-and-directories), and may call each other recursively.
- A function can take type parameters, as in `fn last[T](v: Vec[T]) -> Option[T]`: see [Generics](19-generics.md).
- Every program needs `fn main()`, with no parameters and no return type.
- A function is a value: it can be passed to another one, `apply(add, 1, 2)`, or stored, `let f = add`, and called from there, `f(1, 2)`. Its type is written `fn(int, int) -> int`. A function can also be written in place, `fn(x) => x + 1`: see [Functions as values and closures](21-closures.md).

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

## `for`

A `for` loop runs its body once for each value of a range, each element of a vector, or each value received from a channel. The variable after `for` holds the current one; it is a new variable in each iteration, and it can't be assigned to unless it is written `var x`.

### Ranges

`for i in a..b` counts from `a` up to, but not including, `b`. `for i in a..=b` includes `b`:

```ferro
for i in 0..5 {
    print("{} ", i)  // 0 1 2 3 4
}
for i in 1..=3 {
    print("{} ", i)  // 1 2 3
}
for i in -2..1 {
    print("{} ", i)  // -2 -1 0
}
for i in 5..5 {
    println("never")  // an empty range runs no iteration
}
```

- **Types.** The bounds can be any integer type, and both must have the same type (E0202), which is the type of `i`. A number literal takes its type from the other bound: with `n: u8`, `0..n` is a range of `u8`. With two literals, the range is of `int`. A range of anything but integers, such as `0.0..1.0`, is E0239.
- **Evaluated once.** Both bounds are evaluated before the first iteration, `a` first. Changing a variable used in `b` inside the body doesn't change how many times the loop runs.
- **No overflow.** A range can end at the largest value of its type: with `lo: u8 = 250`, `for i in lo..255` runs for 250 to 254, and `for i in lo..=255` for 250 to 255, and both stop without overflowing. When `a > b`, `a..=b` runs no iteration.
- **Only in `for`.** `a..b` and `a..=b` aren't values: `let r = 0..10` or `f(0..=10)` is E0103. Their bounds are whole expressions, so `0..n + 1` is `0..(n + 1)`. Both bounds are required: `for i in n..` and `for i in ..n` are E0103; to loop without an end, use `loop` or `while`. (`a..=b` is also a [range pattern](09-pattern-matching.md#pattern-forms).)

### Vectors

`for x in &v` loops over the elements of a [vector](14-vectors.md) without moving them: `x` is a `&T` reference to each element in turn. `for x in &mut v` makes `x` a `&mut T`, through which the elements can be changed:

```ferro
var scores = vec[3, 1, 4]
for s in &mut scores {
    *s *= 10
}
var total = 0
for s in &scores {
    total += *s  // `s` is a `&int`
}
println("{} {:?}", total, scores)  // 80 [30, 10, 40]
```

`for x in v`, with `v` a vector by value, **consumes** it: `x` is each element in turn, moved out, and `v` can't be used after the loop (E0301). Leaving the loop early with `break`, `return` or `?` drops the elements it didn't reach:

```ferro
let names = vec["ann", "bob"]
var upper: Vec[String] = Vec.new()
for n in names {
    upper.push(n.to_upper())  // `n` is a `String`
}
println("{:?}", upper)  // ["ANN", "BOB"]
```

See [Iterating](14-vectors.md#iterating) in the vectors chapter for the details, and for what the body may do with the vector while the loop runs.

### Channels

`for v in rx` receives from a channel's `Receiver` until the channel is closed and empty, and consumes `rx`. `for v in &rx` does the same, but only borrows it. See [Receiving in a loop](26-channels.md#receiving-in-a-loop).

### Patterns

Instead of a variable, a `for` loop can take a pattern that matches every value, as [`let`](09-pattern-matching.md#patterns-in-let) can: `for (name, n) in &pairs` takes each pair apart, and `for _ in 0..3` runs three times without naming the value. A pattern that can fail, such as `for Some(x) in &options`, is E0403. `var` before a name makes that variable mutable: `for (var name, n) in pairs { name.push('!') }`.

## `loop`

`loop` repeats forever until a `break`. A `break` can carry a value, which becomes the value of the `loop`:

```ferro
var n = 0
let first_square_over_50 = loop {
    n += 1
    if n * n > 50 { break n }
}
```

`break value` is only allowed in `loop`, not in `while` or `for` (error E0210).

## `break` and `continue`

`break` leaves the innermost loop and `continue` jumps to its next iteration; in a `for` loop, that is the next value. Using either outside a loop is error E0209.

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

### Functions that never return

A function whose result type is `!` never returns. A call of it has type `!`, as `panic(..)` has:

```ferro
fn fail(msg: &String) -> ! {
    eprintln("error: {}", msg)
    std.process.exit(2)
}

fn parse(s: &String) -> int {
    match s.parse_int() {
        Ok(n) => n,
        Err(e) => fail(&e),
    }
}
```

- **The body must not come back.** It ends with `panic(..)`, [`std.process.exit(..)`](#ending-the-program), a call of another such function, or a `loop` without `break`. A body that can reach its end, and `return` in it, are E0202.
- **The checks know it.** After the call, nothing runs: a value moved on that path isn't moved for the code after the `if`, as after `panic`.
- **Only as a result type.** `fn() -> !` is a function type, and a closure can return `!`: `fn(x: int) -> ! { fail(&"x") }`. `!` anywhere else, as a parameter, a field, a variable's type, in a tuple or as a type argument, is E0204.
- **Function types don't convert.** A `fn() -> !` is not a `fn() -> int`. A closure without a written result type takes the one that is expected: `o.unwrap_or_else(fn() => fail(&"none"))`.

## Ending the program

`std.process.exit(code)` ends the program at once with the status `code`, which must be from 0 to 255; any other status panics. It returns `!`.

- What was printed to stdout is flushed first. Values still alive are **not** dropped, as after a panic.
- Called in a [goroutine](25-goroutines.md), it ends the whole program, with every other goroutine.
- Returning from `main` is exit status 0, and a panic is 101.

`std.process.args()` gives the program's arguments as a `Vec[String]`, without the program's name. An argument that isn't valid UTF-8 is converted as `read_line` converts input: each invalid part becomes U+FFFD. [`ferro run`](16-the-ferro-tool.md#arguments-for-the-program) passes them on:

```ferro
fn main() {
    let args = std.process.args()
    if args.len() != 1 {
        eprintln("usage: greet <name>")
        std.process.exit(2)
    }
    println("hello, {}", args[0])
}
```

`match`, `if let` and `while let` are described in [chapter 9](09-pattern-matching.md).
