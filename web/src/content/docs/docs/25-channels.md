---
title: Channels
description: "chan[T](capacity), Sender[T] and Receiver[T]: values that go in at one end and come out at the other, in order."
sidebar:
  label: 25. Channels
---

A channel carries values from one place to another, in the order they were sent. It has two ends: a `Sender[T]` puts values in, and a `Receiver[T]` takes them out. Each value goes to exactly one receiver, and moves there: the sender can't use it afterwards.

## Making a channel

`chan[T](capacity)` makes a channel of `T`s and returns both ends:

```ferro
fn main() {
    let (tx, rx) = chan[String](10)
    tx.send("one")
    tx.send("two")
    println("{:?}", rx.recv())  // Some("one")
    println("{:?}", rx.recv())  // Some("two")
}
```

Up to `capacity` values wait in the channel. With capacity 0, each `send` waits for a receiver to take the value. A capacity below 0 panics where the channel is made: `panic in goroutine 0 at main.fe:2:20: channel capacity is negative`.

The type of the values comes from the type argument, or from the type that is expected: `let (tx, rx): (Sender[u8], Receiver[u8]) = chan(1)`. With neither, it is E0237. A channel can hold any type but a reference (E0310).

## Sending and receiving

| Method | Meaning |
|---|---|
| `tx.send(v) -> Result[(), T]` | Waits for room and moves `v` in. `Err(v)` gives the value back if every receiver is gone |
| `rx.recv() -> Option[T]` | Waits for a value and takes it out. `None` once every sender is gone and nothing is left |
| `tx.clone()`, `rx.clone()` | Another handle to the same channel |

Both methods only borrow the handle, so a handle can stay where it is while it is used: in a struct field, or behind an [`Rc`](18-rc.md).

Ignoring what `send` returns is allowed, and drops a value that is given back. The last expression of a block is the block's value, though, so a `send` there is ignored with `let _ =`:

```ferro
type Log struct {
    out: Sender[String]
}

impl Log {
    fn write(&self, line: String) {
        let _ = self.out.send(line)
    }
}

fn main() {
    let (tx, rx) = chan[String](8)
    let log = Rc.new(Log { out: tx })
    log.write("start")
    log.write("again")
    println("{:?} {:?}", rx.recv(), rx.recv())  // Some("start") Some("again")
}
```

## Closing a channel

There is no `close`. **A channel is closed by dropping its senders.** When the last `Sender` goes, receivers get the values that are left and then `None`. That makes this loop the usual way to receive:

```ferro
fn main() {
    let (tx, rx) = chan[int](10)
    let tx2 = tx.clone()
    tx.send(1)
    tx2.send(2)
    std.mem.drop(tx)
    std.mem.drop(tx2)
    while let Some(n) = rx.recv() {
        println("{}", n)  // 1, then 2
    }
    println("{:?}", rx.recv())  // None
}
```

[`std.mem.drop`](10-ownership.md#dropping-a-value-early) drops a handle before the end of its block. A sender that is dropped at the end of its block closes the channel there, like any other drop.

When the last `Receiver` goes, nothing can take values out any more. A `send` then fails and gives the value back:

```ferro
fn main() {
    let (tx, rx) = chan[String](1)
    std.mem.drop(rx)
    match tx.send("hello") {
        Ok(()) => println("sent")
        Err(s) => println("nobody wants {}", s)  // nobody wants hello
    }
}
```

## What is left in a channel

Values that are still in a channel when its last receiver is dropped are dropped then, as the elements of a vector are when it is. Their [`Drop`](20-traits.md#your-own-drop) runs, and the memory they own is freed.

## Printing and comparing

`{:?}` prints the type of a handle, as in `Sender[int]` or `Receiver[String]`. It doesn't show what is in the channel: that can only be seen by taking it out. Handles have no `Eq`, `Ord` or `Hash`, and `{}` can't print them.

## Waiting forever

`recv` on an empty channel waits for a sender, and `send` on a full one waits for a receiver. When nothing could ever wake the program, it stops with status 101 and says where it waits:

```ferro
fn main() {
    let (tx, rx) = chan[int](1)
    let v = rx.recv()  // nothing was sent, but `tx` is still there
    println("{:?} {:?}", v, tx)
}
```

```
deadlock: every goroutine is waiting
  goroutine 0 (main)  rx.recv() at main.fe:3:13
```

The program's `main` is goroutine 0.

## A channel that holds its own sender

A channel can carry a sender of itself. Then it has a sender as long as the value is in it, so it never closes, and it is never freed:

```ferro
type Node struct {
    name: String
    inbox: Sender[Node]
}

fn main() {
    let (tx, rx) = chan[Node](1)
    let _ = tx.send(Node { name: "loop", inbox: tx.clone() })
    // `rx` and `tx` are dropped here, but the channel keeps the clone of `tx`.
}
```

This leaks memory, which is safe, as in Rust. The same goes for a sender in an `Rc` that the channel holds.

## The names

`chan` is a built-in function like `format`, and `Sender` and `Receiver` are built-in types like `Rc`. None of them is reserved: a function called `chan`, or a type called `Sender` or `Receiver`, of your program wins, and the built-in one is out of reach.

`Sender` and `Receiver` take one type argument: `Sender` alone is E0236. So does `chan`: `chan[int, bool](1)` is E0236. `send` on a `Receiver` and `recv` on a `Sender` are E0225.
