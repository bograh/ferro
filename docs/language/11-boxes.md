# 11. Boxes

A `Box[T]` holds a `T` on the heap. The box owns its value: when the box goes away, the value and its memory are freed with it (see [Drops](10-ownership.md#drops)). Boxes are how a type can contain itself, as lists and trees do.

## Making and using a box

`Box.new(value)` moves a value into a new box. `*b` is the value inside:

```ferro
fn main() {
    var b = Box.new(41)
    *b += 1
    println("{} {:?}", *b, b)      // 42 42
}
```

- **Reading.** `*b` reads the value if its type is Copy (scalars and tuples of them).
- **Writing.** `*b = v` and `*b += v` change the value in place. As with fields, this needs `var b`, or a box reached through a `&mut` reference.
- **Taking the value out.** `Box.into_inner(b)` moves the value out and frees the box. The box `b` moves into the call, so it can't be used afterwards (E0301).
- **Moving out with `*`.** Moving a struct, enum or box out of a box with `*b` is E0306. Use `Box.into_inner(b)`, or copy it with `(*b).clone()`.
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
    p.x = 10           // the same as (*p).x = 10
    p.shift(1)
    println("{:?}", p) // Point { x: 11, y: 5 }
}
```

A method that takes `self` by value can't be called on a box: that would move the value out of it (E0306). Write `Box.into_inner(b).method()`.

To pass the value in a box to a function that takes `&T`, write `&*b`, or `&**r` for `r: &Box[T]`. Automatic conversion from `&Box[T]` to `&T` is *planned*.

## Recursive types

A struct or enum can't contain itself directly (E0229), but it can contain a box of itself:

```ferro
type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

fn sum(l: &List) -> int {
    match l {
        Cons(head, tail) => head + sum(&**tail)
        Nil => 0
    }
}

fn main() {
    let l = List.Cons(1, Box.new(List.Cons(2, Box.new(List.Nil))))
    println("{} {:?}", sum(&l), l)    // 3 Cons(1, Cons(2, Nil))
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

A pattern on `*b` that would move a struct or enum out of the box is E0306, like `*b` itself.

## Cloning

`.clone()` on a box makes a new box with a copy of the value inside, and the clone of a struct, enum or tuple clones the boxes it holds. The copy and the original are independent:

```ferro
let a = Box.new(Box.new(7))
var c = a.clone()
**c = 8
println("{} {}", a, c)         // 7 8
```

`.clone()` on a box clones the box. To clone just the value inside, write `(*b).clone()`.

## Type arguments

`Box` is the only type that takes a type argument today. `Box` without one, `Box[A, B]`, or type arguments on any other type, such as `Point[int]`, is E0236. A box can't hold a reference (E0310), because references can't be stored. Generic types of your own are *planned* for v0.2.
