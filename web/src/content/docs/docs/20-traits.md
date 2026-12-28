---
title: Traits
description: "Methods that several types share: declaring traits, implementing them, bounds, dyn, and printing your own types."
sidebar:
  label: 20. Traits
---

A **trait** is a list of methods that a type can have. Types with the same trait can be used by the same [generic](19-generics.md) code, however different they are inside. Some traits are built in. Implementing them tells the compiler what to do with your types, for example how `{}` prints them.

## Declaring and implementing

A trait names its methods and leaves out their bodies. `impl Trait for Type` supplies them for one type:

```ferro
trait Shape {
    fn area(&self) -> f64
    fn scale(&mut self, by: f64)
}

type Circle struct { r: f64 }
type Rect struct { w: f64, h: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { 3.0 * self.r * self.r }
    fn scale(&mut self, by: f64) { self.r *= by }
}

impl Shape for Rect {
    fn area(&self) -> f64 { self.w * self.h }
    fn scale(&mut self, by: f64) {
        self.w *= by
        self.h *= by
    }
}

fn main() {
    var r = Rect { w: 2.0, h: 3.0 }
    r.scale(2.0)
    println("{} {}", r.area(), Circle { r: 1.0 }.area())    // 24 3
}
```

An impl must fit its trait exactly:

- **Every method without a body in the trait must be there** (E0261), and no others (E0262). Methods that only the type has go into an ordinary block, `impl Circle { .. }`.
- **The signatures must be the same** (E0263): the receiver, the types of the parameters and the result. Parameter names may differ.

