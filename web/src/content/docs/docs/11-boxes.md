---
title: Boxes
description: "Box[T]: values on the heap, recursive types and deterministic drops."
sidebar:
  label: 11. Boxes
---

A `Box[T]` holds a `T` on the heap. The box owns its value: when the box goes away, the value and its memory are freed with it (see [Drops](10-ownership.md#drops)). Boxes are how a type can contain itself, as lists and trees do. For a value with several owners, see [Sharing with Rc](18-rc.md).

## Making and using a box

`Box.new(value)` moves a value into a new box. `*b` is the value inside:

```ferro
fn main() {
    var b = Box.new(41)
    *b += 1
    println("{} {:?}", *b, b)  // 42 42
}
```

- **Reading.** `*b` reads the value if its type is Copy (scalars and tuples of them).
- **Writing.** `*b = v` and `*b += v` change the value in place. As with fields, this needs `var b`, or a box reached through a `&mut` reference.
- **Taking the value out.** `Box.into_inner(b)` moves the value out and frees the box. The box `b` moves into the call, so it can't be used afterwards (E0301).
- **Moving out with `*`.** Moving a struct, enum or box out of a box with `*b` is E0306. Use `Box.into_inner(b)`, swap another value in with `std.mem.replace(&mut *b, v)` (see [Swapping and replacing values](10-ownership.md#swapping-and-replacing-values)), or copy it with `(*b).clone()`.
- **Printing.** `{}` and `{:?}` print the value inside the box, as in Rust.

The type in a `let` annotation flows into `Box.new`: `let b: Box[u8] = Box.new(200)` boxes a `u8`.

A box moves like a struct; it is never copied implicitly.

## Fields and methods through boxes

Field access and method calls look through boxes, and through references, as many levels as there are:

```ferro
type Point struct {
    x: int
    y: int
}

impl Point {
    fn shift(&mut self, d: int) {
        self.x += d
        self.y += d
    }
}

fn main() {
    var p = Box.new(Point { x: 3, y: 4 })
    p.x = 10  // the same as (*p).x = 10
    p.shift(1)
    println("{:?}", p)  // Point { x: 11, y: 5 }
}
```

A method that takes `self` by value can't be called on a box: that would move the value out of it (E0306). Write `Box.into_inner(b).method()`.

A box can be passed where a reference to its contents is expected: `&b` (with `b: Box[T]`) or a `r: &Box[T]` can be passed to a `&T` parameter, and `&mut b` to a `&mut T` parameter. See [Passing references to functions](10-ownership.md#passing-references-to-functions).

A `Box[dyn Shape]` holds a value of any type that has the trait `Shape`. That is how one vector can hold values of different types: see [Trait objects with `dyn`](20-traits.md#trait-objects-with-dyn). Such a value can't be moved out of its box, and the box can't be cloned.

## Recursive types

A struct or enum can't contain itself directly (E0229), but it can contain a box of itself:

```ferro
type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

fn sum(l: &List) -> int {
    match l {
        Cons(head, tail) => head + sum(tail)  // `tail` is a `&Box[List]`
        Nil => 0
    }
}

fn main() {
    let l = List.Cons(1, Box.new(List.Cons(2, Box.new(List.Nil))))
    println("{} {:?}", sum(&l), l)  // 3 Cons(1, Cons(2, Nil))
}
```

Methods often read better on recursive types, because they look through the boxes on their own:

```ferro
type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int, right: Box[Tree])
}

impl Tree {
    fn sum(&self) -> int {
        match self {
            Leaf => 0
            Node(l, v, r) => l.sum() + v + r.sum()
        }
    }
}
```

## A binary search tree

Putting it together: a tree that is built by value, changed in place, and read through references.

```ferro
type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int, right: Box[Tree])
}

// Takes the tree and returns a new one that holds `v`.
fn insert(t: Tree, v: int) -> Tree {
    match t {
        Leaf => Node(Box.new(Leaf), v, Box.new(Leaf))
        Node(l, x, r) => {
            if v < x {
                Node(Box.new(insert(Box.into_inner(l), v)), x, r)
            } else {
                Node(l, x, Box.new(insert(Box.into_inner(r), v)))
            }
        }
    }
}

// The same, in place: the tree is moved out from behind `t`, and the new
// one is put back.
fn insert_at(t: &mut Tree, v: int) {
    let old = std.mem.replace(t, Leaf)
    *t = insert(old, v)
}

fn contains(t: &Tree, v: int) -> bool {
    match t {
        Leaf => false
        Node(l, x, r) => {
            if v < x {
                contains(l, v)  // `l` is a `&Box[Tree]`, passed as `&Tree`
            } else if v > x {
                contains(r, v)
            } else {
                true
            }
        }
    }
}

fn walk(t: &Tree) {
    match t {
        Leaf => {}
        Node(l, v, r) => {
            walk(l)
            print("{} ", v)
            walk(r)
        }
    }
}

fn main() {
    var t = Tree.Leaf
    t = insert(t, 5)
    t = insert(t, 2)
    insert_at(&mut t, 8)
    let copy = t.clone()  // a deep copy: every node is new
    insert_at(&mut t, 1)
    walk(&t)  // 1 2 5 8
    println("")
    println("{} {}", contains(&t, 1), contains(&copy, 1))  // true false
    println("{:?}", copy)                                  // Node(Node(Leaf, 2, Leaf), 5, Node(Leaf, 8, Leaf))
}
```

When the tree is dropped at the end of `main`, every node is freed with it. [`examples/bintree.fe`](../../../../../examples/bintree.fe) is a longer version of this program.

## Patterns and boxes

Patterns don't look into boxes. A box is matched as a whole, by `_` or by a variable. To match what is inside, match on `*b`, or on `&*b` to bind references:

```ferro
fn describe(b: Box[Shape]) {
    match &*b {
        Circle(r) => println("circle {}", r)
        _ => println("something else")
    }
}
```

Any other pattern on the box itself is E0202. That includes a bare name that is a variant of the boxed enum: `match b { Empty => 0 }` would otherwise be a variable `Empty` that matches every box, so it is an error that points you to `*b`:

```ferro
match b {
    Empty => 0  // error[E0202]: expected `Box[Shape]`, found variant `Shape.Empty`
    _ => 1
}
```

A pattern on `*b` that would move a struct or enum out of the box is E0306, like `*b` itself.

## Cloning

`.clone()` on a box makes a new box with a copy of the value inside, and the clone of a struct, enum or tuple clones the boxes it holds. The copy and the original are independent (only an [`Rc`](18-rc.md#cloning-values-that-hold-an-rc) in the box stays shared):

```ferro
let a = Box.new(Box.new(7))
var c = a.clone()
**c = 8
println("{} {}", a, c)  // 7 8
```

`.clone()` on a box clones the box. To clone just the value inside, write `(*b).clone()`. Both use the boxed type's impl of `Clone` if it has one (see [`.clone()`](10-ownership.md#clone)).

## Type arguments

`Box` takes exactly one type argument. `Box` without one and `Box[A, B]` are E0236, and so are type arguments on a type that takes none, such as `Point[int]`. A box can't hold a reference (E0310), because references can't be stored. Types of your own can take type arguments too: see [Generics](19-generics.md).
