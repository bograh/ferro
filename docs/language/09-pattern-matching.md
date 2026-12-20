# 9. Pattern matching

A *pattern* describes the shape of a value. It can test the value (is this a `Circle`? is this number between 1 and 9?) and take it apart into variables. Patterns appear in `match`, `if let`, `while let` and `let`.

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
| `1`, `-1`, `'a'`, `true` | that exact value (integers, `char` and `bool`) |
| `1..=9`, `'a'..='z'` | any value in the range, including both ends |
| `(p, q)` | a tuple whose elements match `p` and `q` |
| `Circle(p)`, `Shape.Circle(p)` | that variant, with fields matching the inner patterns |
| `Empty`, `Shape.Empty` | that unit variant |
| `Point { x: p, y }` | a struct whose fields match; `y` is short for `y: y` |
| `Point { x: 0, .. }` | the same, ignoring the fields that aren't listed |
| `p \| q` | either pattern |

Patterns nest: `Click(Point { x, y: 0 }, _)` matches a `Click` whose point has `y == 0` and binds its `x`.

Float literals can't be used as patterns.

### Variant names

Inside a pattern, the enum name can be left out: when the matched value's type is an enum, `Circle(r)` means `Shape.Circle(r)`. A bare name such as `Empty` is a unit variant if the enum has a variant by that name, and a new variable otherwise.

A bare name that is a variant of a *different* enum is an error (E0202) rather than a catch-all variable, since that is almost always a mistake.

### Guards

An arm can add a condition after its pattern with `if`. The arm runs only if the pattern matches **and** the guard is true; otherwise matching continues with the next arm. The guard can use the pattern's variables:

```ferro
let sign = match n {
    0 => 0
    x if x < 0 => -1
    _ => 1
}
```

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

## Matching through references

When a pattern like `Circle(r)` meets a reference (for example `self` in a `&self` method), it looks through the reference to the value. Variables bound below that point copy fields that are scalars or tuples of scalars. Other fields (structs and enums) are bound as references of the same kind:

```ferro
impl Event {
    fn x(&self) -> int {
        match self {
            Click(at, _) => at.x   // `at` is `&Point`
            _ => 0
        }
    }
}
```

## Exhaustiveness

*Coming next:* the compiler will check that every `match` covers every possible value. Until then, a `match` where no arm matches panics at run time with "entered unreachable code".
