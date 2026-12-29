---
title: Generics
description: "Functions and types that work for many types: type parameters, type arguments and bounds."
sidebar:
  label: 19. Generics
---

`Vec[T]` holds elements of any type, and `Option[T]` may hold a value of any type. Your own functions and types can leave types open in the same way. The open types are **type parameters**, written in square brackets after the name.

## Generic functions

```ferro
fn swapped[A, B](pair: (A, B)) -> (B, A) {
    let (a, b) = pair
    (b, a)
}

fn last[T](v: Vec[T]) -> Option[T] {
    var v = v
    v.pop()
}

fn main() {
    println("{:?}", swapped((1, "one")))  // ("one", 1)
    println("{:?}", last(vec[1, 2, 3]))   // Some(3)
    println("{:?}", last(vec["a", "b"]))  // Some("b")
}
```

Inside the function, a type parameter is a type like any other. It can be used in parameters, results, variables and other types, such as `Vec[T]` or `Option[(T, T)]`. By convention its name is one capital letter.

A type parameter can't share its name with a type or with another parameter that is in scope (E0212). `main` can't have any (E0211).

## Generic types

Structs and enums take type parameters after their name:

```ferro
type Pair[A, B] struct {
    first: A
    second: B
}

type Tree[T] enum {
    Leaf
    Node(left: Box[Tree[T]], value: T, right: Box[Tree[T]])
}

fn size[T](t: &Tree[T]) -> int {
    match t {
        Leaf => 0
        Node(l, _, r) => size(l) + 1 + size(r)
    }
}

fn main() {
    let p = Pair { first: 1, second: "one" }  // a `Pair[int, String]`
    println("{} {}", p.first, p.second)       // 1 one
    println("{:?}", p)                        // Pair { first: 1, second: "one" }

    let one = Tree.Node(Box.new(Leaf), 'x', Box.new(Leaf))  // a `Tree[char]`
    println("{} {:?}", size(&one), one)                     // 1 Node(Leaf, 'x', Leaf)
}
```

`Pair[int, String]` and `Pair[String, int]` are different types, and neither can be used where the other is expected (E0202). Where a type is written out, it needs all of its type arguments: `fn f(p: Pair)` and `Pair[int]` are E0236.

Patterns never take type arguments, because the matched value already has a type: write `Pair { first, .. }` and `Node(l, x, r)`.

## Methods

An `impl` block for a generic type names the parameters twice. `impl[T]` declares them, and `Stack[T]` hands them to the type:

```ferro
type Stack[T] struct {
    items: Vec[T]
}

impl[T] Stack[T] {
    fn new() -> Self {
        Self { items: vec[] }
    }

    fn push(&mut self, x: T) {
        self.items.push(x)
    }

    fn pop(&mut self) -> Option[T] {
        self.items.pop()
    }

    // A type parameter of the method's own.
    fn label[L](self, label: L) -> (L, Stack[T]) {
        (label, self)
    }
}

fn main() {
    var s: Stack[int] = Stack.new()
    s.push(1)
    s.push(2)
    println("{:?} {:?}", s.pop(), s)     // Some(2) Stack { items: [1] }
    println("{:?}", s.label("numbers"))  // ("numbers", Stack { items: [1] })
}
```

Inside the block, `Self` means `Stack[T]`.

The header must name the type's own parameters, each once and in the type's order. A block for only some types, such as `impl Stack[int]` or `impl[T] Stack[Vec[T]]`, is E0243. A type can have several `impl` blocks, but not two methods with the same name (E0212).

## Type arguments

Ferro works out the type arguments of a call, a struct literal or an enum variant from two things: the values you pass, and the type that the context expects. Code that comes later doesn't count. An empty stack that is filled on the next line still needs a type:

```ferro
fn main() {
    var s = Stack.new()  // error[E0237]: can't tell what `T` is
    s.push(1)
}
```

Give the variable a type, as above, or write the type arguments in brackets after the name:

