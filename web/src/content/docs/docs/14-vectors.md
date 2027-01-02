---
title: Vectors
description: "Vec[T]: literals, methods, indexing, bounds checks and loops."
sidebar:
  label: 14. Vectors
---

`Vec[T]` is a growable list of values of one type, stored on the heap. A vector owns its elements: it is moved rather than copied, `.clone()` copies it with every element, and when it is dropped it drops its elements and frees its memory.

```ferro
fn total(v: &Vec[int]) -> int {
    var sum = 0
    for x in v {
        sum += *x
    }
    sum
}

fn main() {
    var v = vec[3, 1, 2]
    v.push(10)
    v[0] = 30
    println("{:?} {}", v, total(&v))  // [30, 1, 2, 10] 43
}
```

## Making a vector

| Form | Makes |
|---|---|
| `vec[a, b, c]` | a vector holding `a`, `b` and `c`, in that order |
| `vec[]` | an empty vector |
| `Vec.new()` | an empty vector |

The elements of a literal must have one type, joined like the arms of an `if`: `vec[1, 2]` is a `Vec[int]`, and `vec[1, true]` is E0202. The elements are moved into the vector.

An empty vector needs its element type from the context, from a type annotation, a parameter or a field. Without one it is E0237:

```ferro
let a: Vec[String] = vec[]   // fine
let b: Vec[int] = Vec.new()  // fine
fill(Vec.new())              // fine when `fill` takes a `Vec[...]`
let c = vec[]                // error[E0237]: type annotations needed
```

`vec[` always starts a literal: `vec` followed by `[` is never read as indexing a variable named `vec`. Give such a variable another name.

`Vec` takes exactly one type argument (`Vec` alone is E0236), and is a built-in name, so `type Vec ...` is E0212 and `impl Vec` is E0230.

## Methods

