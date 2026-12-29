---
title: Packages
description: "Modules, imports, what is public and what is private, and impls across packages."
sidebar:
  label: 23. Packages
---

A program can be split into **packages**. Each has a public side that the others use, and a private side that can change without breaking them. A small program needs none of this: [one file, or the files of one directory](16-the-ferro-tool.md#files-and-directories), is enough.

```
shop/
    ferro.mod       module shop
    main.fe
    stock/
        item.fe
        shelf.fe
```

```ferro
// stock/item.fe
pub type Item struct {
    pub name: String
    count: int
}

impl Item {
    pub fn new(name: String) -> Item { Item { name, count: 0 } }

    pub fn count(&self) -> int { self.count }

    // Never below zero, whatever other packages do.
    pub fn add(&mut self, n: int) {
        self.count = at_least_zero(self.count + n)
    }
}

fn at_least_zero(n: int) -> int { if n < 0 { 0 } else { n } }
```

```ferro
// main.fe
import shop.stock

fn main() {
    var nails = stock.Item.new("nails")
    nails.add(30)
    nails.add(-50)
    println("{}: {}", nails.name, nails.count())    // nails: 0
}
```

## Modules and packages

**A package is a directory.** All `.fe` files directly in it belong to it. They see each other's declarations, in any order and without an import.

**A module is a tree of packages** with a file called `ferro.mod` at its root. The file says what the module is called, on one line. Apart from that, it can only have blank lines and `//` comments:

```
module shop
```

A package's path is the name of the module, followed by the directories down to it: `shop.stock` above, and `shop.stock.food` for `stock/food/`. The package in the root directory is `shop`.

- `ferro` looks for `ferro.mod` in the directory of the program and above it. So it works from every directory of a module.
- Every part of a path must be a Ferro name. A directory `word-count` can hold a program, but nothing can import it.
- Directories whose names start with `.` or `_` are never packages.
- A directory with a `ferro.mod` of its own is another module, together with everything below it. Modules can't import each other yet.
- A name in another directory is a name in another package: `stock/` and `stock/food/` have nothing in common but the path.

A `ferro.mod` that can't be understood is an error without a code, which names the file and the line.

## Imports

```ferro
import shop.stock
import shop.text.table as t
```

An import gives the file one name, that of the package: the last part of its path, or the one after `as`. Everything in the package is reached through it:

| | |
|---|---|
| A function | `stock.total(&items)`, and `stock.total` as a [value](21-closures.md#function-types) |
| A type | `stock.Item`, `stock.Shelf[int]` |
| A function of a type | `stock.Item.new("nails")` |
| A struct literal | `stock.Size { w: 2, h: 3 }` |
| A variant | `stock.Kind.Tool`, or [only `Tool`](08-enums.md#creating-values) where the type is known |
| A trait | `T: stock.Priced`, `impl stock.Priced for Bread`, `dyn stock.Priced`, `stock.Priced.price(&x)` |
| In a pattern | `stock.Kind.Tool => ..`, `stock.Size { w, h } => ..` |

- Imports stand at the top of a file, before any declaration (E0508).
- **An import holds for its own file only.** The other files of the package need their own.
- An import that the file doesn't use is a warning (W0501), unless it is [there for the methods of a trait](#traits-and-impls).
- Names can't be imported one by one, and there is no import of everything.
- `std` needs no import: `std.mem.swap(..)` works everywhere.

What can't be found or used is E0503: a package that doesn't exist or has no `.fe` files, one of another module, and a package with a `main` function, which is a program and not there for others.

**Packages can't import each other in a circle** (E0502). The error names all of them:

```
error[E0502]: packages import each other in a circle: `shop.stock` -> `shop.orders` -> `shop.stock`
 --> orders/order.fe:1:1
  |
1 | import shop.stock
  | ^^^^^^^^^^^^^^^^^ this closes the circle
  |
 ::: stock/item.fe:1:1
  |
1 | import shop.orders
  | ------------------ `shop.stock` imports `shop.orders` here
  = hint: move what both need to a package that imports neither
```

### When names meet

The name of an import can't be that of another import in the file, of a function, type or trait of the package, of a type parameter, or of a built-in type or trait (E0504). Pick another one with `as`.

Inside a function, a local variable comes first. After `let stock = 3`, `stock.total` looks for a field of the number.

`import`, `as` and `pub` are ordinary names wherever they can't have their special meaning, so a variable can be called `import`.

## Public and private

**Everything is private to its package unless it says `pub`.** Using a private name from another package is E0501.

| Can be `pub` | Other packages can |
|---|---|
| `pub fn`, `pub type`, `pub trait` | use it |
| `pub fn` in an `impl` without a trait | call it |
| a field of a struct, `pub name: String` | read it, and change it where they may change the value |

Some things have no `pub` of their own, and writing one is E0505:

- The variants of an enum and their fields are as public as the enum.
- The functions of a trait are as public as the trait, in the trait and in every `impl` of it.

```ferro
fn main() {
    var nails = stock.Item.new("nails")
    nails.name = "screws"             // fine, `name` is `pub`
    nails.count = -5                  // error[E0501]: the field `count` of `stock.Item` is private
    let n = stock.at_least_zero(3)    // error[E0501]: the function `at_least_zero` is private
}
```

### Structs with private fields

Another package can hold such a struct, pass it on, copy it with `.clone()` and call its methods. But it can't

- **build it** with `stock.Item { .. }` (E0501). The package has to offer a function for that, usually `new`.
- **take it apart** without saying that there is more: a pattern has to end in `..` (E0501), as in `let stock.Item { name, .. } = nails`.

So a package decides which values of its types there can be, and a new private field breaks nobody.

`{:?}` prints private fields too, because it is for finding mistakes.

### Public declarations name public types

A `pub` declaration can only name types and traits that are `pub` as well (E0506). Otherwise other packages could hold a value whose type they can't write. This is about parameters, results, public fields, the fields of variants and [bounds](19-generics.md#bounds):

```ferro
type Slot struct { row: int }

pub fn first_slot() -> Slot { Slot { row: 0 } }
//                     ^^^^ error[E0506]: the public function `first_slot` mentions the private type `Slot`

pub type Shelf struct {
    pub width: int
    slots: Vec[Slot]    // fine, the field is private
}
```

A value of a private type can still leave the package behind a public trait, as a `Box[dyn Priced]`.

## Traits and impls

An `impl` without a trait has to be in the package of its type. To add something to a type of another package, write a function, or a trait of your own:

```ferro
import shop.stock

trait Labelled { fn label(&self) -> String }

impl Labelled for stock.Item {
    fn label(&self) -> String { format("{} x {}", self.count(), self.name) }
}
```

An `impl` of a trait has to be in the package of the trait or in that of the type. Built-in types and traits belong to no package. So `impl Display for stock.Item` is only possible in `shop.stock`, and `impl stock.Priced for int` too. Everything else is E0266.

This way two packages can never bring two impls of one trait for the same type.

**The methods of a trait need no import.** If a type implements a trait, `x.price()` works wherever `x` does, as long as the trait is `pub` or in the same package, and the package imports the one with the trait, itself or through other packages. An import can be there for this alone. If two traits offer the name, [say which one](20-traits.md#two-traits-with-one-name): `stock.Priced.price(&x)`.

## In messages

Types of another package have its name in front of theirs: ``expected `stock.Item`, found `Item` ``. If two packages of the program end in the same name, you see their whole paths.

Errors and panics name a file from the root of the module, wherever you started `ferro`: `panic at stock/item.fe:12:9`.

## Commands

| Command | |
|---|---|
| `ferro run`, `ferro build` | The package in the current directory, which must have a `main`, and all that it imports |
| `ferro run cmd/order` | The one in that directory. A module can have several programs |
| `ferro run tool.fe` | That one file. It can import the packages of the module that it is in |
| `ferro check` | Checks the package in the current directory and all that it imports |
| `ferro check --all` | Checks every package of the module |
| `ferro test` | Runs the [tests](24-testing.md#packages) of every package of the module |

`ferro build` at the root names the executable after the module, and elsewhere after the directory.