```ferro
fn none[T]() -> Option[T] { None }

fn main() {
    let a = Stack[int].new()
    let b = Stack[String] { items: vec[] }
    let c = Tree[u8].Leaf
    let d = none[Vec[int]]()
    println("{:?} {:?} {:?} {:?}", a, b, c, d)  // Stack { items: [] } Stack { items: [] } Leaf None
}
```

- **All or none.** `f[int](x)` for a function with two type parameters is E0236.
- **No type arguments after a method name.** A method's own parameters, like `L` in `label`, always follow from the call.
- **`f[int](x)` and `v[i]` look alike.** The name before the bracket decides. If it is a variable, the brackets hold an index. If it is a function or a type, they hold type arguments.
- **Number literals adapt.** With `fn pick[T](a: T, b: T) -> T` and `x: u8`, `pick(x, 1)` is a `u8`. If only literals are given, `T` is `int` or `f64`.

## Bounds

Most generic code only moves values around. A type parameter can stand for any type, so without further information the body can't copy a `T`, compare two of them, or take one out of a vector:

```ferro
fn first[T](v: &Vec[T]) -> T {
    v[0]  // error[E0306]: cannot move out of `v[0]`
}
```

This would be fine for `int`, but not for `String`: the vector and the caller would both own the same text. A **bound** says what the function needs. It goes after the parameter, with `+` between several:

```ferro
fn first[T: Clone](v: &Vec[T]) -> T {
    v[0].clone()
}

fn largest[T: Ord + Copy](v: &Vec[T]) -> Option[T] {
    if v.is_empty() { return None }
    var best = v[0]
    for x in v {
        if *x > best { best = *x }
    }
    Some(best)
}

fn count[T: Eq](v: &Vec[T], wanted: &T) -> int {
    var n = 0
    for x in v {
        if *x == *wanted { n += 1 }
    }
    n
}

fn main() {
    let words = vec["to", "be", "or", "not", "to", "be"]
    println("{} {}", first(&words), count(&words, &"be"))             // to 2
    println("{:?} {:?}", largest(&vec[3, 9, 2]), largest(&vec[0.5]))  // Some(9) Some(0.5)
}
```

These bounds are built in:

