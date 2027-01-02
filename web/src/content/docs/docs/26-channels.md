---
title: Channels
description: "chan[T](capacity), Sender[T] and Receiver[T]: values that go in at one end and come out at the other, in order. select waits on several at once."
sidebar:
  label: 26. Channels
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

Up to `capacity` values wait in the channel. With capacity 0, each `send` waits for a receiver to take the value. A capacity below 0 panics where the channel is made: `panic at main.fe:2:20: channel capacity is negative`.

The type of the values comes from the type argument, or from the type that is expected: `let (tx, rx): (Sender[u8], Receiver[u8]) = chan(1)`. With neither, it is E0237. A channel can hold any type but a reference (E0310).

## Sending and receiving

| Method | Meaning |
|---|---|
| `tx.send(v) -> Result[(), T]` | Waits for room and moves `v` in. `Err(v)` gives the value back if every receiver is gone |
| `rx.recv() -> Option[T]` | Waits for a value and takes it out. `None` once every sender is gone and nothing is left |
| `tx.clone()`, `rx.clone()` | Another handle to the same channel |

Both methods only borrow the handle, so a handle can stay where it is while it is used: in a struct field, or behind an [`Rc`](18-rc.md).

Ignoring what `send` returns is allowed, and drops a value that is given back. That holds on the last line of a block whose value is `()` too, such as a function without a result or a loop body: a call there is a statement like on any other line.

```ferro
type Log struct {
    out: Sender[String]
}

impl Log {
    fn write(&self, line: String) {
        self.out.send(line)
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

### Receiving in a loop

A `for` loop does the same as that `while let`: `for n in &rx` receives until the channel is closed and empty, and leaves `rx` where it is. `for n in rx` consumes the handle, so `rx` can't be used after the loop (E0301), and the receiver is dropped when the loop ends:

```ferro
fn main() {
    let (tx, rx) = chan[int](0)
    go fn() {
        for i in 1..=3 {
            tx.send(i)
        }
    }()
    var sum = 0
    for n in rx {
        sum += n
    }
    println("{}", sum)  // 6
}
```

The loop variable can be a pattern, `for (id, text) in rx`. A loop that waits forever is reported like `recv`, as `rx.recv()` at the target of the loop (see [Waiting forever](#waiting-forever)). A loop left early with `break` leaves the values that weren't received in the channel; they are dropped with it.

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

## Waiting on several channels: `select`

`select` waits until one of several receivers has a value, and runs the arm of that one:

```ferro
fn main() {
    let (numbers_tx, numbers) = chan[int](1)
    let (words_tx, words) = chan[String](1)
    words_tx.send("hello")
    select {
        n = numbers.recv() => println("number {:?}", n)
        w = words.recv() => println("word {:?}", w)  // word Some("hello")
    }
    println("{:?}", numbers_tx)
}
```

An arm is `pattern = rx.recv() => body`. The pattern gets what `recv()` gives, an `Option[T]`, and must match every value of it: `None` means the channel is closed, which counts as ready. So the pattern is a name or `_`, and the arm matches on it if it needs to:

```ferro
loop {
    select {
        msg = rx.recv() => match msg {
            Some(m) => println("got {}", m)
            None => break
        }
        _ = quit.recv() => break
    }
}
```

- **The receivers are worked out first**, in order, and then `select` waits. Each is borrowed until an arm is picked, like the arguments of one call, so an arm head can't move another arm's receiver (E0303). The body of the arm that runs may do anything with them.
- **When several arms are ready, one is picked at random.** No channel can keep the others waiting by always being ready first.
- **`default => body` runs when no channel is ready**, so `select` doesn't wait at all. There is at most one `default`.
- **`select` is an expression**, like `match`: every arm gives a value of the same type, and that is the value of the `select`.
- A value that the `select` didn't take stays in its channel.

An arm can only receive. One that sends, a second `default`, and a pattern that doesn't match every value, such as `Some(v) = rx.recv()`, are E0603.

When every goroutine waits and nothing can wake them, a waiting `select` is shown as `select` in the deadlock report.

### Timeouts

`std.time.after_ms(n)` gives a `Receiver[()]` that gets one `()` after `n` milliseconds, and is closed after it. As an arm of a `select`, it gives up on the others:

```ferro
fn main() {
    let (tx, rx) = chan[String](1)
    let timeout = std.time.after_ms(100)
    let answer = select {
        r = rx.recv() => format("got {:?}", r)
        _ = timeout.recv() => "too slow"
    }
    println("{}", answer)  // too slow
    println("{:?}", tx)
}
```

The timer starts when `after_ms` is called. Make it once, before a loop, to give the whole loop a deadline, and in the loop to give each round one.

### `select` is also a name

`select` is only a keyword where `{` follows it and it starts a statement, or stands after the `=` of a `let`, `var` or assignment, after `=>`, or after `return`. Anywhere else it is a name, so `if select { .. }`, `while select { .. }` and `match select { .. }` work on a variable called `select`, as they did before.

## A channel that holds its own sender

A channel can carry a sender of itself. Then it has a sender as long as the value is in it, so it never closes, and it is never freed:

```ferro
type Node struct {
    name: String
    inbox: Sender[Node]
}

fn main() {
    let (tx, rx) = chan[Node](1)
    tx.send(Node { name: "loop", inbox: tx.clone() })
    // `rx` and `tx` are dropped here, but the channel keeps the clone of `tx`.
}
```

This leaks memory, which is safe, as in Rust. The same goes for a sender in an `Rc` that the channel holds.

## The names

`chan` is a built-in function like `format`, and `Sender` and `Receiver` are built-in types like `Rc`. `std.time.after_ms` is described [with the other functions of `std.time`](25-goroutines.md#time). None of them is reserved: a function called `chan`, or a type called `Sender` or `Receiver`, of your program wins, and the built-in one is out of reach.

`Sender` and `Receiver` take one type argument: `Sender` alone is E0236. So does `chan`: `chan[int, bool](1)` is E0236. `send` on a `Receiver` and `recv` on a `Sender` are E0225.