| Method | Receiver | Returns |
|---|---|---|
| `Vec.new()` | | an empty `Vec[T]` |
| `len()` | `&self` | `int`: the number of elements |
| `is_empty()` | `&self` | `bool`: whether `len()` is 0 |
| `push(x: T)` | `&mut self` | `()`: moves `x` to the end |
| `pop()` | `&mut self` | `Option[T]`: the last element, moved out, or `None` if the vector is empty |
| `insert(i: int, x: T)` | `&mut self` | `()`: moves `x` in at index `i`, shifting the later elements up; `i` may be `len()` |
| `remove(i: int)` | `&mut self` | `T`: the element at `i`, moved out; the later elements shift down |
| `swap(i: int, j: int)` | `&mut self` | `()`: exchanges two elements |
| `clear()` | `&mut self` | `()`: drops every element, leaving the vector empty |
| `contains(x: &T)` | `&self` | `bool`: whether an element is `==` to `*x` |
| `map(f)`, `filter(f)`, `retain(f)`, `sort_by(f)` | | see [below](#methods-that-take-a-function) |

```ferro
var stack: Vec[String] = Vec.new()
stack.push("a")
stack.push("b")
stack.insert(0, "z")
println("{:?} {}", stack, stack.contains(&"a"))  // ["z", "a", "b"] true
while let Some(top) = stack.pop() {
    println("{}", top)  // b, then a, then z
}
```

- **Receivers.** The methods work on a vector, through references and boxes, and on vector elements and fields (`grid[0].push(1)`, `t.kids.len()`). The `&mut self` methods need a mutable place (E0302), as for any `&mut self` method.
- **`contains`** needs an element type that has `==` (E0219 otherwise). For a struct or enum that takes an `impl` of `Eq`. To look for something else, such as one field, compare in a loop.
- **Bad indices panic.** `insert` with an index above `len()`, and `remove` or `swap` with one at or past `len()` or below 0, panic with Rust's messages: `insertion index (is 5) should be <= len (is 2)`, `removal index (is 2) should be < len (is 2)`, and, for `swap`, the [indexing message](#bounds-checks).
- **Other methods** are E0225. `Vec` has no `{}`, so `println("{}", v)` is E0218: print it with `{:?}`.

## Methods that take a function

| Method | Receiver | `f` | What it does |
|---|---|---|---|
| `map(f)` | `&self` | `fn(x) -> U` | returns a `Vec[U]` with `f(x)` for each element `x` |
| `filter(f)` | `self` | `fn(x) -> bool` | takes the vector, and returns it with only the elements for which `f` is true |
| `retain(f)` | `&mut self` | `fn(x) -> bool` | the same in place: drops the elements for which `f` is false |
| `sort_by(f)` | `&mut self` | `fn(x, x) -> bool` | sorts the elements; `f(a, b)` says whether `a` belongs before `b` |

`f` is a [function or a closure](21-closures.md). It gets each element as a `&T`, or as a `T` if the elements are Copy, such as numbers:

```ferro
type City struct { name: String, people: int }

fn main() {
    let nums = vec[5, 2, 8]
    println("{:?}", nums.map(fn(n) => n * n))             // [25, 4, 64]
    println("{:?}", nums.clone().filter(fn(n) => n > 4))  // [5, 8]

    var cities = vec[
        City { name: "Accra", people: 2 },
        City { name: "Lagos", people: 15 },
        City { name: "Lome", people: 2 },
    ]
    cities.sort_by(fn(a, b) => a.people > b.people)
    println("{:?}", cities.map(fn(c) => c.name.clone()))  // ["Lagos", "Accra", "Lome"]
    cities.retain(fn(c) => c.people > 2)
    println("{}", cities.len())  // 1
}
```

- **`sort_by` is stable:** elements that `f` puts neither before the other, such as Accra and Lome, stay in order. So to sort by name within a size, sort by name first and by size after that. Use `<` or `>`, not `<=`: `f(a, a)` should be false.
- **`f` can compare anything.** `v.sort_by(fn(a, b) => *a < *b)` sorts strings, and any other elements with [`Ord`](20-traits.md#comparing-and-hashing). Its cost grows like that of a merge sort, `n log n`, with one buffer of the size of the vector. If `f` contradicts itself, the order is unspecified, but every element is still there, exactly once.
- **The vector is borrowed meanwhile.** A closure passed to `map` can't change the vector, and one passed to `retain` or `sort_by` can't look at it (E0303): `v.retain(fn(x) => x < v.len())` needs `let n = v.len()` before it.
- **`map` returns new values, not references.** `names.map(fn(n) => n)` is E0310 when the elements are strings: write `n.clone()`.
- **`filter` takes the vector.** Call it on `v.clone()` to keep the original, or use `retain`. Through a reference it is E0305.
- **In [generic code](19-generics.md)**, the elements are passed as `&T`, unless `T` has the bound `Copy`.

## Comparing

Two vectors of the same type can be compared if their elements can. They are equal if they have the same length and equal elements. `<` and the others go by the first element that differs, and a vector that ends first is less:

```ferro
println("{} {}", vec[1, 2] == vec[1, 2], vec[1, 2] < vec[1, 2, 0])  // true true
println("{}", vec["b"] < vec["a", "z"])                             // false
```

See [chapter 20](20-traits.md#comparing-and-hashing).

## Indexing

`v[i]` is the element at index `i`, counting from 0. The index must be an `int` (E0202): convert other integer types with [`as_int()`](02-values-and-variables.md#no-implicit-conversions). Only vectors can be indexed: a `String` or anything else is E0219. Indexing looks through references and boxes, so `r[0]` works with `r: &Vec[int]`.

`v[i]` is a place, like a variable or a field:

- **Reading** copies a Copy element: `let n = v[0]`.
- **Writing** replaces the element and drops the old one: `names[1] = "new"` frees the string that was there. Writing needs `var v` (E0208) or a `&mut` reference.
- **Compound assignment** reads and writes the element: `v[1] += 5`.
- **Borrowing.** `&v[i]` and `&mut v[i]` can be passed to functions, like `&p.x`.
- **Nesting.** Indexing and fields combine: `v[i].x`, `grid[i][j]`, `ps[0].name.push('!')`, `t.kids[0].kids.len()`.

```ferro
var grid = vec[vec[1, 2], vec[3]]
grid[1].push(4)
grid[0][1] = 20
println("{:?}", grid)  // [[1, 20], [3, 4]]
```

In an assignment, the index is evaluated before the value: `v[f()] = g()` calls `f`, then `g`. The bounds check happens after both, when the element is written.

### Bounds checks

An index below 0 or at or past `len()` panics, at the indexing expression:

```console
panic at main.fe:3:5: index out of bounds: the len is 2 but the index is 2
```

This holds wherever the element is used, including a `println` argument and a `==` operand: `println("{} {}", v[9], f())` panics at `v[9]`, before `f` is called.

As with other panics, the program exits with status 101.

### Elements can't be moved out

A non-Copy element can't be moved out of a vector (E0306), because it would leave a hole. This includes `let s = v[0]`, passing `v[0]` to a function that takes the value, and `match v[0]` on a non-Copy element. Instead:

- remove it with `v.remove(i)` or `v.pop()`;
- copy it with `v[i].clone()`;
- swap another value in with `std.mem.replace(&mut v[i], x)`, or take it with [`std.mem.take(&mut v[i])`](13-strings.md#stdmemtake) when the element type has an empty value;
- borrow it: `&v[i]`, or `match &v[i] { ... }`.

```ferro
var names = vec["a", "b", "c"]
let s = names[0]                             // error[E0306]
let t = names[0].clone()                     // fine
let u = std.mem.replace(&mut names[1], "x")  // fine: names is ["a", "x", "c"]
let w = names.remove(2)                      // fine: names is ["a", "x"]
```

### Aliasing

An index is only known when the program runs, so for the [aliasing rules](10-ownership.md#aliasing) every element of a vector is the same place: `v[0]` and `v[1]` overlap, and both overlap `v`. In one call, a `&mut v[i]` can't be passed next to any other use of `v`:

```ferro
fn both(a: &mut int, b: &int) { ... }

both(&mut v[0], &v[1])                  // error[E0303]
std.mem.swap(&mut v[0], &mut v[1])      // error[E0303]: use `v.swap(0, 1)`
show(&v[0], &v[1])                      // fine: both shared
v.push(v[0])                            // fine: `v[0]` is read before `push` borrows `v`
```

A `match` that borrows an element borrows the vector too: inside `match &v[0] { x => ... }`, changing `v` is E0304.

## Iterating

A [`for` loop](04-functions-and-control-flow.md#for) goes through a vector's elements in order. Through a reference, it borrows the vector, and the loop variable is a reference to each element. By value, it consumes the vector, and the loop variable is each element, moved out:

| Loop | Loop variable | Can change the elements | `v` after the loop |
|---|---|---|---|
| `for x in &v` | `x: &T` | no | unchanged |
| `for x in &mut v` | `x: &mut T` | yes, through `x`; needs `var v` (E0302) | changed |
| `for x in v` | `x: T` | the elements are yours | gone (E0301) |

```ferro
var names = vec["ann", "bob"]
for n in &mut names {
    n.push('!')  // `n` is a `&mut String`
}
for n in &names {
    println("{} ({} bytes)", n, n.len())
}
```

As with any reference, write `*x` to get a Copy element's value (`sum += *x`) or to assign to it (`*x = 0`), while field access and method calls look through `x` by themselves (`n.push('!')`, `p.x`). A pattern takes each element apart the way [matching on a reference](10-ownership.md#matching-on-references) does: in `for (name, n) in &pairs`, `name` is a `&String` and `n` a copied `int`.

What comes after `in` can be:

- **Any vector place:** a variable, a field (`&self.items`), an element (`&grid[0]`), or a box holding a vector.
- **A reference to a vector**, such as a `&Vec[T]` or `&mut Vec[T]` parameter, without another `&`: `for x in v` with `v: &Vec[int]`. A `&mut` reference gives `&mut T` elements; a `&mut` reached through a `&` gives only `&T`.
- **A temporary**, such as `&s.chars()` or `&make_list()`. It is made once, lives until the loop ends, and is dropped after it, or when `return` leaves the loop.

A vector by value, `for x in v` with `v: Vec[T]`, or a temporary such as `for w in make_list()`, is consumed. The loop works on Copy and non-Copy elements and on a `Vec[T]` of a type parameter `T`. When `break`, `return` or `?` leaves it early, the elements not reached are dropped after the loop, from the last one back, and the vector's memory is freed; every element is dropped exactly once. A vector in a box or an `Rc` can't be consumed this way (E0239): iterate over `&b` or `&mut b`.

### The vector is borrowed for the whole loop

The length is read once, before the first iteration, and the loop variable points into the vector. So while the loop runs, the vector must stay as it is. Inside the body, changing the vector is E0304, as it is while a [match binding borrows](10-ownership.md#while-a-loop-variable-borrows-e0304) from it:

- moving it, assigning to it or to one of its elements, and borrowing it `&mut`, which includes `push`, `pop`, `clear` and every other `&mut self` method;
- with `&mut v`, also borrowing it `&`, which includes `v.len()`, `v.contains(..)` and printing it.

```ferro
for x in &v {
    println("{} of {}", x, v.len())  // fine: reading next to a `&` loop
    v.push(*x)                       // error[E0304]: `x` borrows from `v`
}
for x in &mut v {
    *x += 1                 // fine: through the loop variable
    println("{}", v.len())  // error[E0304]: `x` mutably borrows `v`
}
```

This also holds inside nested loops and matches in the body: an inner `for y in &v` inside `for x in &mut v` is E0304. Read what you need before the loop (`let n = v.len()`), or make the changes after it. To change a vector while walking through it, loop over the indices with `while` instead.

## Ownership

`Vec[T]` is not Copy, whatever `T` is. Everything in [chapter 10](10-ownership.md) applies:

- **Moves.** `let w = v` moves `v`; using `v` afterwards is E0301. Passing a vector to a function that takes `Vec[T]` moves it, and a function can return it.
- **`.clone()`** copies the vector and clones every element. Changing the copy, or the elements of the copy, doesn't change the original.
- **Drops.** A dropped vector drops its elements in order, then frees its buffer. `clear()` drops the elements and keeps the vector usable; assigning to `v[i]` drops the old element.
- **No references inside.** Vectors own their elements, so `Vec[&int]` and `vec[&x]` are E0310.
- **`std.mem.take(&mut v)`** takes the vector and leaves an empty one behind. It works on elements too: `std.mem.take(&mut rows[0])` with `rows: Vec[Vec[int]]`.

### Recursive types

A struct or enum may contain itself through a `Vec`, as through a `Box`, because the vector's elements are on the heap:

```ferro
type Tree struct {
    name: String
    kids: Vec[Tree]
}

fn count(t: &Tree) -> int {
    var n = 1
    for kid in &t.kids {
        n += count(kid)
    }
    n
}
```

## Printing

`{:?}` prints the elements with `{:?}`, in brackets: `[1, 2, 3]`, `["a", "b"]`, `[Some(1), None]`, `[[1, 2], []]`. `{}` is E0218.

## Strings into vectors

Two `String` methods return vectors (see [chapter 13](13-strings.md#methods)):

```ferro
println("{:?}", "héllo".chars())                 // ['h', 'é', 'l', 'l', 'o']
println("{:?}", " a  b\tc ".split_whitespace())  // ["a", "b", "c"]
```

## Planned

- Iterators, and `for` loops that take a vector by value.
- Slices, and the other methods of Rust's `Vec`.
