---
title: Sharing with Mutex
description: "Mutex[T]: a value that several goroutines change, one at a time, inside m.lock(f)."
sidebar:
  label: 27. Sharing with Mutex
---

The value in an [`Rc`](18-rc.md) can't be changed, so goroutines that share one can only read it. A `Mutex[T]` holds a value that can be changed through a shared handle, by one goroutine at a time. Shared through an `Rc`, it is how goroutines change the same value:

```ferro
fn main() {
    let hits = Rc.new(Mutex.new(0))
    var tasks: Vec[Task[()]] = Vec.new()
    for _ in 0..8 {
        let hits = hits.clone()
        tasks.push(go fn() {
            hits.lock(fn(n) { *n += 1 })
        })
    }
    while let Some(t) = tasks.pop() {
        t.join()
    }
    println("{}", hits.lock(fn(n) => *n))  // 8
}
```

| Function or method | Meaning |
|---|---|
| `Mutex.new(v)` | A new mutex that holds `v` |
| `m.lock(f) -> R` | Waits until no other goroutine holds the mutex, then holds it, calls `f` with a `&mut T` to the value, lets go, and returns what `f` returned |
| `Mutex.into_inner(m) -> T` | Takes the value out. `m` is moved |

## Locking

**The mutex is held exactly while `f` runs.** `f` is a `&mut fn(&mut T) -> R`: it gets the value as a `&mut T`, and what it returns is what `lock` returns:

```ferro
let names = Mutex.new(vec["ada"])
let count = names.lock(fn(v) {
    v.push("bob")
    v.len()
})
println("{}", count)  // 2
let first = names.lock(fn(v) => v[0].clone())
```

The reference can't leave `f`, by the [rules for references](10-ownership.md#where-references-can-be): `f` can't return it, store it, or give it to a closure that is stored or to a goroutine (E0310, E0601). So nothing can reach the value once the mutex is let go. `f` returns values, such as the clone above.

`lock` only needs `&self`, so a mutex can be locked where it is: in a variable, a field, a vector, or behind an `Rc`. While `f` runs, the mutex is borrowed: `f` can't move, drop or replace it, or the `Rc` it is reached through (E0303).

`f` runs exactly once, so a closure written there may move what it captured, as the closures of [`Option.map`](21-closures.md#methods-that-take-functions) may:

```ferro
let line = "a line of text"
log.lock(fn(v) { v.push(line) })  // `line` moves into the vector
```

## Waiting

A goroutine that wants a mutex that another one holds waits for it, and other goroutines run in the meantime. When the mutex is let go, the goroutine that has waited longest gets it next.

**Locking a mutex that the same goroutine holds panics:**

```ferro
fn main() {
    let m = Rc.new(Mutex.new(1))
    let same = m.clone()
    m.lock(fn(a) {
        same.lock(fn(b) { *b += 1 })
    })
}
```

```
panic at main.fe:5:9: mutex already locked by this goroutine
```

In Go this waits forever. Here it is an error that says where.

Two goroutines that each hold one mutex and wait for the other wait forever, as in every language with locks. When nothing else can run, the program stops and says who waits where, as for [channels](26-channels.md#waiting-forever):

```
deadlock: every goroutine is waiting
  goroutine 0 (main)  t1.join()   at main.fe:20:5
  goroutine 1         b1.lock(..) at main.fe:10:13
  goroutine 2         a2.lock(..) at main.fe:17:13
```

Lock mutexes in the same order everywhere to avoid this.

## Code that runs while a mutex is held

Everything `f` does happens with the mutex held, including code of your program that the compiler calls for it: the `drop` of a value that is replaced (`*v = Vec.new()`), the `clone`, `eq`, `cmp` and `hash` of the elements of a vector, `to_string` for `{}`, and the functions given to `map`, `filter`, `retain` and `sort_by`. If any of them locks the same mutex, that is a second lock in the same goroutine, and it panics as above. Another goroutine that wants the mutex waits until `f` returns.

## Cloning, comparing and printing

A mutex can't be cloned (E0241), and neither can a struct, tuple or vector that holds one: the clone would read the value without locking it. Share one mutex through an `Rc` instead. A mutex has no `Eq`, `Ord` or `Hash`, and `{}` can't print it. `{:?}` prints its type, as in `Mutex[int]`, without locking it.

A mutex is dropped with its value, like a box. Nothing else can hold it then.

## Cycles

The value in a mutex can be changed to hold an `Rc` of that same mutex. Then the mutex and its value are never freed, which is safe. See [When it is freed](18-rc.md#when-it-is-freed).

## The name

`Mutex` is a built-in type like `Rc`, and not reserved: a type called `Mutex` in your program wins. `Mutex` takes one type argument. A mutex can hold any type but a reference (E0310).

A program that uses a mutex runs on the scheduler of [goroutines](25-goroutines.md#threads), like one that says `go`.
