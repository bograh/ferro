---
title: Strings
description: "The String type: literals, operators, methods and parsing."
sidebar:
  label: 13. Strings
---

`String` is Ferro's text type: a growable sequence of bytes holding UTF-8 text, stored on the heap. A string owns its text, so it is moved rather than copied, `.clone()` makes an independent copy, and the text is freed when the string is dropped.

```ferro
fn greet(name: &String) -> String {
    "Hello, " + *name + "!"
}

fn main() {
    var name = "Ada"
    name.push_str(&" Lovelace")
    let message = greet(&name)
    println("{} ({} bytes)", message, message.len())  // Hello, Ada Lovelace! (20 bytes)
}
```

## Literals

A string literal such as `"hello"` is a value of type `String`. It can be stored, passed, returned and put into structs, enums, `Option`s and boxes like any other value. `String.new()` makes an empty string; it is the same as `""`.

```ferro
let a = "hello"               // String
let b: String = String.new()  // ""
let pair = ("x", 'y')         // (String, char)
```

The escapes are the ones of [character literals](01-lexical-structure.md#literals): `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, `\'` and `\u{XXXX}`.

Each time a literal is evaluated it makes a new string on the heap, so `var s = "a"` in a loop allocates on every iteration. Keeping literals in static memory until they change is an optimization for later.

The format string of `print`, `println`, `eprintln`, `format` and `panic` must still be a literal written in place (E0215). To print a `String` you have, use a placeholder: `println("{}", s)`.

## Printing

`{}` prints the text as it is. `{:?}` prints it in double quotes, with escapes, as Rust does:

```ferro
let s = "tab\there \"quoted\""
println("{}", s)    // tab	here "quoted"
println("{:?}", s)  // "tab\there \"quoted\""
```

| Character | `{:?}` prints |
|---|---|
| `"` and `\` | `\"`, `\\` |
| newline, carriage return, tab, NUL | `\n`, `\r`, `\t`, `\0` |
| other control characters (U+0001–U+001F, U+007F–U+009F) | `\u{7f}` |
| everything else, `'` included | itself |

Strings inside other values print with `{:?}`: `Some("x")`, `Person { name: "Ada", age: 36 }`, `("a", 'b')`.

## Making strings

`format` puts values into a text, by the [rules of `println`](05-printing-panics-and-overflow.md#printing), and returns it as a `String`. `x.to_string()` is what `{}` prints for `x`. It works on numbers, `bool`, `char` and `String`, and on your own types that [say how they print](20-traits.md#printing-your-own-types):

```ferro
fn main() {
    let n = 42
    let line = format("{} is {:?}", n, "the answer")
    println("{}", line)                   // 42 is "the answer"
    println("{}", n.to_string() + "!")    // 42!
    println("{}", 2.5.to_string().len())  // 3
}
```

In a loop, `s += x.to_string()` or `s += format(..)` adds to a string without copying what is there already.

## Operators

| Operator | Operands | Result |
|---|---|---|
| `==` `!=` | two `String`s | `bool`: whether the texts are equal byte for byte |
| `<` `<=` `>` `>=` | two `String`s | `bool`: which text comes first, byte by byte, which is the order of the characters: `"Zoe" < "ann"`, `"a" < "ab"` |
| `+` | two `String`s | a new `String` holding both texts |
| `+=` | a `String` place and a `String` | appends the right side to the place |

- **`+` doesn't move its operands.** `a + b` only reads `a` and `b`, so both stay usable afterwards. This is a deliberate difference from Rust, where `a + b` consumes `a`. Building a string with `s = s + "x"` in a loop works, but makes a new string each time; `s += "x"` and `s.push_str(&x)` append in place.
- **Operands can be read through references.** Because `+` and the comparisons only read, `*r + "!"` and `*r == "x"` work with `r: &String`, even though `*r` can't be moved. Operators don't look through references by themselves, so `r == "x"` is E0202.
- **The other operators don't apply.** `-`, `*` and the rest are E0219. A `String` and a `char` don't mix: `s + '!'` is E0202; use `s.push('!')`.
- **Aliasing.** The operands of `+`, `==`, `<` and the other comparisons are borrowed for the duration of the operation, so the [aliasing rules](10-ownership.md#within-one-call-e0303) apply: `s + { s = "x"; s }` is E0303.
- **`+=` borrows its left side first.** `a += b` borrows `a` mutably, then evaluates `b`, then appends it, like a call to a `&mut self` method with `a` as the receiver. So the right side may read the left side (`s += s` and `v[0] += v[1]` work), but changing it, or the vector or box that holds it, is E0303: `v[i] += { v.clear(); "x" }`, `p.name += { p = q; "x" }` and `*b += { b = Box.new("q"); "x" }` would append to a string that is gone. Compute the right side into a variable first.

`a.cmp(&b)` gives the order of two strings as an `Ordering`, and `s.hash()` a number for use in a table; see [comparing and hashing](20-traits.md#comparing-and-hashing).

## Methods

| Method | Receiver | Returns |
|---|---|---|
| `String.new()` | | an empty `String` |
| `len()` | `&self` | `int`: the length in **bytes**, not characters: `"café".len()` is `5` |
| `is_empty()` | `&self` | `bool`: whether `len()` is 0 |
| `push(c: char)` | `&mut self` | `()`: appends `c`, encoded as UTF-8 |
| `push_str(s: &String)` | `&mut self` | `()`: appends a copy of `s` |
| `trim()` | `&self` | a new `String` without leading and trailing whitespace |
| `to_upper()`, `to_lower()` | `&self` | a new `String` with ASCII letters changed |
| `chars()` | `&self` | `Vec[char]`: the characters (Unicode scalar values), in order |
| `split_whitespace()` | `&self` | `Vec[String]`: the pieces between runs of whitespace, without empty ones |
| `substring(lo: int, hi: int)` | `&self` | a new `String`: a copy of bytes `lo` up to `hi` |
| `find(pat: &String)` | `&self` | `Option[int]`: the byte position of the first `pat` |
| `find_from(pat: &String, from: int)` | `&self` | `Option[int]`: the same, starting at byte `from` |
| `find_whitespace_from(from: int)` | `&self` | `Option[int]`: the byte position of the first whitespace character at or after `from` |
| `is_char_boundary(i: int)` | `&self` | `bool`: whether byte `i` starts a character, or is `len()` |
| `parse_int()` | `&self` | `Result[int, String]` |
| `parse_float()` | `&self` | `Result[f64, String]` |

```ferro
var s = "  Ferro "
s.push('!')
println("[{}] [{}] {}", s.trim(), s.to_upper(), s.len())  // [Ferro !] [  FERRO !] 9
```

- **Receivers.** The methods work on a string, through references and boxes (`r.len()` with `r: &String`, `b.trim()` with `b: Box[String]`) and on temporaries (`(a + b).len()`). `push` and `push_str` change the string, so they need a mutable place (E0302 otherwise), as for any `&mut self` method.
- **`trim`** removes Unicode whitespace, as Rust's does: spaces, tabs, newlines, and characters such as U+00A0 and U+3000.
- **`to_upper` and `to_lower` are ASCII-only.** `"é".to_upper()` is `"é"`. Full Unicode case mapping is *planned*.
- **Aliasing.** `s.push_str(&s)` is E0303: `s` would be changed while it is read. Append a copy instead: `s.push_str(&s.clone())`, or write `s += s`: the right side of `+=` is only read, so it may be the left side (see `+=` above).
- **`chars` and `split_whitespace`** return new [vectors](14-vectors.md); the string is unchanged. `"héllo".chars()` is `['h', 'é', 'l', 'l', 'o']`, five `char`s for six bytes. `split_whitespace` splits on the same Unicode whitespace as `trim`, so `" a  b\tc ".split_whitespace()` is `["a", "b", "c"]`, and a string of only whitespace gives an empty vector. To loop over them, borrow the vector: `for c in &s.chars() { ... }` makes `c` a `&char` for each character, and the vector is dropped after the loop (see [Iterating](14-vectors.md#iterating)).
- **Other methods** are E0225.

### Byte positions

`substring`, `find`, `find_from`, `find_whitespace_from` and `is_char_boundary` work with positions in bytes, as `len()` counts them. They cut a string into large pieces without looking at each character, which is fast:

```ferro
let s = "héllo wörld"
let i = s.find_whitespace_from(0).unwrap()                        // 6: é takes two bytes
println("{} {}", s.substring(0, i), s.substring(i + 1, s.len()))  // héllo wörld
println("{:?} {:?}", s.find(&"wö"), s.find(&"x"))                 // Some(7) None
println("{} {}", s.is_char_boundary(1), s.is_char_boundary(2))    // true false
```

- **Boundaries.** A position must be a character boundary: `0`, `len()`, or a byte where a character starts. `substring(lo, hi)` panics unless `0 <= lo <= hi <= len()` and both are boundaries; `find_from` and `find_whitespace_from` panic unless `from` is one. The message names the call and the position: `panic at main.fe:3:13: substring 0..2: byte 2 is inside a character`.
- **`find`** of an empty pattern is `Some(0)`, and `find_from` of one is `Some(from)`. A match always starts at a boundary.
- **Whitespace** is what `trim` and `split_whitespace` skip.
- **`is_char_boundary`** never panics: a position below 0 or past `len()` is `false`.

[`examples/wordcount`](https://github.com/bograh/ferro/tree/main/examples/wordcount) uses them to cut a text into one piece per goroutine, at whitespace.

### `parse_int` and `parse_float`

Both take Rust-like input: an optional `+` or `-`, then digits, with no whitespace around them. `parse_float` also accepts a fraction, an exponent (`1e3`, `2.5E-2`), `inf`, `infinity` and `nan` in any case. They return the number in an `Ok`, or an `Err` with the message Rust uses:

| Input | `parse_int()` | `parse_float()` |
|---|---|---|
| `"42"`, `"+42"`, `"042"` | `Ok(42)` | `Ok(42.0)` |
| `"2.5"` | `Err("invalid digit found in string")` | `Ok(2.5)` |
| `""` | `Err("cannot parse integer from empty string")` | `Err("cannot parse float from empty string")` |
| `" 1"`, `"12a"`, `"-"` | `Err("invalid digit found in string")` | `Err("invalid float literal")` |
| `"9223372036854775808"` | `Err("number too large to fit in target type")` | `Ok(9.223372036854776e18)` |
| `"-9223372036854775809"` | `Err("number too small to fit in target type")` | `Ok(-9.223372036854776e18)` |

Use `trim()` first to accept surrounding whitespace. Because the result is a `Result`, the [`?` operator](12-option-and-result.md#the--operator) passes errors on:

```ferro
fn add(a: &String, b: &String) -> Result[int, String] {
    let x = a.trim().parse_int()?
    let y = b.trim().parse_int()?
    Ok(x + y)
}

fn main() {
    println("{:?}", add(&"20", &" 22 "))  // Ok(42)
    println("{:?}", add(&"x", &"22"))     // Err("invalid digit found in string")
}
```

## Ownership

`String` is not Copy. Everything in [chapter 10](10-ownership.md) applies:

- **Moves.** `let t = s` moves `s`, and using `s` afterwards is E0301. Passing a string to a function that takes `String`, or putting it into a struct, enum, `Option` or box, moves it as well.
- **Fields and elements.** A string can't be moved out of a field (`p.name`, E0306), out of a vector (`v[0]`, E0306) or out of a reference (`*r`, E0305). Borrow it (`&p.name`), clone it (`p.name.clone()`), or take it out and leave an empty string behind with `std.mem.take(&mut p.name)`.
- **`.clone()`** makes a deep copy. Changing the copy doesn't change the original.
- **Drops.** A string frees its text when it is dropped: at the end of its scope, when it is overwritten (`s = "new"` frees the old text), or with the value that holds it.

## `std.mem.take`

`std.mem.take(&mut place)` returns the value in `place` and leaves an *empty value* behind:

| Type | Left behind |
|---|---|
| `String` | `""` |
| `Option[T]` | `None` |
| `Vec[T]` | an empty vector |

```ferro
var title = "Dr"
let old = std.mem.take(&mut title)
println("[{}] [{}]", title, old)  // [] [Dr]

var slot: Option[String] = Some("full")
let out = std.mem.take(&mut slot)
println("{:?} {:?}", slot, out)  // None Some("full")
```

It is the shortest way to move a string out of a field or through a `&mut` reference. On any other type it is E0240: use [`std.mem.replace`](10-ownership.md#swapping-and-replacing-values) and choose the value to leave behind. The argument must be a `&mut` (E0202) to a place that may change (E0302), like the first argument of `std.mem.replace`. It works on [vector elements](14-vectors.md#elements-cant-be-moved-out) too: `std.mem.take(&mut names[0])`.

## Planned

- String literals as patterns in `match` (today E0101; use a guard such as `s if s == "stop"`).
- Unicode case mapping in `to_upper` and `to_lower`.
- Keeping literals in static memory until they are changed.
