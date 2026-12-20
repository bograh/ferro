# 2. Values and variables

## Types

| Type | Values | Notes |
|---|---|---|
| `int` | −2⁶³ … 2⁶³−1 | Another name for `i64` |
| `bool` | `true`, `false` | |
| `()` | `()` | "Unit": the type of expressions that produce no useful value |

Error messages print `int` as `i64`, because they are the same type. The smallest `int` can't be written as a single literal (the literal `9223372036854775808` is out of range before the `-` applies), so write `-9223372036854775807 - 1`.

There is **no nil** and there are **no implicit conversions**: an `int` is never silently treated as a `bool`, or the other way round. Other integer widths, `f64`, `char`, structs, enums, `String`, `Vec`, `Option` and `Result` are *planned*.

## `let` and `var`

`let` creates an immutable binding and `var` a mutable one:

```ferro
let answer = 42
var count = 0
count += 1          // ok
answer = 43         // error[E0208]: cannot assign to immutable variable `answer`
```

The compiler infers the type from the initializer. You can also write it out:

```ferro
let limit: int = 100
let done: bool = false
```

Every variable must be initialized when it is declared.

### Discarding a value with `_`

`let _ = expr` evaluates `expr` and throws the result away without creating a variable. Use it to call a function only for its side effects and make it clear that the result is ignored on purpose:

```ferro
let _ = compute()
```

`_` is not a variable: you can't read it, and you can write `let _ = ...` as many times as you like. The left side of `let` is a *pattern*; `_` and a plain name are the two simplest patterns. More pattern forms come with tuples, structs and `match`.

## Assignment

`=` and the compound forms `+=`, `-=`, `*=`, `/=` and `%=` work only on `var` bindings. An assignment is an expression of type `()`.

## Scope and shadowing

A variable is visible from its declaration to the end of the enclosing block. An inner block may declare a variable with the same name, which hides the outer one until the inner block ends. The new one can even have a different type:

```ferro
let x = 1
{
    let x = true
    println("{}", x)     // true
}
println("{}", x + 1)     // 2
```

A `let` can also shadow an earlier variable in the same block. The initializer still sees the old one: `let x = x + 1`.
