# 3. Expressions and operators

## Operators

| Precedence (low to high) | Operators | Operand types | Result |
|---|---|---|---|
| 1 | `\|\|` | `bool` | `bool` (short-circuit) |
| 2 | `&&` | `bool` | `bool` (short-circuit) |
| 3 | `==` `!=` | two values of the same type | `bool` |
| 3 | `<` `<=` `>` `>=` | `int` | `bool` |
| 4 | `\|` | `int` | `int` (bitwise or) |
| 5 | `^` | `int` | `int` (bitwise xor) |
| 6 | `&` | `int` | `int` (bitwise and) |
| 7 | `<<` `>>` | `int` | `int` (shifts; `>>` is arithmetic) |
| 8 | `+` `-` | `int` | `int` |
| 9 | `*` `/` `%` | `int` | `int` |
| prefix | `-` | `int` | `int` |
| prefix | `!` | `bool` or `int` | logical not for `bool`, bitwise not for `int` |
| postfix | `f(args)` | | a function call |

Binary operators group left to right: `10 - 4 - 3` is `(10 - 4) - 3`. Use parentheses to override precedence.

Assignment is an expression of type `()`, so assignments don't chain: `a = b = 1` parses, but it is a type error (E0202), because `b = 1` has type `()`.

`&&` and `||` evaluate their right side only when needed:

```ferro
if n != 0 && total / n > 10 { ... }   // no division when n is 0
```

Integer `/` truncates toward zero and `%` takes the sign of the left operand: `-7 / 2` is `-3` and `-7 % 2` is `-1`. For what happens on overflow or division by zero, see [chapter 5](05-printing-panics-and-overflow.md#runtime-checks).

## Evaluation order

Operands and arguments are evaluated left to right, and each value is fixed when it is evaluated:

```ferro
var x = 1
let y = x + { x = 10; x }     // y == 11: the left `x` was read before the block ran
```

Compound assignment is the exception: `x += e` evaluates the right side `e` first and only then reads `x`. After `var x = 1`, `x += { x = 5; 1 }` leaves `x == 6`, because the block ran first and the read of `x` saw 5.

## Blocks are expressions

A block `{ ... }` runs its statements in order. Its value is its last expression, provided that expression is **not** followed by `;`:

```ferro
let area = {
    let w = 4
    let h = 5
    w * h            // the block's value: 20
}
```

A block with no final expression has type `()`. `if`, `loop` and blocks are all expressions, so they can appear anywhere a value can. See [chapter 4](04-functions-and-control-flow.md).
