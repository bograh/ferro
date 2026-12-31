---
title: Goroutines and tasks
description: "Running functions at the same time with go, waiting for their results with Task, and what a goroutine may be given."
sidebar:
  label: 25. Goroutines and tasks
---

A **goroutine** is a function that runs at the same time as the rest of the program. `go` starts one, and gives back a **task**, which waits for its result:

```ferro
fn sum(from: int, to: int) -> int {
    var total = 0
    for i in from..to {
        total += i
    }
    total
}

fn main() {
    let low = go sum(0, 500)
    let high = go sum(500, 1000)
    println("{}", low.join() + high.join())  // 499500
}
```

Goroutines are cheap. A program can start a hundred thousand of them. A few threads, one per core, take turns running them.

## Starting one

`go` takes a call, or a closure without parameters:

```ferro
let a = go sum(0, 10)             // a function
let b = go p.into_name()          // a method that takes `self`
let c = go fn() -> int { 6 * 7 }  // a closure
```

For a call, the function and its arguments are worked out first, where `go` stands. Only the call itself runs in the new goroutine.

Anything else after `go` is E0602: `go 5`, `go x.field`, a closure with parameters, a variant such as `go Some(3)`, and the built-in functions such as `println`. Put those in a closure: `go fn() { println("hi") }`.

`go` is only a keyword when a name or `fn` follows it on the same line. So a variable, a field or a function called `go` keeps working: `go(1)`, `go + 2` and `x.go` mean what they meant before.

## Tasks

`go` gives a `Task[T]`, where `T` is what the function returns. `t.join()` waits for the goroutine to end and gives its result. It takes the task, so a task is joined once:

```ferro
let t = go sum(0, 10)
let n = t.join()
```

You don't have to join a task. Dropping it lets the goroutine go on alone, and its result is dropped where it ends. So `go f(x)` on a line of its own works as in Go:

```ferro
for i in 0..4 {
    go report(i)
}
```

A task moves like any other value: into a vector, a struct or another goroutine. It can't be cloned (E0241), and neither can a struct that holds one. Tasks have no `Eq`, `Ord` or `Hash`. `{:?}` prints the type, as in `Task[int]`.

`Task` is not reserved. If your program declares a type called `Task`, the name means that type.

## A goroutine owns what it is given

A goroutine can run after the function that started it has returned. So it can't borrow anything from it. Each of these is E0601:

```ferro
go show(&p)      // a `&` or `&mut` argument
go p.describe()  // a method that takes `&self` or `&mut self`
go f()           // with `f: &fn()`, a borrowed function
```

Arguments are moved into the goroutine, as into any call. So is a function value in a variable: `go tick()` with `var tick: mut fn()` moves `tick`. A function in a field can't be moved out of it (E0306); copy what it needs into a closure instead.

A closure after `go` owns what it captures. It moves its captures in, or copies the `Copy` ones that it only reads. It runs once, so it may move a capture out again:

```ferro
let name = "bob".to_string()
let t = go fn() -> String {
    let n = name
    n
}
```

After a value moved into a goroutine, the code that started it can't use it (E0301). To give two goroutines the same value, clone it, or share it through an [`Rc`](18-rc.md):

```ferro
let config = Rc.new(load())
for i in 0..4 {
    let c = config.clone()
    go work(c, i)
}
```

An `Rc` can be shared between goroutines. Its count changes safely from several threads, and the value inside can't be changed while it is shared. These rules together mean that two goroutines never change the same value at the same time. To change a shared value, put it in a [`Mutex`](27-mutex.md): `Rc[Mutex[T]]`.

## Time

`std.time` has three functions:

| Function | Meaning |
|---|---|
| `std.time.sleep_ms(n)` | Waits `n` milliseconds. Other goroutines run in the meantime |
| `std.time.after_ms(n)` | A `Receiver[()]` that gets one `()` after `n` milliseconds. With [`select`](26-channels.md#timeouts), it makes a timeout |
| `std.time.now_ms()` | Milliseconds on a clock that only goes forward, as an `int`. Use the difference of two readings |

## How a program ends

When `main` returns, the program ends, whatever its goroutines are doing. Lines they printed are whole and none is lost.

A panic in any goroutine ends the whole program with status 101. A panic in `main` prints what it always did. A panic in another goroutine names it. Goroutines are numbered from 1 in the order they start:

```
panic in goroutine 2 at main.fe:4:5: index out of bounds: the len is 2 but the index is 5
```

If two goroutines panic at the same time, only the first message is printed.

## Stacks

Each goroutine has a stack of 8 MiB, as `main` has, and uses memory only for the part it needs. A goroutine that recurses too deep stops the program with `panic in goroutine 3 at tree.fe:8:5: stack overflow`. In a program with goroutines, `main` stops the same way, with `panic at tree.fe:8:5: stack overflow`.

## Threads

The environment variable `FERRO_THREADS` sets how many threads run goroutines. The default is the number of cores. Under `ferro test` it is 2, because tests already run one per core.

A goroutine runs until it waits: for a task, a channel, a [mutex](27-mutex.md), for `sleep_ms` or for input. One that computes for a long time keeps its thread, and the other threads run the rest. `read_line` and `read_file` wait without stopping other goroutines.

A program that never says `go`, and uses no channel, mutex or `std.time`, is built without any of this, as before.