| Bound | What it lets the body do | Types that have it |
|---|---|---|
| `Copy` | use a value again after moving it, read it out of a reference or a vector; also `.clone()` | numbers, `bool`, `char`, `()`, and tuples of these |
| `Clone` | `.clone()` | every type, except those with a [`Drop`](20-traits.md#your-own-drop) and no `Clone` of their own |
| `Eq` | `==`, `!=`, `.eq()`, and `contains` on a vector | numbers, `bool`, `char`, `()`, `String`, types with an `impl`, and built-in types made of these |
| `Ord` | `<`, `<=`, `>`, `>=`, `.cmp()` | as `Eq`, without `()` |
| `Hash` | `.hash()` | as `Eq`, without floats |
| `Display` | `{}` and `.to_string()` | numbers, `bool`, `char`, `String`, and types that [say how they print](20-traits.md#printing-your-own-types) |

The [traits](20-traits.md) of your program are bounds as well: `T: Shape` allows the methods that `Shape` declares, and explain the other rows in full.

A bound gives only what its row says. `T: Ord` doesn't allow `==`; write `T: Ord + Eq` for both.

Without any bound, the body can still:

- move a `T`, return it, drop it, and store it in a field, tuple, box, vector or `Option`;
- borrow it with `&` and `&mut`, and assign a new value through a `&mut T`;
- pass it to `std.mem.swap` and `std.mem.replace`;
- print it with `{:?}`.

Everything else is an error in the body, and the hint names the bound that would allow it:

```console
error[E0219]: cannot apply operator `==` to type `T`
 --> main.fe:2:5
  |
2 |     a == b
  |     ^^^^^^
  = hint: add a bound: `T: Eq`
```

No built-in bound allows arithmetic or `std.mem.take`. A function that adds up numbers of any type needs a [trait](20-traits.md) of your own with a method for it. A `T` has no fields and can't be matched on, except by a variable or `_`.

A generic body is checked once, where it is written. Calling the function with a new type can't cause an error inside it. A type that lacks a bound is an error at the call:

```ferro
fn twice[T: Copy](x: T) -> (T, T) { (x, x) }

fn main() {
    println("{:?}", twice(1.5))  // fine: (1.5, 1.5)
    println("{:?}", twice("a"))  // error[E0241]: `String` doesn't implement `Copy`
}
```

`.clone()` on a `T` uses the type's impl of [`Clone`](20-traits.md#your-own-clone) if it has one. A method called `clone` that isn't in such an impl is never called by generic code.

### Bounds on `impl` blocks and types

An `impl` header can add bounds. Its methods then exist only for types that have them, and the rest of the type stays usable for all:

```ferro
impl[T: Clone] Stack[T] {
    fn peek(&self) -> Option[T] {
        if self.items.is_empty() { return None }
        Some(self.items[self.items.len() - 1].clone())
    }
}

impl[T: Eq] Stack[T] {
    fn has(&self, x: &T) -> bool {
        self.items.contains(x)
    }
}
```

A bound can also be part of a type: `type Sorted[T: Ord] struct { items: Vec[T] }`. The type can then only be written with arguments that have the bound, in `impl` headers too: `impl[T: Ord] Sorted[T]`. Bounds on the `impl` blocks that need them are usually more convenient.

## No references as type arguments

A type argument can't be a reference or contain one (E0310):

```ferro
fn id[T](x: T) -> T { x }

fn bad(name: &String) {
    println("{}", id(name))  // error[E0310]: a type argument can't be or contain a reference
}
```

Generic code may put a `T` in a field or a vector, and [references can't be stored](10-ownership.md#where-references-can-be). If a function only needs to look at a value, let it take a `&T`. Then `T` is the type behind the reference, and the call is fine:

```ferro
fn show[T](x: &T) {
    println("<{:?}>", x)
}

fn greet(name: &String) {
    show(name)
}

fn main() {
    greet(&"Ada")  // <"Ada">
}
```

## Endless types

A generic function may call itself, and a generic type may contain itself through a box or a vector. The type arguments can't grow each time around, because the compiler would need endlessly many versions. That is E0242, even if nothing uses the function or type:

```ferro
fn nest[T](x: T, depth: int) {
    if depth > 0 {
        nest(vec[x], depth - 1)  // error[E0242]: `T`, `Vec[T]`, `Vec[Vec[T]]`, ...
    }
}
```

```ferro
type Deep[T] struct {
    inner: Option[Box[Deep[Vec[T]]]]  // error[E0242]: the same, in a type
}
```

The compiler looks at the types only. It doesn't notice that `depth` would end the recursion in `nest`.

Copies can also multiply. If every type in a row of thirty mentions the next one as both `Next[Vec[T]]` and `Next[Box[T]]`, the last one is needed in a billion versions. The compiler stops at 10,000 types from one declaration, or 10,000 copies of one function, and that is E0242 too. Ordinary programs don't come near these limits.

## One copy for each type

The compiler makes a separate copy of a generic function for each combination of type arguments that the program uses: `first(&words)` and `first(&numbers)` call two different functions. The same goes for types.

- **Generic code is as fast as code written by hand** for one type. Nothing is boxed, and nothing is looked up while the program runs.
- **Each copy takes time to compile and space in the executable.** A generic function that is never called is still checked for errors, but adds nothing to the executable. `ferro check` doesn't make the copies at all.
- **Panics report the line in the generic function**, whichever copy they come from.

## Example

[`examples/generics.fe`](../../../../../examples/generics.fe) builds a priority queue that works for any type of item and any type of priority, and uses it to plan work and to sort a list.
