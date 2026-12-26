---
title: Error reference
description: "Every compiler error and warning code, and what it means."
sidebar:
  label: 17. Error reference
---

Every compiler error and warning has a code. Errors print in this format:

```
error[E0201]: cannot find value `x` in this scope
 --> main.fe:2:5
  |
2 |     x
  |     ^ not found in this scope
```

The `^^^` label points at the problem itself: for a value used after a move, the variable or field where it is used (`c.name` inside `println("{}", c.name)`), not the whole call. Other labels, marked `---`, give context, such as where the value moved.

When there is a mechanical fix, a `hint` line says what to write:

| Problem | Hint |
|---|---|
| An unknown variable, function, type, field, method or variant with a similar name in scope (at most two letters added, removed or changed, for names longer than two letters) | ``a similar name exists: `length` `` |
| A value passed where a reference is expected (E0202) | ``borrow it: `&x` ``, or `` `&mut x` ``. If `x` can't be changed, the hint for `&mut` first says how to fix that: ``declare `x` with `var`, then borrow it: `&mut x` `` |
| One numeric type where another is expected (E0202) | ``convert it: `a.as_i64()` `` |
| An integer literal where a float is expected (E0202) | ``write it as a float literal: `1.0` `` |
| A method named like a field, without parentheses (E0224) | `` `len` is a method; call it: `v.len()` `` |

On a terminal, the output is coloured the way rustc colours it: errors are red and warnings yellow, the `^^^` under the problem takes the same colour, and the line numbers and the `---` under related places are blue. Output piped to a file or another program is plain text; [`--color`](16-the-ferro-tool.md) changes this.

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
| E0101 | Expected one thing and found another. Common cases: two expressions on one line (`a b`), a `let` without a name, or a bare `Self` as a pattern (write `Self.Variant` or `Self { .. }`) |
| E0102 | Expected an expression, e.g. after a trailing `+` |
| E0103 | A range outside the places it is allowed: `a..b` anywhere but what a `for` loop iterates over (`let r = 0..10`, `f(0..10)`), or `a..=b` anywhere but a pattern (`for i in 0..=9`; write `0..10`); also a `for` loop's range with a missing bound (`for i in n..`, `for i in ..n`) |

## Names and types (E02xx)

