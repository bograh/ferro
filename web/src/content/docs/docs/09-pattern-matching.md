---
title: Pattern matching
description: "match, if let, while let, every pattern form, guards and exhaustiveness."
sidebar:
  label: 9. Pattern matching
---

A *pattern* describes the shape of a value. It can test the value (is this a `Circle`? is this number between 1 and 9?) and take it apart into variables. Patterns appear in `match`, `if let`, `while let`, `let`, `for` loops and closure parameters.

## `match`

`match` compares a value against a list of arms, from top to bottom, and runs the first arm whose pattern matches:

```ferro
fn area(s: Shape) -> f64 {
    match s {
        Circle(r) => 3.14159 * r * r
        Rect(w, h) => w * h
        Empty => 0.0
    }
}
```

Each arm is `pattern => expression`. Arms are separated by newlines or commas. An arm's expression can be a block: `Circle(r) => { let d = r * 2.0; d * d }`.

`match` is an expression. Its value is the value of the arm that ran, so every arm must have the same type (E0202), except arms that never finish (`return`, `panic`, `break`, `continue`).

The value being matched (the *scrutinee*) is evaluated once. Like the condition of an `if`, it can't be a bare struct literal, because `{` starts the arms.

## Pattern forms

| Pattern | Matches |
|---|---|
| `_` | anything, and binds nothing |
| `name` | anything, and binds it to a new variable `name` |
| `var name` | the same, and the variable is mutable |
| `1`, `-1`, `'a'`, `true` | that exact value (integers, `char` and `bool`) |
| `()` | the unit value, as in `Ok(())` |
| `1..=9`, `'a'..='z'` | any value in the range, including both ends |
| `(p, q)` | a tuple whose elements match `p` and `q` |
| `Circle(p)`, `Shape.Circle(p)` | that variant, with fields matching the inner patterns |
| `Empty`, `Shape.Empty` | that unit variant |
| `Point { x: p, y }` | a struct whose fields match; `y` is short for `y: y` |
| `Point { x: 0, .. }` | the same, ignoring the fields that aren't listed |
| `p \| q` | either pattern |

Patterns nest: `Click(Point { x, y: 0 }, _)` matches a `Click` whose point has `y == 0` and binds its `x`.

### `var` in a pattern

A variable bound by a pattern can't be assigned to. `var` before its name makes that one variable mutable, wherever the pattern stands:

```ferro
let (var total, step) = (0, 5)
total += step
match find(&names, "ann") {
    Some(var name) => {
        name.push('!')
        println("{}", name)
    }
    None => {}
}
for (var key, n) in pairs { key.push_str("?") }
```

`var` goes before a name only: `var _`, `var (a, b)` and `var Some(x)` are E0101. `let` and `var` statements keep their meaning: `var (a, b) = pair` makes both variables mutable.

Float literals can't be used as patterns, and string literals can't either yet (E0101); compare with `==` in a guard: `s if s == "stop" => ...`.

### Variant names

Inside a pattern, the enum name can be left out: when the matched value's type is an enum, `Circle(r)` means `Shape.Circle(r)`. A bare name such as `Empty` is a unit variant if the enum has a variant by that name, and a new variable otherwise.

When the matched value is an enum, a bare name that is a variant of a *different* enum is an error (E0202) rather than a catch-all variable, since that is almost always a mistake. When the matched value isn't an enum, a bare name is always a new variable, even if some enum has a variant by that name: with `type E enum { a, b }` in scope, `let a = 5` declares a variable `a`.

`Some`, `None`, `Ok` and `Err` are the exception: they always name a variant, never a new variable. Matching a value that isn't an `Option`, a `Result` or an enum with a variant of that name against one of them is E0202 (see [Option and Result](12-option-and-result.md#your-own-variants-with-the-same-names)).

### Guards

An arm can add a condition after its pattern with `if`. The arm runs only if the pattern matches **and** the guard is true; otherwise matching continues with the next arm. The guard can use the pattern's variables:

```ferro
let sign = match n {
    0 => 0
    x if x < 0 => -1
    _ => 1
}
```

When the pattern has alternatives (`p | q`, below), the guard is checked for each alternative that matches, in order, as in Rust. If it is false for one alternative, the next one is tried before moving on to the next arm:

```ferro
let r = match (1, 2) {
    (x, _) | (_, x) if x > 1 => x  // first tries x = 1, then x = 2
    _ => 0
}
// r is 2
```

The guard can therefore run more than once for a single arm.

A guard may read the value being matched, but not change it: assigning to it (or to a part of it), borrowing it `&mut` (also by calling a `&mut self` method on it or passing it to `std.mem.swap`) and moving it are all E0308. The arm's variables are already bound when the guard runs, and if the guard is false, the next arms match the same value again:

```ferro
var b = Box.new(1)
match b {
    x if { b = Box.new(2); true } => take(x)  // error[E0308]: cannot assign to `b` in a match guard
    _ => 0
}
```

Make the change in the arm's body, or before the `match`.