A trait can't have the name of a type or of another trait (E0212). A trait isn't a type either: `fn f(s: Shape)` is E0260. To accept any type with the trait, use a bound, or a [`dyn`](#trait-objects-with-dyn) type.

## Traits as bounds

A trait works as a [bound](19-generics.md#bounds) on a type parameter. The body can then call the trait's methods:

```ferro
trait Shape {
    fn area(&self) -> f64
}

type Square struct { side: f64 }

impl Shape for Square {
    fn area(&self) -> f64 { self.side * self.side }
}

impl Shape for f64 {
    fn area(&self) -> f64 { 0.0 }
}

fn total[T: Shape](shapes: &Vec[T]) -> f64 {
    var sum = 0.0
    for s in shapes {
        sum += s.area()
    }
    sum
}

fn larger[T: Shape + Copy](a: T, b: T) -> T {
    if b.area() > a.area() { b } else { a }
}

fn main() {
    println("{}", total(&vec[Square { side: 1.0 }, Square { side: 2.0 }]))    // 5
    println("{}", larger(1.5, 2.5))                                           // 1.5
}
```

A type that lacks the trait is E0241 at the call. A call of a method that no bound of `T` offers is E0225, and the hint names the bound that would allow it. As with all generic code, each type gets its own copy of the function, so a call through a bound costs no more than a direct one.

All elements of a `Vec[T]` have the same type `T`, so `total` can't add up a mixed list of squares and circles. An enum with a variant for each shape can.

## Default methods

A method that has a body in the trait is a default. An impl can replace it or leave it out:

```ferro
trait Animal {
    fn name(&self) -> String
    fn sound(&self) -> String { "..." }
    fn speak(&self) -> String { self.name() + " says " + self.sound() }
}

type Fish struct {}
type Dog struct { name: String }

impl Animal for Fish {
    fn name(&self) -> String { "The fish" }
}

impl Animal for Dog {
    fn name(&self) -> String { self.name.clone() }
    fn sound(&self) -> String { "woof" }
}

fn main() {
    println("{}", Fish {}.speak())                  // The fish says ...
    println("{}", Dog { name: "Rex" }.speak())      // Rex says woof
}
```

A default method is checked once, for every type that may implement the trait. All it knows about `self` is the trait itself. So it can't use fields, and it treats `*self` as a value that moves: `fn copy(&self) -> Self { *self }` is E0305, even if every type with the trait is a number.

## `Self` and associated functions

In a trait, `Self` stands for the type that implements it. A function without a `self` parameter is an associated function, and is called on the type:

```ferro
trait Unit {
    fn unit() -> Self
    fn combine(self, other: Self) -> Self
}

impl Unit for int {
    fn unit() -> Self { 0 }
    fn combine(self, other: Self) -> Self { self + other }
}

impl Unit for String {
    fn unit() -> Self { "" }
    fn combine(self, other: Self) -> Self { self + other }
}

fn fold[T: Unit](items: Vec[T]) -> T {
    var items = items
    var all = T.unit()
    while let Some(x) = items.pop() {
        all = x.combine(all)
    }
    all
}

fn main() {
    println("{}", fold(vec[1, 2, 3]))           // 6
    println("{}", fold(vec["a", "b", "c"]))     // abc
    let zero: int = Unit.unit()
    println("{} {}", int.unit(), zero)          // 0 0
}
```

`T.unit()` and `int.unit()` say which type is meant. `Unit.unit()` leaves that to the expected type, and is E0237 if there is none.

A function of a trait is also a [value](21-closures.md#function-types). `Circle.area` and `T.area` are functions for one type, and `Shape.area` is one where the expected type says which: `shapes.map(Shape.area)` works on a `Vec[Circle]`. The methods of the built-in traits can't be used this way (E0207).

## Generic impls

An impl can cover every instance of a generic type. Bounds on its parameters say for which arguments it holds:

```ferro
trait Size {
    fn size(&self) -> int
}

impl Size for String {
    fn size(&self) -> int { self.len() }
}

impl[T: Size] Size for Vec[T] {
    fn size(&self) -> int {
        var sum = 0
        for x in self { sum += x.size() }
        sum
    }
}

impl[A: Size, B: Size] Size for (A, B) {
    fn size(&self) -> int { self.0.size() + self.1.size() }
}

fn main() {
    println("{}", vec[("ab", "c"), ("d", "")].size())    // 4
}
```

Here `Vec[(String, String)]` has the trait, but `Vec[int]` doesn't: calling `size` on one is E0241, with a note that the `int` is to blame.

## How a method is found

In `x.name()`, references to `x` don't matter. The compiler tries the type of `x`, then what is inside if that is a box or an `Rc`, and so on. The first type that has a method called `name` decides. In each type, its own methods come before those of traits:

```ferro
trait Greet {
    fn greet(&self) -> String
}

type Cat struct {}

impl Cat {
    fn greet(&self) -> String { "purr" }
}

impl Greet for Cat {
    fn greet(&self) -> String { "hello from a cat" }
}

fn meet[T: Greet](x: &T) -> String { x.greet() }

fn main() {
    let c = Box.new(Cat {})
    println("{}", c.greet())            // purr
    println("{}", Greet.greet(&*c))     // hello from a cat
    println("{}", meet(&*c))            // hello from a cat
}
```

`Greet.greet(&*c)` names the trait, so the type's own method is out of the question. The receiver becomes the first argument, written the way the method takes it: `&x`, `&mut x`, or `x` for a method with `self`. Generic code sees only the trait, so it runs the trait's method too.

## Two traits with one name

If two traits of a type have a method with the same name, `x.name()` is E0267. Name the trait instead:

```ferro
trait Pilot { fn call(&self) -> String }
trait Sailor { fn call(&self) -> String }

type Ann struct {}

impl Pilot for Ann { fn call(&self) -> String { "mayday" } }
impl Sailor for Ann { fn call(&self) -> String { "ahoy" } }

fn main() {
    let ann = Ann {}
    println("{} {}", Pilot.call(&ann), Sailor.call(&ann))    // mayday ahoy
    println("{}", ann.call())                                // error[E0267]: `Ann` has more than one `call`
}
```

## Which impls are allowed

A type implements a trait at most once (E0265), so there is never a choice between two impls. All instances of a generic type count as one type here. These rules follow, and breaking them is E0266:

| Impl | |
|---|---|
| `impl Show for int`, `impl Show for Point` | Allowed. A trait of your own can be implemented for any type, built-in ones included |
| `impl[T] Show for Vec[T]`, `impl[T: Show] Show for Vec[T]` | Allowed: every type argument is a parameter of its own |
| `impl Show for Vec[int]`, `impl[T] Show for (T, T)` | Not allowed: only some vectors, or some pairs. Wrap the type in a struct |
| `impl[T: Other] Show for T` | Not allowed: every type at once |
| `impl Show for dyn Shape`, `impl Show for Box[dyn Shape]` | Not allowed. Implement `Show` for the types themselves |
| `impl Show for &int` | Not allowed. Implement it for `int`; calls look through references |
| `impl Display for int`, `impl[T] Display for Vec[T]` | Not allowed: a built-in trait for a built-in type. Wrap the type in a struct |
| `impl Show for fn(int)` | Not allowed: [functions](21-closures.md) have no traits. Wrap the function in a struct |
| `impl Display for stock.Item`, where `stock` is another [package](23-packages.md#traits-and-impls) | Not allowed: an impl belongs in the package of the trait or of the type |
| `impl Copy for Point` | Not allowed: only [scalars and tuples of them](10-ownership.md#moves) are copied |

A type argument can't be a reference, and neither can `Self`: with `n: &int`, `n.show()` uses the impl for `int`.

## Printing your own types

`{}` works for types that have the built-in trait `Display`. Numbers, `bool`, `char` and `String` have it. For your own types, write the one method it wants, `to_string`:

```ferro
type Point struct { x: int, y: int }

impl Display for Point {
    fn to_string(&self) -> String {
        format("({}, {})", self.x, self.y)
    }
}

type Path struct { points: Vec[Point] }

impl Display for Path {
    fn to_string(&self) -> String {
        var s = ""
        for p in &self.points {
            if !s.is_empty() { s += " -> " }
            s += p.to_string()
        }
        s
    }
}

fn main() {
    let a = Point { x: 1, y: 2 }
    println("{} {:?}", a, a)                    // (1, 2) Point { x: 1, y: 2 }
    let path = Path { points: vec[a, Point { x: 3, y: 4 }] }
    println("{}", path)                         // (1, 2) -> (3, 4)
    println("{}", path.to_string().len())       // 16
}
```

[`format`](05-printing-panics-and-overflow.md#format) makes a `String` by the rules of `println`, which is usually the easiest way to write `to_string`.

- **`{}` calls `to_string`** in `print`, `println`, `eprintln` and `format`, and drops the string once it is printed. It looks through references, boxes and `Rc`s, so a `Box[Point]` prints like the `Point` in it.
- **`x.to_string()` works on every type with `Display`**, so `42.to_string()` is `"42"`.
- **`{:?}` needs no trait** and never calls `to_string`. It always shows what a value is made of.
- **Tuples, vectors, functions, `Option`, `Result` and `()` have no `Display`.** There is no one obvious way to print them for people, so choose one: wrap the value in a struct, or build the text where you print it.

`Display` is also a bound. A generic type has it if its impl says so:

```ferro
type Labelled[T] struct { label: String, value: T }

impl[T: Display] Display for Labelled[T] {
    fn to_string(&self) -> String { format("{}: {}", self.label, self.value) }
}

fn boxed[T: Display](x: &T) -> String {
    format("[{}]", x)
}

fn main() {
    println("{}", boxed(&5))                                            // [5]
    println("{}", boxed(&Labelled { label: "size", value: 2.5 }))       // [size: 2.5]
}
```

All arguments of `println` are evaluated first, from left to right. Then `to_string` runs for each `{}` that needs it, and only then is anything printed. If a `to_string` prints something itself, that comes out before the line, not in the middle of it. If one [panics](05-printing-panics-and-overflow.md#panic), nothing of the line is printed.

Printing a type without `Display` is E0218, and calling its `to_string` is E0225. The hint shows the impl to write.

## Comparing and hashing

Three built-in traits decide how values are compared and hashed:

| Trait | Method | What it gives a type |
|---|---|---|
| `Eq` | `eq(&self, other: &Self) -> bool` | `==`, `!=`, and `contains` on a vector |
| `Ord` | `cmp(&self, other: &Self) -> Ordering` | `<`, `<=`, `>`, `>=` |
| `Hash` | `hash(&self) -> uint` | a number for finding a value in a table, the same for equal values |

Your own structs and enums have none of them until you say so. An empty `impl` is enough:

```ferro
type Point struct { x: int, y: int }

impl Eq for Point {}
impl Ord for Point {}
impl Hash for Point {}

fn main() {
    let (a, b) = (Point { x: 1, y: 5 }, Point { x: 2, y: 0 })
    println("{} {} {}", a == b, a != b, a < b)          // false true true
    println("{}", vec[a, b].contains(&Point { x: 2, y: 0 }))   // true
}
```

An empty `impl` selects the compiler's version, which works part by part:

- **Structs and tuples** are compared field by field, in the order of their declaration. The first field that differs decides.
- **Enums** are compared by variant first: one that is declared earlier is less. Two values of the same variant are compared by their fields. So `None` is less than every `Some`, and every `Ok` is less than every `Err`.
- **Vectors** are compared like words in a dictionary: `vec[1, 2]` is less than `vec[1, 2, 0]` and less than `vec[2]`.
- **Strings** are compared byte by byte, which is also the order of their characters: `"Zoe" < "ann"`, since capital letters come first.
- **Boxes and `Rc`s** are compared by what they hold, and hash like it. [`Rc.ptr_eq`](18-rc.md) asks whether two handles share one value.

Every field must have the trait too, or the `impl` is E0241 and names the field. For a generic type, that takes a bound: `impl[T: Eq] Eq for Pair[T] {}`.

These built-in types have the traits already:

| Type | `Eq` | `Ord` | `Hash` |
|---|---|---|---|
| integers, `bool`, `char`, `String`, `Ordering` | yes | yes | yes |
| `f32`, `f64` | yes | yes | no |
| `()` | yes | no | yes |
| tuples, `Option`, `Result`, `Vec`, `Box`, `Rc` | if their parts do | if their parts do | if their parts do |
| functions | no | no | no |

A comparison on any other type is E0219. The message names the part that is missing the trait:

```console
error[E0219]: cannot apply operator `==` to type `Vec[(i64, Point)]`
 --> main.fe:5:19
  |
5 |     println("{}", v == w)
  |                   ^^^^^^
  = note: because `Point`, a part of `Vec[(i64, Point)]`, doesn't implement `Eq`
  = hint: add `impl Eq for Point {}`
```

Comparing never moves anything: both sides are only borrowed. They must have the same type, and operators don't look through references, so compare `*r == p` if `r` is a `&Point`.

### Writing your own version

Write the method to compare in another way. It then runs wherever a value of the type is compared, also inside other values: comparing two `Vec[Task]` calls the `eq` of `Task` for each pair of elements.

`cmp` returns an `Ordering`, a built-in enum with the variants `Less`, `Equal` and `Greater`:

```ferro
type Task struct { name: String, priority: int }

// The most urgent task first, then by name.
impl Ord for Task {
    fn cmp(&self, other: &Self) -> Ordering {
        match other.priority.cmp(&self.priority) {
            Equal => self.name.cmp(&other.name)
            different => different
        }
    }
}

fn main() {
    let sleep = Task { name: "sleep", priority: 1 }
    let eat = Task { name: "eat", priority: 3 }
    println("{} {:?}", eat < sleep, sleep.cmp(&eat))        // true Greater
    println("{}", vec[eat] <= vec[sleep])                   // true
}
```

`<`, `<=`, `>` and `>=` all come from `cmp`, and `!=` is the opposite of `eq`. `Eq` and `Ord` are separate: the compiler doesn't check that they agree, and a type can have either one alone.

The methods can be called on every type that has the trait, and as `Eq.eq(&a, &b)`, `Ord.cmp(&a, &b)` and `Hash.hash(&a)`. A method of the type itself with the same name comes first in `a.eq(..)`, but the operators only use the one in the `impl` of `Eq`.

### Hashing

`hash` makes a `uint` out of a value. It is what a hash map needs from its keys, together with `Eq`:

```ferro
type User struct { name: String, id: int, visits: int }

// Two values are the same user if their ids are.
impl Eq for User { fn eq(&self, other: &Self) -> bool { self.id == other.id } }
impl Hash for User { fn hash(&self) -> uint { self.id.hash() } }

fn main() {
    let before = User { name: "Ada", id: 7, visits: 1 }
    let after = User { name: "Ada", id: 7, visits: 2 }
    println("{} {}", before == after, before.hash() == after.hash())   // true true
    println("{}", ("a", 1).hash() == ("a", 2).hash())                  // false
}
```

- **Equal values must have equal hashes.** The compiler's versions of `Eq` and `Hash` fit together. If you write one of them, write the other: with an empty `impl Hash for User {}` above, equal users would have different hashes, because it also hashes `name` and `visits`. A map would then store both, or not find a user that is there. The compiler doesn't notice this.
- **To combine several fields, hash a tuple** of them: `(self.x, self.y).hash()`. Doing the arithmetic yourself soon overflows, which [panics](05-printing-panics-and-overflow.md#runtime-checks) in debug builds.
- **The hash is the same in every run**, so programs stay repeatable. The other side of that: somebody who chooses the keys can choose ones that all land in one place of a table and make it slow. Don't rely on `Hash` where strangers pick the keys and speed matters.
- **All bits of a hash are usable.** A table whose size is a power of two can take the lowest ones: `(key.hash() & 1023).as_int()`.
- **Floats have no `Hash`**, so they can't be keys: `NaN` isn't equal to itself, and would never be found again.

### Floats

`==` and `<` on two floats work as in other languages: `NaN` isn't equal to anything, and neither less nor greater. That also holds for a `T` that is a float, and `==` on two values that contain a `NaN` is false.

`cmp` has to give an answer for every pair, so it puts `NaN` before all numbers and says `Equal` for two of them. `<` on tuples, structs, vectors and other values with parts goes by `cmp`:

```ferro
let nan = 0.0 / 0.0
println("{} {} {:?}", nan == nan, nan < 1.0, nan.cmp(&1.0))   // false false Less
println("{} {}", vec[nan] == vec[nan], (nan, 1) < (1.0, 1))   // false true
```

### In generic code

As [bounds](19-generics.md#bounds), the traits allow a function to compare and hash values of any type that has them. The program's own versions run here too:

```ferro
fn largest[T: Ord + Clone](v: &Vec[T]) -> Option[T] {
    if v.is_empty() { return None }
    var best = 0
    for i in 1..v.len() {
        if v[i] > v[best] { best = i }
    }
    Some(v[best].clone())
}

fn main() {
    println("{:?} {:?}", largest(&vec["pear", "plum", "fig"]), largest(&vec[(1, 'a'), (1, 'b')]))
    // Some("plum") Some((1, 'b'))
}
```

An `eq`, `cmp` or `hash` that contradicts itself, such as a `cmp` that always answers `Less`, can make a program that relies on it wrong or panic, but never unsafe.

Comparing or hashing a chain of many thousand boxes can run out of stack, as [dropping it](18-rc.md) can.

## Cloning and dropping

`Clone` and `Drop` are the traits for what happens when a value is copied and when it goes away:

| Trait | Method | Runs |
|---|---|---|
| `Clone` | `clone(&self) -> Self` | for `.clone()`, and for each part of a larger value that is cloned |
| `Drop` | `drop(&mut self)` | when the value is [dropped](10-ownership.md#drops), before its fields are |

### Your own `clone`

Every type but [functions](21-closures.md) has a [`.clone()`](10-ownership.md#clone) that copies it field by field, without an impl. Write one if a copy should be something else:

```ferro
type Ticket struct { seat: int, copies: int }

impl Clone for Ticket {
    fn clone(&self) -> Self {
        Ticket { seat: self.seat, copies: self.copies + 1 }
    }
}

type Order struct { name: String, tickets: Vec[Ticket] }

fn twice[T: Clone](x: &T) -> (T, T) {
    (x.clone(), x.clone())
}

fn main() {
    let t = Ticket { seat: 7, copies: 0 }
    println("{:?}", t.clone())              // Ticket { seat: 7, copies: 1 }
    println("{:?}", Some(t.clone()).clone())    // Some(Ticket { seat: 7, copies: 2 })
    let order = Order { name: "Ann", tickets: vec[t] }
    println("{:?}", order.clone())          // Order { name: "Ann", tickets: [Ticket { seat: 7, copies: 1 }] }
    println("{:?}", twice(&order).1.tickets[0].copies)    // 1
}
```

The impl is used wherever a `Ticket` is cloned: in a struct, an enum, a tuple, a vector, a box, and in generic code. Only an [`Rc`](18-rc.md) is different, since its clone is another handle to the same value.

A method called `clone` in an ordinary block, `impl Ticket { .. }`, isn't part of the trait. `t.clone()` still calls it, but nothing else does: a vector of tickets and generic code don't know about it.

### Your own `drop`

`drop` is for cleaning up: giving back what the value stands for, or noting that it is gone.

```ferro
type Room struct { name: String }

impl Drop for Room {
    fn drop(&mut self) {
        println("leaving the {}", self.name)
    }
}

fn enter(name: String) -> Room {
    println("entering the {}", name)
    Room { name }
}

fn main() {
    let hall = enter("hall")
    if true {
        let kitchen = enter("kitchen")
        println("cooking")
    }
    let _ = enter("cellar")
    println("done")
}
```

```console
entering the hall
entering the kitchen
cooking
leaving the kitchen
entering the cellar
leaving the cellar
done
leaving the hall
```

It runs once for every value, at the points that [chapter 10](10-ownership.md#drops) lists: at the end of a block, on an early `return` or `?`, when a variable is overwritten, when a vector is cleared, or with the last handle of an `Rc`. Moving a value doesn't run it. The value may be changed in `drop`, and what is in its fields afterwards is dropped next, in the order of their declaration:

```ferro
type Room struct { name: String }
impl Drop for Room {
    fn drop(&mut self) { println("leaving the {}", self.name) }
}

type House struct { hall: Room, rooms: Vec[Room] }
impl Drop for House {
    fn drop(&mut self) {
        println("closing up")
        // From the last one to the first.
        while let Some(room) = self.rooms.pop() {}
    }
}

fn main() {
    let house = House {
        hall: Room { name: "hall" },
        rooms: vec[Room { name: "kitchen" }, Room { name: "attic" }],
    }
}
```

```console
closing up
leaving the attic
leaving the kitchen
leaving the hall
```

**Nobody calls `drop`.** `room.drop()` and `Drop.drop(&mut room)` are E0270, because the value would be dropped again later. `Drop` can't be a bound either. To drop a value early, move it into a function that does nothing with it:

```ferro
type Room struct { name: String }
impl Drop for Room {
    fn drop(&mut self) { println("leaving the {}", self.name) }
}

fn done[T](x: T) {}

fn main() {
    let room = Room { name: "hall" }
    done(room)                       // leaving the hall
    println("outside")               // outside
}
```

**A value with a `drop` stays whole.** A pattern can't move a part out of it (E0312), because `drop` may need all of it. Patterns that only copy a number, match on a reference, or take the whole value are fine:

```ferro
let Room { name } = room            // error[E0312]
match &room { Room { name } => println("{}", name) }    // fine: `name` is a reference
let name = std.mem.take(&mut room.name)    // fine with `var room`: leaves "" behind
```

**It isn't cloned automatically.** If the compiler copied a value that closes a file, the file would be closed twice. So `room.clone()` is E0241, and so is cloning anything that contains a `Room` other than in an `Rc`. If copies make sense, say how with an impl of `Clone`. An empty one, `impl Clone for Room {}`, asks for the copy field by field.

**For a generic type, the impl covers every instance.** It has the bounds of the type and no others: with `type Stack[T] struct`, write `impl[T] Drop for Stack[T]`. An impl for some instances only, `impl[T: Display] Drop for Stack[T]`, is E0271.

**`drop` is no guarantee.** A [panic](05-printing-panics-and-overflow.md#panic) ends the program at once, without dropping anything.

## Trait objects with `dyn`

A bound asks for one type at a time: every element of a `Vec[T]` has the same type. `dyn Shape` is the type for a value of *any* type with the trait `Shape`. Which one it is comes out only when the program runs:

```ferro
trait Shape {
    fn area(&self) -> f64
    fn grow(&mut self, by: f64)
    fn describe(&self) -> String { format("a shape of {}", self.area()) }
}

type Circle struct { r: f64 }
type Rect struct { w: f64, h: f64 }

impl Shape for Circle {
    fn area(&self) -> f64 { 3.0 * self.r * self.r }
    fn grow(&mut self, by: f64) { self.r += by }
}
impl Shape for Rect {
    fn area(&self) -> f64 { self.w * self.h }
    fn grow(&mut self, by: f64) { self.w += by }
    fn describe(&self) -> String { format("a rectangle, {} by {}", self.w, self.h) }
}

fn show(s: &dyn Shape) { println("{}", s.describe()) }

fn main() {
    var shapes: Vec[Box[dyn Shape]] = vec[
        Box.new(Circle { r: 1.0 }),
        Box.new(Rect { w: 2.0, h: 3.0 }),
    ]
    for s in &mut shapes { s.grow(1.0) }
    for s in &shapes { show(s) }
    // a shape of 12
    // a rectangle, 3 by 3
    show(&Circle { r: 2.0 })       // a shape of 12
    println("{:?}", shapes[0])     // Circle { r: 2.0 }
}
```

Methods are called as usual, default methods and `Shape.area(s)` included. `{:?}` prints the value with its own type. When the box goes away, the value inside is dropped as what it is, with its own [`drop`](#your-own-drop).

### Where `dyn` can be

Values of different types have different sizes, so a `dyn Shape` never stands alone. It is always what one of these four points to:

| Type | |
|---|---|
| `&dyn Shape` | a parameter that takes a reference to any shape, wherever it is stored |
| `&mut dyn Shape` | the same, for methods with `&mut self` |
| `Box[dyn Shape]` | a shape with one owner: for vectors, fields and results |
| `Rc[dyn Shape]` | a shape that is [shared](18-rc.md) |

Anywhere else it is E0269: `x: dyn Shape`, `Vec[dyn Shape]`, a field of that type. A type parameter can't stand for it either, so with `fn look[T](x: &T)` and `s: &dyn Shape`, `look(s)` is E0269. For the same reason the value can't leave its place, and no other can be put there:

```ferro
let s = *b                     // error[E0306], with b: Box[dyn Shape]
let s = Box.into_inner(b)      // error[E0269]
*b = Circle { r: 1.0 }         // error[E0269]
std.mem.swap(x, y)             // error[E0269], with x, y: &mut dyn Shape
b = Box.new(Circle { r: 1.0 }) // fine with `var b`: the whole box is replaced
```

### Making one

A `Box[Circle]` becomes a `Box[dyn Shape]` wherever that type is expected, and an `Rc[Circle]` becomes an `Rc[dyn Shape]`: in a `let` with a type, an argument, a field, a `return`, an element of a `vec[..]`, a branch of an `if`. The type must have the trait (E0241). The box moves, so the old variable can't be used afterwards (E0301):

```ferro
trait Shape { fn area(&self) -> f64 }
type Circle struct { r: f64 }
impl Shape for Circle { fn area(&self) -> f64 { 3.0 * self.r * self.r } }

fn boxed[T: Shape](x: T) -> Box[dyn Shape] { Box.new(x) }

fn unit(round: bool) -> Option[Box[dyn Shape]] {
    if round { Some(Box.new(Circle { r: 1.0 })) } else { None }
}

fn main() {
    let c = Box.new(Circle { r: 2.0 })
    let s: Box[dyn Shape] = c              // `c` has moved
    let shared: Rc[dyn Shape] = Rc.new(Circle { r: 3.0 })
    let again = shared.clone()             // the same circle
    println("{} {} {}", s.area(), again.area(), Rc.count(&shared))    // 12 27 2
    println("{} {}", boxed(Circle { r: 1.0 }).area(), unit(false).is_none())    // 3 true
}
```

A reference becomes a `&dyn Shape` only as the argument of a call: `show(&circle)`, or `show(&b)` with a `Box[Circle]`, an `Rc[Circle]` or a `Box[dyn Shape]`. Three things don't convert:

- **What is inside something else.** A `Vec[Box[Circle]]` is no `Vec[Box[dyn Shape]]` (E0202), and neither is one behind a reference: `&Box[Circle]` for `&Box[dyn Shape]`. Make the vector with the type it should have, as above.
- **Values without a stated type.** `vec[Box.new(circle), Box.new(rect)]` is E0202. Say what you want: `let v: Vec[Box[dyn Shape]] = vec[..]`.
- **Back again.** Nothing turns a `Box[dyn Shape]` into a `Box[Circle]`, or into a `dyn` type of another trait. If you need to know which type it is, use an [enum](08-enums.md) instead.

### Which traits work

A method is called without knowing what `Self` is. So each method of the trait must have `&self` or `&mut self`, and not mention `Self` anywhere else (E0268, which names the method):

```ferro
trait Eat { fn eat(self) }                         // takes a value of unknown size
trait Make { fn make() -> int }                    // no value to go by
trait Same { fn same(&self, other: &Self) -> bool }  // `other` could be of another type

fn f(x: Box[dyn Eat]) {}       // error[E0268]
```

Of the built-in traits, `dyn Display` and `dyn Hash` work. `Clone`, `Eq` and `Ord` return or take another `Self`. What follows from that:

- **A `Box[dyn Shape]` has no `.clone()`** (E0241). Use an `Rc[dyn Shape]`, whose handles can be cloned, or give the trait a method like `fn copy(&self) -> Box[dyn Shape]`.
- **`==`, `<` and `.hash()` aren't there**, and `{}` only works for `dyn Display`. A `dyn` type has its own trait and no others.

A trait can't be implemented for `dyn Shape`, `Box[dyn Shape]` or `Rc[dyn Shape]` (E0266).

### A bound or `dyn`?

| `fn show[T: Shape](s: &T)` | `fn show(s: &dyn Shape)` |
|---|---|
| The compiler makes a copy of the function for each type it is used with | One function for all types |
| All elements of a `Vec[T]` have one type | A `Vec[Box[dyn Shape]]` can mix them |
| `T` can be stored, returned, and have more bounds: `[T: Shape + Clone]` | Only what the trait offers; one trait at a time |

Calling through `dyn` looks the method up in a table when the program runs. That costs little, but the C compiler can't inline the call. Take a bound unless you need to mix types.

## Not supported yet

The compiler recognizes these and says so (E0272):

- **Traits that build on others**, `trait Child: Base`. Ask for both where you need them: `[T: Child + Base]`.
- **Traits with type parameters**, `trait Into[T]`, and methods with type parameters of their own in a trait.
- **Types and constants in traits**, `type Item` and `let size: int`. An associated function without parameters can stand in for a constant.
- **`dyn` types with several traits**, `&dyn Shape + Display`. Declare a trait with the methods of both.

There are no traits for operators, so `+` can't be defined for your own types, and no bound allows arithmetic on a `T`.

## Example

[`examples/traits.fe`](../../../../../examples/traits.fe) prints lists of different types as tables with aligned columns, through one trait that says what the rows of a table look like. [`examples/pipeline.fe`](../../../../../examples/pipeline.fe) puts a chain of steps of different types together while it runs, with `dyn`.
