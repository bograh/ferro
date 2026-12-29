---
title: Option and Result
description: "Missing values, operations that can fail, and the ? operator."
sidebar:
  label: 12. Option and Result
---

Ferro has no `nil` and no exceptions. A value that may be missing is an `Option[T]`, and an operation that may fail returns a `Result[T, E]`. Both are ordinary enums that the language provides, so everything in [Enums](08-enums.md) and [Pattern matching](09-pattern-matching.md) works on them.

| Type | Variants | Meaning |
|---|---|---|
| `Option[T]` | `Some(T)`, `None` | a `T`, or nothing |
| `Result[T, E]` | `Ok(T)`, `Err(E)` | a `T` on success, an `E` on failure |

## The types

`Option` takes one type argument and `Result` takes two, written in square brackets like `Box[T]`: `Option[int]`, `Result[f64, ParseError]`, `Option[Result[int, bool]]`, `Option[Box[Node]]`.

- **Wrong type arguments.** `Option` without a type argument, `Option[int, int]` and `Result[int]` are E0236.
- **No references inside.** `Option[&T]` and `Result[&T, E]` are E0310, because references can't be stored (see [Where references can be](10-ownership.md#where-references-can-be)). So is `Some(r)` where `r` is a reference.
- **Ownership.** `Option` and `Result` values move like any other enum. They are never Copy, even `Option[int]`. Dropping one drops the value inside it.
- **Names.** `Option` and `Result` are built-in type names: declaring a type with either name is E0212, and an `impl` block for them is E0230.

## Making values

The variants are written without a type name: `Some(x)`, `None`, `Ok(x)` and `Err(e)`.

```ferro
fn digit(c: char) -> Option[int] {
    if c >= '0' && c <= '9' {
        Some(c.as_int() - '0'.as_int())
    } else {
        None
    }
}
```

Ferro works out the type from what is expected: a `let` annotation, a parameter, a return type, a struct field or the target of an assignment. `Some(e)` doesn't need any of these, because its type follows from `e`: `let a = Some(3)` is an `Option[int]`. `None`, `Ok(..)` and `Err(..)` can't say what the *other* type is, so without an expected type they are E0237, "type annotations needed":

```ferro
let a = Some(3)  // Option[int]
let b: Option[int] = None
let r: Result[int, bool] = Ok(1)
let n = None  // E0237: give it a type
```

In an `if` or `match` with no expected type, the first branch decides the type, as for other expressions. `if c { Some(1) } else { None }` works, but `if c { None } else { Some(1) }` is E0237. Give the variable a type to make both work.

`Option.Some(1)` and the other qualified forms are not supported.

### Your own variants with the same names

An enum of your own may have variants called `Some`, `None`, `Ok` or `Err`. When the expected type (or, in a pattern, the type being matched) is your enum, its variant wins:

```ferro
type Signal enum {
    None
    Ok
    Level(n: int)
}

fn main() {
    let s: Signal = None              // Signal.None
    let o: Option[Signal] = Some(Ok)  // Some(Signal.Ok)
    let p: Option[int] = None         // the Option's None
}
```

The prelude names can't be used as variable names in patterns: in a `match` on an `Option`, `None` is always the variant. In a `match` on any other type it is a mismatched type (E0202).

## Looking inside

Use `match`, `if let` or `while let`, with the same patterns as for any enum:

```ferro
match digit('5') {
    Some(d) if d > 3 => println("big {}", d)
    Some(d) => println("small {}", d)
    None => println("none")
}

if let Ok(n) = check(5) {
    println("{}", n)
}
```

Exhaustiveness checking covers them like any enum. A `match` without a `None` arm is E0401, and the message says `None` is not covered. Nested values show the missing case in full, e.g. `Some(Err(_))`.

## Printing