### Alternatives

`p | q` matches if either side does. Every alternative must bind the same variables with the same types (E0404). For example, `Rect(w, _) | Circle(w)` works when both `w`s are `f64`.

A pattern can bind each name only once: `(x, x)` is E0406.

### Rules for each form

- A literal or range must have the type of the value it is matched against (E0202), and an integer literal must fit in that type (E0205).
- A range can't be empty: `10..=1` is E0407.
- A variant pattern must list one pattern per field (E0405), and `Shape.Triangle` is E0234 if there is no such variant.
- A struct pattern must mention every field, or end with `..` (E0221). Naming a field that doesn't exist is E0224.

## `if let`

`if let` runs a block when one pattern matches. It is a short form of a `match` with one interesting arm:

```ferro
if let Circle(r) = s {
    println("radius {}", r)
} else {
    println("not a circle")
}
```

The variables of the pattern are only in scope in the first block. Like `if`, `if let` is an expression, and `else if let` chains work.

## `while let`

`while let` repeats its body for as long as the pattern matches:

```ferro
var cur = Shape.Rect(1.0, 1.0)
while let Rect(w, h) = cur {
    cur = if w > 10.0 { Circle(w) } else { Rect(w + h, h) }
}
```

The scrutinee is evaluated again before each iteration. `break` and `continue` work as in `while`.

## Patterns in `let`

The left side of `let` is a pattern too, but it must match **every** possible value. This is called being *irrefutable*. Examples are `let (a, _) = pair`, `let Point { x, .. } = p`, and a variant of an enum that has only one variant. A pattern that can fail, such as `let Circle(r) = s` or `let 1 = n`, is E0403. Use `if let` or `match` for those.

The variable of a [`for` loop](04-functions-and-control-flow.md#for) is an irrefutable pattern in the same way: `for (name, n) in &pairs` is fine, and `for Some(x) in &options` is E0403. A loop over `&v` matches each element through a reference, as described [below](#matching-through-references); a loop over `v` by value matches each element, owned. A [closure's parameters](21-closures.md#parameters-that-are-patterns) can be irrefutable patterns too. (See [below](#patterns-in-let-exactly) for how this is decided.)

A pattern that binds a struct or an enum by value takes the matched value apart, so the value is moved; see [Patterns and moves](10-ownership.md#patterns-and-moves).

## Matching through references

When a pattern like `Circle(r)` meets a reference (for example `self` in a `&self` method, a `&T` parameter, or a scrutinee written `&x` or `&mut x`), it looks through the reference to the value. Variables bound below that point copy fields that are scalars or tuples of scalars. Other fields (structs and enums) are bound as references of the same kind:

```ferro
impl Event {
    fn x(&self) -> int {
        match self {
            Click(at, _) => at.x  // `at` is `&Point`
            _ => 0
        }
    }
}
```

Through `&mut`, the bindings can be used to change the matched value: after `match &mut ev { Click(at, _) => at.x = 0, _ => {} }`, `ev` holds the new `x`. See [chapter 10](10-ownership.md#matching-on-references).

A variable bound as a reference into the matched value can't be `var` (E0302): `match &p { P { var name, .. } => ... }` with a `String` field `name`. Change the value through the reference, `*name = ...` with `&mut`, or clone it into a variable of its own. A scalar field is copied, so `var` on it is allowed.

## Exhaustiveness

A `match` must cover every possible value of its scrutinee. If some value isn't matched by any arm, the program doesn't compile (E0401), and the error shows example values that are missing:

```
error[E0401]: non-exhaustive patterns: `Shape.Empty` not covered
 --> main.fe:2:11
  |
2 |     match s {
  |           ^ no arm matches these values
  = hint: add arms for the missing cases, or a `_ =>` arm to match everything else
```

The check understands every pattern form. Enum variants, `true`/`false` and tuples combine as you would expect. Integer and `char` ranges are checked exactly: `0..=99` and `101..=255` on a `u8` leave out `100`. A missing integer range is always written closed, using the type's limits where it reaches them, as in `-9223372036854775808..=-1` or `10..=255`, so it can be copied into a new arm as it is.

Arms with a guard don't count towards covering values, because the guard might be false. Add an unguarded arm for those values too:

```ferro
match c {
    Red => 0
    Green if fancy => 1
    Green => 2  // needed: the guarded arm may not run
    Blue => 3
}
```

An enum with no variants has no values, so `match x {}` on one is complete.

### Unreachable arms

An arm that can never run, because the arms above it already match everything it matches, is reported with warning W0402. The program still compiles:

```ferro
match s {
    _ => 0
    Empty => 1  // warning[W0402]: unreachable pattern
}
```

An `if let` or `while let` whose pattern always matches gets warning W0403: use a plain `let`, or `loop`, instead.

### Patterns in `let`, exactly

The same analysis decides whether a `let` pattern is irrefutable (E0403). So `let (true, n) | (false, n) = pair` is accepted: together the two alternatives match every pair.
