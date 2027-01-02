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

In a program of [several files](16-the-ferro-tool.md#files-and-directories), a label can be in another file than the problem. Its file follows a `:::`:

```
error[E0212]: the function `area` is defined multiple times
 --> shapes.fe:1:4
  |
1 | fn area(side: int) -> int { side * side }
  |    ^^^^ redefined here
  |
 ::: main.fe:3:4
  |
3 | fn area(w: int, h: int) -> int { w * h }
  |    ---- first defined here
```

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

Warnings (codes starting with `W`) print the same way, but with `warning[...]`. They don't stop the program from compiling. `ferro run`, `build`, `check` and `test` print them to stderr.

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
| E0101 | Expected one thing and found another. Common cases: two expressions on one line (`a b`), a `let` without a name, a bare `Self` as a pattern (write `Self.Variant` or `Self { .. }`), or `var` before something that isn't a name (`var _`, `var (a, b)`, `var Some(x)`: write `var` before each name) |
| E0102 | Expected an expression, e.g. after a trailing `+`. Also a closure in Rust's style, `\|x\| x + 1`, one that starts with `mut fn`, or a named function inside another one: write `let helper = fn(z: int) -> int { z }` |
| E0103 | A range outside the places it is allowed: `a..b` anywhere but what a `for` loop iterates over (`let r = 0..10`, `f(0..10)`), or `a..=b` anywhere but a pattern or a `for` loop's target (`let r = 0..=9`); also a `for` loop's range with a missing bound (`for i in n..`, `for i in ..n`) |

## Names and types (E02xx)

| Code | Meaning |
|---|---|
| E0201 | Unknown variable or function name. Also `std` used on its own (`let s = std`), or a module of `std` other than `std.mem`, `std.time` and `std.process` (`std.io.read()`): `std` functions are called by their full path, `std.mem.swap(...)`. Also a type, a type parameter or a trait used as a value (`let x = Stack[int]`, `let x = T`, `let x = Shape`) |
| E0202 | Mismatched types: the message says what was expected and what was found. For references passed to functions, only `&mut T` to `&T` and references to boxes and `Rc`s to references to their contents are converted (never to a `&mut` for an `Rc`); a `&T` passed where `&mut T` is expected is E0202, and so is a first argument to `std.mem.swap`/`replace` that isn't a `&mut`. Patterns don't look into boxes or `Rc`s, so a pattern on one other than `_` or a variable is E0202, including a name of one of the variants of the enum inside (`match b { Empty => 0 }` with `b: Box[Shape]`): match on `*b` or `&*b`. Also `None`, `Ok(..)` or `Err(..)` where a different type is expected (`let x: int = None`), and `Some`, `None`, `Ok` or `Err` in a pattern on a type that has no such variant (`match n { None => 0 }` with `n: int`). Also a vector index that isn't an `int` (`v[i]` with `i: u8`; write `v[i.as_int()]`), a `vec[...]` literal whose elements have different types, and an empty `vec[]` where something other than a `Vec` is expected. Also values of different types where a [`dyn` type](20-traits.md#making-one) would fit but isn't asked for (`vec[Box.new(circle), Box.new(rect)]`), and a `Vec[Box[Circle]]` for a `Vec[Box[dyn Shape]]`: only a box or an `Rc` of its own is converted. Also a path passed to `read_file` by value (`read_file(path)`; write `read_file(&path)`). Also a function whose type isn't the expected one, or a [closure](21-closures.md) with another number of parameters; a borrowed function where an owned one is needed, such as a `&fn()` parameter in a field; and a `&mut fn` passed as a `&fn`. Also the body of a [function that returns `!`](04-functions-and-control-flow.md#functions-that-never-return) that can reach its end, or a `return` in it: expected `!`, found `()` |
| E0203 | Wrong number of arguments in a function call, including the built-in functions: `read_line()` takes none and `read_file(&path)` one, and those of `Rc`: `Rc.new(value)`, `Rc.try_unwrap(r)` and `Rc.count(&r)` take one, `Rc.ptr_eq(&a, &b)` two. The same goes for calls of a [function in a variable or field](21-closures.md) |
| E0204 | Unknown type name, including a type parameter used outside the function, type or `impl` block that declares it. Also an unknown trait, in `impl Nope for Point` or as a bound: a bound is a trait of the program or one of `Copy`, `Clone`, `Eq`, `Ord`, `Hash` and `Display`. Also `!` anywhere but as the result type of a function, a function type or a closure: `fn f(x: !)`, `let x: ! = ..`, `Vec[!]`, `(int, !)` |
| E0205 | An integer literal out of range for its type, e.g. `let x: u8 = 256` |
| E0206 | The same name used for two parameters of one function |
| E0207 | A built-in function, or a method of a built-in type or trait, used as a [value](21-closures.md#function-types): `let f = println`, `v.map(String.len)`, `Clone.clone`. Wrap it in a closure: `v.map(fn(s) => s.len())` |
| E0208 | Assignment to a `let` variable; declare it with `var` to make it mutable. Parameters and `self` can't be `var`: copy them into one first (`var s = self`) |
| E0209 | `break` or `continue` outside a loop. Also inside a closure, for a loop around it: a closure can only end its own call, with `return` |
| E0210 | `break` with a value inside `while`, `while let` or `for` (only `loop` can produce a value) |
| E0211 | No `fn main()` in a program (`ferro check` of a directory and `ferro test` don't ask for one), or `main` has parameters, type parameters or a return type |
| E0212 | Two functions, or two types, with the same name, in one file or in two files of a directory, or a type named after a built-in type (`type int struct`, `type Box struct`, `type Option enum`, `type String struct`, `type Vec struct`). Also two methods of one type with the same name, even in `impl` blocks with different bounds; and a type parameter that is declared twice (`fn f[T, T]()`) or is named like a type or a trait (`fn f[int](x: int)`). Also a trait with the name of a type or of another trait, built-in ones included (`trait Eq { .. }`), two functions of one trait with the same name, and a function that an `impl` of a trait defines twice. Also a method with the name of a field of the same type that holds a function: `b.go(1)` could be either |
| E0213 | The left side of `=` is not a variable, or a field or vector element of one |
| E0214 | Calling something that isn't a function, such as a number. Also type arguments after a method name (`s.label[int](1)`): a method's type arguments always follow from the call |
| E0215 | `print`/`println`/`eprintln`/`format`/`panic` whose first argument isn't a string literal, including a `String` variable (`println(s)`; write `println("{}", s)`) |
| E0216 | A malformed format string (an unclosed `{`, or a stray `}`) |
| E0217 | The number of placeholders doesn't match the number of arguments. A `panic` without arguments has no placeholders: its text is printed as it is |
| E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()`, a tuple, an `Option` or a `Vec`. Numbers, `bool`, `char` and `String` support `{}`. A struct or an enum does if it [implements `Display`](20-traits.md#printing-your-own-types), and a type parameter if it has the bound `Display` |
| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true`, `-x` with `x: u8`, `*x` where `x` isn't a reference, a box or an `Rc`, or an arithmetic operator other than `+` and `+=` on a `String` (`s -= t`). Also comparing values of a type that doesn't implement [`Eq` or `Ord`](20-traits.md#comparing-and-hashing), or that has a part which doesn't: add `impl Eq for Point {}`. Also indexing something that isn't a vector (`s[0]` on a `String`), and `contains` on a vector whose elements have no `==`. On a type parameter, `==`, `!=` and `contains` need the bound `Eq`, and `<`, `<=`, `>` and `>=` need `Ord`; no bound allows the other operators |
| E0221 | A struct literal, or a struct pattern without `..`, that leaves out some fields |
| E0223 | A struct literal or struct pattern that gives the same field twice |
| E0224 | A field that doesn't exist, in a field access, struct literal or struct pattern |
| E0225 | Calling a method or associated function that doesn't exist, including a method that `Option` or `Result` doesn't have (`o.is_ok()` on an `Option`, `r.is_some()` on a `Result`), a `String` or `Vec` method that doesn't exist (`s.lines()`, `v.sort()`), a `String` or `Vec` associated function other than `new`, one of the functions of `Rc` called as a method (`r.count()`; write `Rc.count(&r)`), or a function that `std.mem`, `std.time` or `std.process` doesn't have (`std.mem.forget`, `std.process.quit`). Also `.clone()` on a type parameter without the bound `Clone` or `Copy`, or on a type that contains one (`v.clone()` with `v: &Vec[T]`), and `.eq()`, `.cmp()` or `.hash()` on a type that doesn't have [the trait](20-traits.md#comparing-and-hashing). A type parameter has no other methods than those of its bounds, and a type only those of traits it implements: the hint names a trait that has the method. Also a function that a trait doesn't have (`Shape.volume(&c)`) |
| E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
| E0228 | A struct, or an enum variant, that declares the same field twice |
| E0229 | A struct or enum that contains itself directly, so its size would be infinite, also through a type argument (`type A struct { x: Pair[A, int] }`). Hold the inner value in a box, an `Rc` or a vector: `next: Box[Node]`, `next: Rc[Node]`, `kids: Vec[Node]` |
| E0230 | An `impl` block for a built-in type such as `int`, `Box`, `Rc`, `Option`, `Result`, `String` or `Vec`, including `impl[T] Vec[T]`. A [trait](20-traits.md) of your own can have an `impl` for it, `impl Show for int` |
| E0231 | A `self` parameter in a function outside an `impl` block or a trait |
| E0232 | A method called on the type (`Counter.get()`), or an associated function called on a value (`c.new()`), also those of traits |
| E0233 | An enum that declares the same variant twice |
| E0234 | A variant that doesn't exist, e.g. `Shape.Triangle`, in an expression or a pattern |
| E0235 | A variant used in the wrong form: `Shape.Circle` without its fields, `Shape.Empty()` with parentheses, or a struct literal for an enum |
| E0236 | Wrong type arguments: a type that takes them written without any (`Box`, `Rc`, `Stack`) or with the wrong number (`Box[int, int]`, `Result[int]`), the wrong number in a call (`swapped[int](p)`), or type arguments on something that takes none: a type (`Point[int]`), a type parameter (`T[int]`), or a function that isn't generic. `chan` takes exactly one: `chan[int, bool](1)`. Also something in the brackets that isn't a type (`id[1](x)`), and a type argument that is or contains the type of an expression that never returns (`id(Some(panic("x")))`) |
| E0237 | Type annotations needed: `None`, `Ok(..)` or `Err(..)` where no type is expected, so the compiler can't tell which `Option` or `Result` it is (`let n = None`). Give the variable a type, `let n: Option[int] = None`, or pass the value where a type is expected. `Some(x)` doesn't need one. In an `if` or `match`, the first branch decides the type, so `if c { None } else { Some(1) }` needs an annotation too. Likewise an empty vector, `vec[]` or `Vec.new()`, with no `Vec` type expected (`let v = vec[]`; write `let v: Vec[int] = vec[]`). And a channel made without its type, `chan(10)`, where no `(Sender[T], Receiver[T])` is expected; write `chan[int](10)`. Also a call of a generic function, a struct literal or a variant whose arguments and expected type don't say what a type parameter is: `var s = Stack.new()`, even if a later line pushes a value. Write `Stack[int].new()`, or give the variable a type. The same goes for a function of a trait where nothing says what `Self` is, `let x = Unit.unit()`: write `int.unit()`. Also a parameter of a [closure](21-closures.md#closures) whose type nothing says, `let f = fn(x) => x`: write `fn(x: int) => x`; a closure whose first result is `None`, `Ok(..)` or `Err(..)`: write its result type, `fn(x: int) -> Option[int] { ... }`; and a trait's function used as a value where nothing says for which type, `let f = Shape.area` |
| E0238 | Misusing `?`: on a value that isn't an `Option` or a `Result` (including a reference or a box to one); `?` on an `Option` in a function that doesn't return an `Option`; `?` on a `Result` in a function that doesn't return a `Result`; or a `Result` whose error type isn't exactly the function's error type (`?` never converts errors). In a closure, the closure's own result type counts |
| E0239 | A `for` loop over something it can't iterate over. A vector in a box or an `Rc` by value (`for x in b` with `b: Box[Vec[int]]`): iterate over `&b` or `&mut b`. A range whose bounds aren't integers (`0.0..1.0`). A `Sender`. Anything else, such as an `int` or a `String` (`for c in &s` with `s: String`; write `for c in &s.chars()`). A `for` loop iterates over an integer range `a..b` or `a..=b`, a vector by value or through a reference, or a `Receiver` by value or through a reference |
| E0240 | `std.mem.take` on a type that has no empty value to leave behind. It works on `String` (leaving `""`), `Option` (leaving `None`) and `Vec` (leaving an empty vector); for any other type, including a type parameter, use `std.mem.replace(&mut place, new_value)` |
| E0241 | A type argument that doesn't have what a [bound](19-generics.md#bounds) asks for: `twice("a")` with `fn twice[T: Copy](x: T)`, an argument of [`assert_eq`](05-printing-panics-and-overflow.md#assert-and-assert_eq) whose type has no `Eq`, a method from an `impl` block whose bounds the type doesn't meet, or `Sorted[String]` with `type Sorted[T: Ord] struct`. In a generic function, the argument may be its own type parameter: add the bound there too. Also cloning a value with an impl of [`Drop`](20-traits.md#your-own-drop) and none of `Clone`, or one that contains such a value. Also an empty `impl Eq for Point {}`, or one of `Ord` or `Hash`, if a field has no `Eq`: give the field's type one, or write the method. Also a `Box`, an `Rc` or a reference that would become a [`dyn` type](20-traits.md#making-one) of a trait that the value doesn't have, and `.clone()` on a `Box[dyn Shape]`. Also a call of a trait's function for a type that doesn't implement the trait, such as `Shape.area(&p)`, or that doesn't because of a part of it: `v.area()` with `impl[T: Shape] Shape for Vec[T]` and a `Vec[int]`. A note names the part. Also `.clone()` on a [function](21-closures.md), or on something that contains one. Also `.clone()` on a [task](25-goroutines.md#tasks) or a [mutex](27-mutex.md#cloning-comparing-and-printing), or on something that contains one |
| E0242 | A generic function or type that would need [endlessly many copies](19-generics.md#endless-types), because it uses itself with ever larger type arguments: `fn f[T](x: T) { f(vec[x]) }`, `type D[T] struct { x: Option[Box[D[Vec[T]]]] }`. It can also go through several functions or types, and is an error even if nothing uses them. Also a program that would end, but [needs far too many copies](19-generics.md#endless-types): more than 10,000 types from one declaration, 10,000 copies of one function, 100,000 copies of all functions together or 200,000 types |
| E0243 | The header of an `impl` block for a generic type that doesn't name the type's own parameters, each once and in order: `impl Stack[int]`, `impl Stack`, `impl[T] Stack[Vec[T]]`, `impl[A, B] Pair[B, A]`. Write `impl[T] Stack[T]`. Also a type parameter that isn't part of the type in an `impl` of a trait: `impl[T, U] Show for Vec[T]` |
| E0260 | A trait where a type belongs, or the other way round: `fn f(s: Shape)` (write `fn f[T: Shape](s: T)` or `fn f(s: &dyn Shape)`), `impl Shape { .. }` without a type (write `impl Shape for Circle`), `impl Point for Circle`, `fn f[T: Point](x: T)` |
| E0261 | An `impl` of a trait without one of the methods that the trait declares without a body |
| E0262 | An `impl` of a trait with a function that the trait doesn't have. Put it into a block of its own, `impl Circle { .. }` |
| E0263 | A function in an `impl` of a trait with another signature than the trait declares: a different receiver, parameter type or result, or type parameters. The hint shows the right one |
| E0265 | Two `impl`s of the same trait for one type. All instances of a generic type count as one: `impl[T] Show for Stack[T]` and `impl[T: Eq] Show for Stack[T]` |
| E0266 | An `impl` of a trait for a type that [can't have it](20-traits.md#which-impls-are-allowed): a reference (`&int`), every type at once (`impl[T] Show for T`), only some instances of a type (`Vec[int]`, `(T, T)`), a built-in trait for a built-in type (`impl Display for int`), a `dyn` type or a box or an `Rc` of one, or `Copy` for any type. Also a function type, `impl Show for fn(int)`. And an `impl` in the [wrong package](23-packages.md#traits-and-impls): without a trait it belongs in that of its type, with one in that of the trait or the type |
| E0267 | A call that could mean the functions of [two traits](20-traits.md#two-traits-with-one-name), `x.name()` or `Type.name()`. Name the trait: `Shape.name(&x)` |
| E0268 | A trait that [can't be used with `dyn`](20-traits.md#which-traits-work), because one of its methods has no `&self` or `&mut self`, or mentions `Self` in its signature. The message names the method. Also `dyn Clone`, `dyn Copy`, `dyn Eq` and `dyn Ord`. Use a type parameter instead: `fn f[T: Eat](x: T)` |
| E0269 | A [`dyn` type](20-traits.md#where-dyn-can-be) where the size of a value must be known: anywhere but directly in a `Box`, an `Rc` or behind a reference (`x: dyn Shape`, `Vec[dyn Shape]`), as a type argument, also one that is found from the arguments (`look(s)` with `fn look[T](x: &T)` and `s: &dyn Shape`), and in `Box.into_inner`, `Rc.try_unwrap`, `*b = value` and `std.mem.swap(x, y)` on such values |
| E0270 | Calling `drop` of the built-in trait `Drop` (`x.drop()`, `Drop.drop(&mut x)`), or using `Drop` as a bound or a `dyn` type. Values are dropped by themselves. To drop one early, move it into a function |
| E0271 | An `impl` of `Drop` for only some instances of a generic type, such as `impl[T: Eq] Drop for Stack[T]` with `type Stack[T] struct`. It must have the bounds of the type and no others |
| E0272 | A part of traits that [isn't supported yet](20-traits.md#not-supported-yet): traits with type parameters, traits that build on others, types and constants in traits, methods with type parameters in a trait, and `dyn` types with several traits |

## Ownership (E03xx)

| Code | Meaning |
|---|---|
| E0301 | Using a value after it has been moved: read, borrowed, printed, matched, moved again, or a field of it assigned. Also reported when the move happens on only some paths (in one branch of an `if`, or in an earlier iteration of a loop). A value whose type is a type parameter moves too, unless the parameter has the bound `Copy`. Assign the variable a new value first, or move a `.clone()`. A closure that is stored takes the variables it uses, unless they are Copy and it only reads them, and so does one that gives a variable away in a method such as `unwrap_or_else`, even if it isn't called. A note points at the use inside the closure |
| E0302 | Changing something you may not modify: `&mut x` or a `&mut self` method call on a `let` variable, or on something reached through a `&` reference; `&mut r` where `r` is a `&mut` parameter (pass `r` itself, and loop with `for x in r`); assigning through a `&` reference (`*r = 1`, `r.x = 1`, `self.x = 1` in a `&self` method). A `&mut` reached through a `&` reference counts as `&`: with `q: &&mut int`, `**q = 1`, `&mut **q`, passing `*q` as a `&mut` argument and matching on `*q` with a pattern that binds a `&mut` are all E0302. The value in an `Rc` can't be changed through any handle: `*r = v`, `r.x = 1`, `r.push(1)`, `&mut *r` and `for x in &mut *r` are E0302, also with `var r` and through a `&mut Rc[T]`. Change a copy, `(*r).clone()`, and put it in a new `Rc`: `r = Rc.new(copy)`. Also a closure that changes something it captured where a `fn(..)` or `&fn(..)` is expected, and calling a `mut fn` that you may not modify: one in a `let` variable, or behind a `&`. And `var` on a pattern binding that is a reference into a value matched through a reference (`match &p { P { var name, .. } => ... }` with `name: String`): change the value through `*`, or clone it. A Copy part is copied, so `var` on it is allowed |
| E0303 | Arguments of one call that borrow overlapping places in conflicting ways: a place borrowed `&mut` and also borrowed, read, moved or assigned by another argument (`swap(&mut a, &mut a)`, `grow(&mut p, p.x)`, `a.absorb(&mut a)`, the same `&mut` parameter passed twice), or a place borrowed `&` and also borrowed `&mut`, moved or assigned (`show(&p, p)`, `println("{} {}", n, { n = 2; 1 })`). The same applies to `std.mem.swap(&mut a, &mut a)`, `std.mem.replace(&mut p, p)` and `s.push_str(&s)`, and to the operands of `+`, `==` and `!=` on strings, which are borrowed: `s + { s = "x"; s }`. The left side of a string `+=` is borrowed `&mut` while the right side is evaluated, so the right side may read it (`s += s`) but not change it or the vector or box that holds it: `v[i] += { v.clear(); "x" }`, `*b += { b = Box.new("q"); "x" }`. A reference that comes out of a block, `if` or `loop` borrows what it points to: `both(loop { if c { break v }; spin() }, v)` and `mixed(&mut {b}.items, &b.items)` are E0303. A `&mut` reference passed as `&T` borrows shared; an explicit `&mut x` borrows mutably wherever it is passed. Different fields don't overlap, but all elements of a vector do, because an index is only known at run time: `f(&mut v[0], &v[1])` and `std.mem.swap(&mut v[0], &mut v[1])` are E0303 (use `v.swap(0, 1)`). A closure passed to a call borrows what its body uses until the call returns, so `each(&v, fn(x) { v.push(*x) })` and `v.retain(fn(x) => x < v.len())` are E0303. So is an argument that borrows the function being called, `r.go(&mut r)` |
| E0304 | Changing a place while the bindings of a `match`, `if let` or `while let` arm borrow from it: moving it, assigning to it, borrowing it `&mut` (also through a `&mut self` method or by passing the matched `&mut` reference on), or, when the bindings are `&mut`, borrowing or printing it. A `match` on an element of a vector (`match &v[0]`) borrows the whole vector, so `v.push(..)` in the arm is E0304. Change it through the bindings, or after the arm. The same applies to a `for` loop over a vector (`for x in &v`, `for x in &mut v`): in the whole body, including nested loops and matches, the vector can't be moved, assigned (nor its elements) or borrowed `&mut` (`v.push(x)`), and in a `&mut` loop it can't be borrowed `&` either (`v.len()`). Change the elements through the loop variable, or change the vector after the loop. A reference that comes out of a block, `if`, `match` or `loop` (`for x in {v}`, `match if c { v } else { w }`, `&{b}.items`) borrows every place it may point to. A borrow from the value in an `Rc` (`match &*r`, `for x in &*r`) borrows the handle `r`, which can't be moved, assigned or passed to `Rc.try_unwrap` meanwhile; other handles to the value can. The body of a closure in the arm or the loop counts as well, and so does calling a function that the loop borrows |
| E0305 | Moving a struct, enum, box, string or type parameter out of a reference: `*r`, `r.field` with `r: &T`, `self.field` in a `&self` method, calling a by-value `self` method through a reference (including `unwrap`, `unwrap_or`, `ok` and `err` on an `Option` or `Result`), or a `match`/`if let`/`while let` on `*r` whose pattern binds a struct or enum by value. Through a `&mut` reference, take the value out with `std.mem.replace(r, new_value)`, or with `std.mem.take(r)` for a `String`, an `Option` or a `Vec`. Also moving a value out of an `Rc` (`*r`, `r.field`, `r.into_name()` with a by-value `self`), which other handles may still need: copy it with `(*r).clone()`, or take it out with `Rc.try_unwrap(r)` |
| E0306 | Moving a struct, enum, box, string, vector or type parameter out of a field of a value (`p.name`, `t.0`, `f().0`), out of a box (`*b` or `*Box.new(p)`, or calling a by-value `self` method on a box), or out of a vector (`let s = v[0]`, `take(v[i])`, `match v[0]` on a non-Copy element), including a `match`, `if let`, `while let` or `let` pattern on a field or on `*b` that binds a struct or enum by value. Swap another value in with `std.mem.replace(&mut p.name, new_value)` (or `std.mem.take(&mut p.name)` for a `String` or an `Option`), copy the field with `.clone()`, take the whole value apart with a pattern, match on `&p.name`, take a box's value out with `Box.into_inner(b)`, or take an element out of a vector with `v.remove(i)` or `v.pop()` |
| E0307 | A `match` guard that moves a variable bound by its own arm, e.g. `Some(p) if consume(p)`. Borrow it in the guard instead |
| E0308 | A `match` guard that changes the value being matched: assigns to it or a part of it, borrows it `&mut` (including a `&mut self` method call or `std.mem.swap`), or moves it, e.g. `x if { b = Box.new(2); true }` in `match b`, or `*v = ...` in a guard of `match {v}`, where `{v}` yields the reference `v`. This applies to every guard. Make the change in the arm's body or before the `match`. A closure in the guard that does one of these counts too |
| E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`, `Box[&T]`); `&x` anywhere but a call argument, a `match`/`if let`/`while let` scrutinee or what a `for` loop iterates over; a `let`/`var` variable or a tuple that would hold a reference (including a `for` loop variable copied into one: `let y = x`). `Option` and `Result` can't hold one either: `Option[&T]`, `Result[&T, E]` and `Some(r)` with `r` a reference are E0310. Nor can a `Vec`, an `Rc` or a channel: `Vec[&T]`, `vec[r]`, `Rc[&T]`, `Rc.new(r)`, `Sender[&T]` and `chan[&T](1)` are E0310. Nor can any type argument: `Stack[&int]`, and `id(r)` with `fn id[T](x: T)` and `r` a reference. Nor can `std.mem.drop`: `std.mem.drop(r)`. Take a `&T` instead, `fn show[T](x: &T)`, and `show(r)` is fine. Also a [closure](21-closures.md#what-a-closure-captures) that is stored and uses a reference or a borrowed function, a closure that returns a reference (`names.map(fn(n) => n)`), and `&f` where `f` already is a borrowed function |
| E0311 | A closure that may be called more than once moves a variable it captured, `run(fn() => name)`: the second call would find nothing there. Return a `.clone()`, or take the value out with `std.mem.take`. Also a closure that captured a number or another Copy value and gives the changed variable to a closure inside it. See [chapter 21](21-closures.md#what-a-closure-captures) |
| E0312 | A pattern that moves a part out of a value whose type implements [`Drop`](20-traits.md#your-own-drop): `let Guard { name } = g`, or `Some(Guard { name })` in a `match`. `drop` may need every part. Match on `&g`, take the value whole, or swap the part out: `std.mem.replace(&mut g.name, new_value)` |

E0301 is reported by the borrow checker, which runs after type checking: it only appears once a program has no other errors. So does E0242 for functions. `ferro check` finds functions that need endlessly many copies, but doesn't make the copies, so only `ferro build` and `ferro run` report that there are too many.

## Patterns (E04xx)

| Code | Meaning |
|---|---|
| E0401 | A `match` that doesn't cover every value; the message lists missing values, e.g. `None` or `Some(Err(_))`. Also a closure parameter written as a pattern that can fail (`fn(Some(n)) => n`): take the parameter whole, and use `match` or `if let` in the body |
| E0403 | A `let` pattern, or the pattern of a `for` loop, that doesn't match every value, e.g. `let Circle(r) = s` or `for Some(x) in &options` |
| E0404 | An or-pattern whose alternatives bind different variables, e.g. `A(x) \| B` |
| E0405 | A variant pattern with the wrong number of fields, e.g. `Circle(a, b)` |
| E0406 | A pattern that binds the same name twice, e.g. `(x, x)` |
| E0407 | An empty range pattern (`10..=1`), or a range of `bool`s |

## Packages and tests (E05xx)

[Chapter 23](23-packages.md) is about packages, and [chapter 24](24-testing.md) about tests.

| Code | Meaning |
|---|---|
| E0501 | A name that is [private](23-packages.md#public-and-private) to another package: a function, type, trait, method or field. Also a struct literal, or a pattern without `..`, for a struct with fields that are private there |
| E0502 | Packages that import each other in a [circle](23-packages.md#imports), or one that imports itself |
| E0503 | An import that can't be found or can't be used: no such package, one without `.fe` files or with a `main` function, one of another module, `std`, or any import without a `ferro.mod` |
| E0504 | An import with the [name](23-packages.md#when-names-meet) of another import, of a declaration of the package, of a type parameter or of something built in |
| E0505 | `pub` where it means nothing: before an `import` or an `impl`, on a variant or its fields, or on a function of a trait or of an `impl` of one |
| E0506 | A `pub` declaration that names a [private type or trait](23-packages.md#public-declarations-name-public-types) |
| E0507 | A [test](24-testing.md#tests), a function in a `_test.fe` file whose name starts with `test_`, that has parameters, type parameters or a result. Nothing could give it values or look at what it returns. If it is a helper, give it another name. Only `ferro test` reports this |
| E0508 | An import below a declaration. [Imports](23-packages.md#imports) stand at the top of a file |

## Goroutines (E06xx)

[Chapter 25](25-goroutines.md) is about goroutines.

| Code | Meaning |
|---|---|
| E0601 | A [goroutine that would borrow](25-goroutines.md#a-goroutine-owns-what-it-is-given): `go show(&p)`, `go p.describe()` where `describe` takes `&self` or `&mut self`, `go f()` where `f` is a `&fn()`, or a closure after `go` that captures a reference. The goroutine may run after the value it borrows is gone. Move the value in, or share it through an `Rc` |
| E0602 | `go` followed by something that isn't a call or a closure without parameters: `go p.n`, `go fn(x: int) { .. }`, a variant such as `go Some(3)`, or a built-in function such as `go println("hi")`. Put it in a closure: `go fn() { println("hi") }` |
| E0603 | A [`select`](26-channels.md#waiting-on-several-channels-select) arm that isn't `pattern = rx.recv() => ...` or `default => ...`, such as one that sends or `rx.recv() => ...` without a pattern; a second `default`; or a pattern that doesn't match every `Option[T]`, such as `Some(v) = rx.recv()`. Bind a name and `match` on it in the arm |

## Warnings (Wxxxx)

| Code | Meaning |
|---|---|
| W0402 | An unreachable `match` arm: the arms above it already match everything it matches |
| W0403 | An `if let` or `while let` whose pattern always matches |
| W0501 | An [import](23-packages.md#imports) that the file doesn't use |