| Code | Meaning |
|---|---|
| E0201 | Unknown variable or function name. Also `std` used on its own (`let s = std`), or a module of `std` other than `std.mem` (`std.io.read()`): `std` functions are called by their full path, `std.mem.swap(...)`. Also a type or a type parameter used as a value (`let x = Stack[int]`, `let x = T`) |
| E0202 | Mismatched types: the message says what was expected and what was found. For references passed to functions, only `&mut T` to `&T` and references to boxes and `Rc`s to references to their contents are converted (never to a `&mut` for an `Rc`); a `&T` passed where `&mut T` is expected is E0202, and so is a first argument to `std.mem.swap`/`replace` that isn't a `&mut`. Patterns don't look into boxes or `Rc`s, so a pattern on one other than `_` or a variable is E0202, including a name of one of the variants of the enum inside (`match b { Empty => 0 }` with `b: Box[Shape]`): match on `*b` or `&*b`. Also `None`, `Ok(..)` or `Err(..)` where a different type is expected (`let x: int = None`), and `Some`, `None`, `Ok` or `Err` in a pattern on a type that has no such variant (`match n { None => 0 }` with `n: int`). Also a vector index that isn't an `int` (`v[i]` with `i: u8`; write `v[i.as_int()]`), a `vec[...]` literal whose elements have different types, and an empty `vec[]` where something other than a `Vec` is expected. Also a path passed to `read_file` by value (`read_file(path)`; write `read_file(&path)`) |
| E0203 | Wrong number of arguments in a function call, including the built-in functions: `read_line()` takes none and `read_file(&path)` one, and those of `Rc`: `Rc.new(value)`, `Rc.try_unwrap(r)` and `Rc.count(&r)` take one, `Rc.ptr_eq(&a, &b)` two |
| E0204 | Unknown type name, including a type parameter used outside the function, type or `impl` block that declares it. Also an unknown bound: a bound is one of `Copy`, `Clone`, `Eq` and `Ord` |
| E0205 | An integer literal out of range for its type, e.g. `let x: u8 = 256` |
| E0206 | The same name used for two parameters of one function |
| E0207 | A function name used as a value without calling it, including the built-in functions (`let f = read_line`), and functions with type arguments (`let f = id[int]`) |
| E0208 | Assignment to a `let` variable; declare it with `var` to make it mutable. Parameters and `self` can't be `var`: copy them into one first (`var s = self`) |
| E0209 | `break` or `continue` outside a loop |
| E0210 | `break` with a value inside `while`, `while let` or `for` (only `loop` can produce a value) |
| E0211 | No `fn main()`, or `main` has parameters, type parameters or a return type |
| E0212 | Two functions, or two types, with the same name, or a type named after a built-in type (`type int struct`, `type Box struct`, `type Option enum`, `type String struct`, `type Vec struct`). Also two methods of one type with the same name, even in `impl` blocks with different bounds; and a type parameter that is declared twice (`fn f[T, T]()`) or is named like a type (`fn f[int](x: int)`) |
| E0213 | The left side of `=` is not a variable, or a field or vector element of one |
| E0214 | Calling something that isn't a function. Also type arguments after a method name (`s.label[int](1)`): a method's type arguments always follow from the call |
| E0215 | `print`/`println`/`eprintln`/`panic` whose first argument isn't a string literal, including a `String` variable (`println(s)`; write `println("{}", s)`) |
| E0216 | A malformed format string (an unclosed `{`, or a stray `}`) |
| E0217 | The number of placeholders doesn't match the number of arguments, or `panic` got more than one argument |
| E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()`, a tuple, a struct, an `Option` or a `Vec`. Numbers, `bool`, `char` and `String` support `{}`. A type parameter doesn't, whatever its bounds |
| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true`, `-x` with `x: u8`, `*x` where `x` isn't a reference, a box or an `Rc`, `==` on two boxes or two `Rc`s (write `*a == *b`, or `Rc.ptr_eq(&a, &b)`), or an operator other than `==`, `!=`, `+` and `+=` on a `String` (`s < t`, `s -= t`). Also indexing something that isn't a vector (`s[0]` on a `String`), and `contains` on a vector whose elements have no `==` (a `Vec` of structs, enums, tuples, boxes, `Option`s or vectors). On a type parameter, `==`, `!=` and `contains` need the bound `Eq`, and `<`, `<=`, `>` and `>=` need `Ord`; no bound allows the other operators |
| E0221 | A struct literal, or a struct pattern without `..`, that leaves out some fields |
| E0223 | A struct literal or struct pattern that gives the same field twice |
| E0224 | A field that doesn't exist, in a field access, struct literal or struct pattern |
| E0225 | Calling a method or associated function that doesn't exist, including a method that `Option` or `Result` doesn't have (`o.map(...)`, `o.is_ok()` on an `Option`, `r.is_some()` on a `Result`), a `String` or `Vec` method that doesn't exist (`s.lines()`, `v.sort()`), a `String` or `Vec` associated function other than `new`, one of the functions of `Rc` called as a method (`r.count()`; write `Rc.count(&r)`), or a function that `std.mem` doesn't have (`std.mem.forget`). Also `.clone()` on a type parameter without the bound `Clone` or `Copy`, or on a type that contains one (`v.clone()` with `v: &Vec[T]`). A type parameter has no other methods |
| E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
| E0228 | A struct, or an enum variant, that declares the same field twice |
| E0229 | A struct or enum that contains itself directly, so its size would be infinite, also through a type argument (`type A struct { x: Pair[A, int] }`). Hold the inner value in a box, an `Rc` or a vector: `next: Box[Node]`, `next: Rc[Node]`, `kids: Vec[Node]` |
| E0230 | An `impl` block for a built-in type such as `int`, `Box`, `Rc`, `Option`, `Result`, `String` or `Vec`, including `impl[T] Vec[T]` |
| E0231 | A `self` parameter in a function outside an `impl` block |
| E0232 | A method called on the type (`Counter.get()`), or an associated function called on a value (`c.new()`) |
| E0233 | An enum that declares the same variant twice |
| E0234 | A variant that doesn't exist, e.g. `Shape.Triangle`, in an expression or a pattern |
| E0235 | A variant used in the wrong form: `Shape.Circle` without its fields, `Shape.Empty()` with parentheses, or a struct literal for an enum |
| E0236 | Wrong type arguments: a type that takes them written without any (`Box`, `Rc`, `Stack`) or with the wrong number (`Box[int, int]`, `Result[int]`), the wrong number in a call (`swapped[int](p)`), or type arguments on something that takes none: a type (`Point[int]`), a type parameter (`T[int]`), or a function that isn't generic. Also something in the brackets that isn't a type (`id[1](x)`), and a type argument that is or contains the type of an expression that never returns (`id(Some(panic("x")))`) |
| E0237 | Type annotations needed: `None`, `Ok(..)` or `Err(..)` where no type is expected, so the compiler can't tell which `Option` or `Result` it is (`let n = None`). Give the variable a type, `let n: Option[int] = None`, or pass the value where a type is expected. `Some(x)` doesn't need one. In an `if` or `match`, the first branch decides the type, so `if c { None } else { Some(1) }` needs an annotation too. Likewise an empty vector, `vec[]` or `Vec.new()`, with no `Vec` type expected (`let v = vec[]`; write `let v: Vec[int] = vec[]`). Also a call of a generic function, a struct literal or a variant whose arguments and expected type don't say what a type parameter is: `var s = Stack.new()`, even if a later line pushes a value. Write `Stack[int].new()`, or give the variable a type |
| E0238 | Misusing `?`: on a value that isn't an `Option` or a `Result` (including a reference or a box to one); `?` on an `Option` in a function that doesn't return an `Option`; `?` on a `Result` in a function that doesn't return a `Result`; or a `Result` whose error type isn't exactly the function's error type (`?` never converts errors) |
| E0239 | A `for` loop over something it can't iterate over. A vector by value (`for x in v` with `v: Vec[int]`): iterate over `&v` or `&mut v`, which make the loop variable a reference to each element. A range whose bounds aren't integers (`0.0..1.0`). Anything else, such as an `int` or a `String` (`for c in &s` with `s: String`; write `for c in &s.chars()`). A `for` loop iterates over an integer range `a..b`, or over a vector through a reference |
| E0240 | `std.mem.take` on a type that has no empty value to leave behind. It works on `String` (leaving `""`), `Option` (leaving `None`) and `Vec` (leaving an empty vector); for any other type, including a type parameter, use `std.mem.replace(&mut place, new_value)` |
| E0241 | A type argument that doesn't have what a [bound](19-generics.md#bounds) asks for: `twice("a")` with `fn twice[T: Copy](x: T)`, a method from an `impl` block whose bounds the type doesn't meet, or `Sorted[String]` with `type Sorted[T: Ord] struct`. In a generic function, the argument may be its own type parameter: add the bound there too |
| E0242 | A generic function or type that would need [endlessly many copies](19-generics.md#endless-types), because it uses itself with ever larger type arguments: `fn f[T](x: T) { f(vec[x]) }`, `type D[T] struct { x: Option[Box[D[Vec[T]]]] }`. It can also go through several functions or types, and is an error even if nothing uses them. Also a program that would end, but [needs far too many copies](19-generics.md#endless-types): more than 10,000 types from one declaration, 10,000 copies of one function, 100,000 copies of all functions together or 200,000 types |
| E0243 | The header of an `impl` block for a generic type that doesn't name the type's own parameters, each once and in order: `impl Stack[int]`, `impl Stack`, `impl[T] Stack[Vec[T]]`, `impl[A, B] Pair[B, A]`. Write `impl[T] Stack[T]` |

## Ownership (E03xx)

| Code | Meaning |
|---|---|
| E0301 | Using a value after it has been moved: read, borrowed, printed, matched, moved again, or a field of it assigned. Also reported when the move happens on only some paths (in one branch of an `if`, or in an earlier iteration of a loop). A value whose type is a type parameter moves too, unless the parameter has the bound `Copy`. Assign the variable a new value first, or move a `.clone()` |
| E0302 | Changing something you may not modify: `&mut x` or a `&mut self` method call on a `let` variable, or on something reached through a `&` reference; `&mut r` where `r` is a `&mut` parameter (pass `r` itself, and loop with `for x in r`); assigning through a `&` reference (`*r = 1`, `r.x = 1`, `self.x = 1` in a `&self` method). A `&mut` reached through a `&` reference counts as `&`: with `q: &&mut int`, `**q = 1`, `&mut **q`, passing `*q` as a `&mut` argument and matching on `*q` with a pattern that binds a `&mut` are all E0302. The value in an `Rc` can't be changed through any handle: `*r = v`, `r.x = 1`, `r.push(1)`, `&mut *r` and `for x in &mut *r` are E0302, also with `var r` and through a `&mut Rc[T]`. Change a copy, `(*r).clone()`, and put it in a new `Rc`: `r = Rc.new(copy)` |
| E0303 | Arguments of one call that borrow overlapping places in conflicting ways: a place borrowed `&mut` and also borrowed, read, moved or assigned by another argument (`swap(&mut a, &mut a)`, `grow(&mut p, p.x)`, `a.absorb(&mut a)`, the same `&mut` parameter passed twice), or a place borrowed `&` and also borrowed `&mut`, moved or assigned (`show(&p, p)`, `println("{} {}", n, { n = 2; 1 })`). The same applies to `std.mem.swap(&mut a, &mut a)`, `std.mem.replace(&mut p, p)` and `s.push_str(&s)`, and to the operands of `+`, `==` and `!=` on strings, which are borrowed: `s + { s = "x"; s }`. The left side of a string `+=` is borrowed `&mut` while the right side is evaluated, so the right side may read it (`s += s`) but not change it or the vector or box that holds it: `v[i] += { v.clear(); "x" }`, `*b += { b = Box.new("q"); "x" }`. A reference that comes out of a block, `if` or `loop` borrows what it points to: `both(loop { if c { break v }; spin() }, v)` and `mixed(&mut {b}.items, &b.items)` are E0303. A `&mut` reference passed as `&T` borrows shared; an explicit `&mut x` borrows mutably wherever it is passed. Different fields don't overlap, but all elements of a vector do, because an index is only known at run time: `f(&mut v[0], &v[1])` and `std.mem.swap(&mut v[0], &mut v[1])` are E0303 (use `v.swap(0, 1)`) |
| E0304 | Changing a place while the bindings of a `match`, `if let` or `while let` arm borrow from it: moving it, assigning to it, borrowing it `&mut` (also through a `&mut self` method or by passing the matched `&mut` reference on), or, when the bindings are `&mut`, borrowing or printing it. A `match` on an element of a vector (`match &v[0]`) borrows the whole vector, so `v.push(..)` in the arm is E0304. Change it through the bindings, or after the arm. The same applies to a `for` loop over a vector (`for x in &v`, `for x in &mut v`): in the whole body, including nested loops and matches, the vector can't be moved, assigned (nor its elements) or borrowed `&mut` (`v.push(x)`), and in a `&mut` loop it can't be borrowed `&` either (`v.len()`). Change the elements through the loop variable, or change the vector after the loop. A reference that comes out of a block, `if`, `match` or `loop` (`for x in {v}`, `match if c { v } else { w }`, `&{b}.items`) borrows every place it may point to. A borrow from the value in an `Rc` (`match &*r`, `for x in &*r`) borrows the handle `r`, which can't be moved, assigned or passed to `Rc.try_unwrap` meanwhile; other handles to the value can |
| E0305 | Moving a struct, enum, box, string or type parameter out of a reference: `*r`, `r.field` with `r: &T`, `self.field` in a `&self` method, calling a by-value `self` method through a reference (including `unwrap`, `unwrap_or`, `ok` and `err` on an `Option` or `Result`), or a `match`/`if let`/`while let` on `*r` whose pattern binds a struct or enum by value. Through a `&mut` reference, take the value out with `std.mem.replace(r, new_value)`, or with `std.mem.take(r)` for a `String`, an `Option` or a `Vec`. Also moving a value out of an `Rc` (`*r`, `r.field`, `r.into_name()` with a by-value `self`), which other handles may still need: copy it with `(*r).clone()`, or take it out with `Rc.try_unwrap(r)` |
| E0306 | Moving a struct, enum, box, string, vector or type parameter out of a field of a value (`p.name`, `t.0`, `f().0`), out of a box (`*b` or `*Box.new(p)`, or calling a by-value `self` method on a box), or out of a vector (`let s = v[0]`, `take(v[i])`, `match v[0]` on a non-Copy element), including a `match`, `if let`, `while let` or `let` pattern on a field or on `*b` that binds a struct or enum by value. Swap another value in with `std.mem.replace(&mut p.name, new_value)` (or `std.mem.take(&mut p.name)` for a `String` or an `Option`), copy the field with `.clone()`, take the whole value apart with a pattern, match on `&p.name`, take a box's value out with `Box.into_inner(b)`, or take an element out of a vector with `v.remove(i)` or `v.pop()` |
| E0307 | A `match` guard that moves a variable bound by its own arm, e.g. `Some(p) if consume(p)`. Borrow it in the guard instead |
| E0308 | A `match` guard that changes the value being matched: assigns to it or a part of it, borrows it `&mut` (including a `&mut self` method call or `std.mem.swap`), or moves it, e.g. `x if { b = Box.new(2); true }` in `match b`, or `*v = ...` in a guard of `match {v}`, where `{v}` yields the reference `v`. This applies to every guard. Make the change in the arm's body or before the `match` |
| E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`, `Box[&T]`); `&x` anywhere but a call argument, a `match`/`if let`/`while let` scrutinee or what a `for` loop iterates over; a `let`/`var` variable or a tuple that would hold a reference (including a `for` loop variable copied into one: `let y = x`). `Option` and `Result` can't hold one either: `Option[&T]`, `Result[&T, E]` and `Some(r)` with `r` a reference are E0310. Nor can a `Vec` or an `Rc`: `Vec[&T]`, `vec[r]`, `Rc[&T]` and `Rc.new(r)` are E0310. Nor can any type argument: `Stack[&int]`, and `id(r)` with `fn id[T](x: T)` and `r` a reference. Take a `&T` instead, `fn show[T](x: &T)`, and `show(r)` is fine |

E0301 is reported by the borrow checker, which runs after type checking: it only appears once a program has no other errors. So does E0242 for functions. `ferro check` finds functions that need endlessly many copies, but doesn't make the copies, so only `ferro build` and `ferro run` report that there are too many.

## Patterns (E04xx)

| Code | Meaning |
|---|---|
| E0401 | A `match` that doesn't cover every value; the message lists missing values, e.g. `None` or `Some(Err(_))` |
| E0403 | A `let` pattern, or the pattern of a `for` loop, that doesn't match every value, e.g. `let Circle(r) = s` or `for Some(x) in &options` |
| E0404 | An or-pattern whose alternatives bind different variables, e.g. `A(x) \| B` |
| E0405 | A variant pattern with the wrong number of fields, e.g. `Circle(a, b)` |
| E0406 | A pattern that binds the same name twice, e.g. `(x, x)` |
| E0407 | An empty range pattern (`10..=1`), or a range of `bool`s |

## Warnings (Wxxxx)

| Code | Meaning |
|---|---|
| W0402 | An unreachable `match` arm: the arms above it already match everything it matches |
| W0403 | An `if let` or `while let` whose pattern always matches |