`{:?}` prints the value the way it was built: `Some(1)`, `None`, `Ok(2)`, `Err(TooBig(200))`, `Some(Some(5))`. A box inside prints its contents, so `Some(Box.new(5))` prints `Some(5)`. There is no `{}` form (E0218).

`==` and `<` compare two `Option`s or `Result`s if what they hold can be compared: `o == Some(3)`, `o == None`. `None` is less than every `Some`, and an `Ok` less than every `Err`; see [chapter 20](20-traits.md#comparing-and-hashing).

## Methods

| Method | On | Receiver | Result |
|---|---|---|---|
| `is_some()`, `is_none()` | `Option[T]` | borrowed | `bool` |
| `is_ok()`, `is_err()` | `Result[T, E]` | borrowed | `bool` |
| `unwrap()` | both | moved | the `T`; panics on `None` or `Err` |
| `unwrap_or(default)` | both | moved | the `T`, or `default` |
| `ok()` | `Result[T, E]` | moved | `Option[T]`: `Some` of the `Ok` value, or `None` |
| `err()` | `Result[T, E]` | moved | `Option[E]`: `Some` of the `Err` value, or `None` |
| `map(f)`, `map_err(f)`, `and_then(f)`, `unwrap_or_else(f)` | | moved | see [below](#methods-that-take-a-function) |

```ferro
let r: Result[int, ParseError] = check(500)
println("{}", r.is_err())               // true
println("{}", digit('x').unwrap_or(0))  // 0
println("{:?}", check(5).ok())          // Some(5)
println("{:?}", check(500).err())       // Some(TooBig(500))
```

- **Borrowing methods.** `is_some`, `is_none`, `is_ok` and `is_err` only look at the value, so they work through references and boxes and leave the value usable.
- **Moving methods.** All the others take the value apart, so they move it. Using it afterwards is E0301. Calling them through a reference is E0305, and on a field or a box it is E0306, as for any method that takes `self` by value. Call `.clone()` first if you need to keep the original.
- **`unwrap_or` always evaluates its argument eagerly.** The receiver is read before the argument, then the default is computed, even when it isn't needed, so `o.unwrap_or({ o = Some(z); d })` returns the old value of `o`. Then whichever value isn't returned is dropped: the default when the value is `Some` or `Ok`, the `Err` value otherwise.
- **Other methods.** Any other method name is E0225. `expect` is *planned*.

### Methods that take a function

These call a [function](21-closures.md) with the value inside, if there is one:

| Method | On | `f` | Result |
|---|---|---|---|
| `map(f)` | `Option[T]` | `fn(T) -> U` | `Option[U]`: `Some(f(x))` for `Some(x)`, or `None` |
| `map(f)` | `Result[T, E]` | `fn(T) -> U` | `Result[U, E]`: `Ok(f(x))` for `Ok(x)`, or the same `Err` |
| `map_err(f)` | `Result[T, E]` | `fn(E) -> F` | `Result[T, F]`: `Err(f(e))` for `Err(e)`, or the same `Ok` |
| `and_then(f)` | `Option[T]` | `fn(T) -> Option[U]` | `Option[U]`: `f(x)` for `Some(x)`, or `None` |
| `and_then(f)` | `Result[T, E]` | `fn(T) -> Result[U, E]` | `Result[U, E]`: `f(x)` for `Ok(x)`, or the same `Err` |
| `unwrap_or_else(f)` | `Option[T]` | `fn() -> T` | the `T`, or `f()` for `None` |
| `unwrap_or_else(f)` | `Result[T, E]` | `fn(E) -> T` | the `T`, or `f(e)` for `Err(e)` |

```ferro
fn half(n: int) -> Option[int] {
    if n % 2 == 0 { Some(n / 2) } else { None }
}

fn port(text: &String) -> Result[int, String] {
    text.parse_int()
        .map_err(fn(e) => format("bad port '{}': {}", text, e))
        .and_then(fn(n) => if n > 65535 { Err("too large") } else { Ok(n) })
}

fn main() {
    println("{:?} {:?}", Some(4).map(fn(n) => n + 1), Some(3).and_then(half))  // Some(5) None
    println("{:?}", port(&"80"))                                               // Ok(80)
    println("{:?}", port(&"http"))                                             // Err("bad port 'http': invalid digit found in string")
    let fallback = "nobody"
    let name: Option[String] = None
    println("{}", name.unwrap_or_else(fn() => fallback))  // nobody
}
```

- **The function runs at most once.** So a closure written as the argument may move out what it captured, as `fn() => fallback` does. Such a value is taken whether or not the closure runs, and using it afterwards is E0301. What the closure only looks at is just borrowed.
- **The function gets the value itself**, not a reference to it, since these methods take the `Option` or `Result` apart.
- **`unwrap_or_else` computes the default only if it is needed**, unlike `unwrap_or`.
- **`None`, `Ok(..)` and `Err(..)` in a closure** need to know their type, as everywhere. The end of `port` says it: the function returns a `Result[int, String]`, so that is what `and_then` gives. In the middle of a chain, write the closure's result type: `.and_then(fn(n) -> Result[int, String] { ... })`.
- **The other type stays the same.** `and_then` on a `Result` needs a function with the same error type (E0202); change the error with `map_err` first.

### `unwrap` panics

`unwrap()` on a `None` or an `Err` stops the program the way `panic` does (see [`panic`](05-printing-panics-and-overflow.md#panic)): it prints the message and the location of the method name, and exits with status 101.

```console
panic at main.fe:16:21: called `unwrap()` on a `None` value
panic at main.fe:13:10: called `unwrap()` on an `Err` value: "notes.txt: No such file or directory (os error 2)"
```

For an `Err`, the message ends with the error, printed with `{:?}`. That works for every error type, also inside a generic function: it needs no trait.

## The `?` operator

`e?` takes the value out of an `Ok` or `Some`, and otherwise returns early from the function with the `Err` or `None`:

```ferro
fn check(n: int) -> Result[int, ParseError] {
    if n > 100 {
        return Err(TooBig(n))
    }
    Ok(n)
}

fn double_checked(n: int) -> Result[int, ParseError] {
    let m = check(n)?  // returns the Err if check fails
    check(m * 2)
}

fn first_two(a: char, b: char) -> Option[int] {
    Some(digit(a)? * 10 + digit(b)?)
}
```

`double_checked(70)` is `Err(TooBig(140))`, and `first_two('4', 'x')` is `None`.

`?` is a postfix operator, and binds as tightly as calls and `.`: `-x?` is `-(x?)`, `f()?.y` reads the field `y` of what `f()?` produced, and `x??` unwraps twice. A `?` can't start a line: the line before it has already ended the statement, so the `?` is E0102 (see [Line breaks end statements](01-lexical-structure.md#line-breaks-end-statements)).

The rules, all E0238 when broken:

- **On an `Option`**, the function must return an `Option` (of any type). On `None`, it returns `None`.
- **On a `Result[T, E]`**, the function must return a `Result[U, E]`, with **exactly** the same error type `E`. On `Err(e)`, it returns `Err(e)`. Ferro never converts error types; to return a different error, `match` and build it yourself.
- **On anything else**, it's an error, including a reference or a box to an `Option` or `Result`. A `Result` can't be used with `?` in a function that returns an `Option`, or the other way round. Convert with `.ok()` first.

In a [closure](21-closures.md#closures), `?` returns from the closure, and it is the closure's result type that counts. Write that type: `fn(s: &String) -> Option[int] { ... }`.

`?` moves its operand, like a by-value method. The early return is a real `return`: every variable that is still alive is dropped, in the usual order (see [Drops](10-ownership.md#drops)), so boxes held by the function are freed whichever way it exits. `?` works anywhere an expression does, including loops, `match` arms and guards.

## Planned

- `expect` and more methods.
