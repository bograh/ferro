---
title: Testing
description: "Test files and functions, running them with ferro test, and reading what it prints."
sidebar:
  label: 24. Testing
---

`ferro test` runs the tests of a program. They stand in files of their own, next to the code that they test:

```
stack/
    stack.fe
    stack_test.fe
```

```ferro
// stack.fe
type Stack struct { items: Vec[int] }

impl Stack {
    fn new() -> Stack { Stack { items: vec[] } }
    fn push(&mut self, x: int) { self.items.push(x) }
    fn pop(&mut self) -> Option[int] { self.items.pop() }
}
```

```ferro
// stack_test.fe
fn two_items() -> Stack {
    var s = Stack.new()
    s.push(1)
    s.push(2)
    s
}

fn test_pop_takes_the_last_item() {
    var s = two_items()
    assert_eq(s.pop(), Some(2))
    assert_eq(s.pop(), Some(1))
}

fn test_empty_stack() {
    assert(Stack.new().pop().is_none())
}
```

```console
$ cd stack
$ ferro test
ok    stack   2 tests
```

## Test files

A file whose name ends in `_test.fe` belongs to the package in its directory, like every other file there. It sees everything that the package declares, and can have its own functions and types. But it is part of the package only for `ferro test`: `ferro run`, `build` and `check` [leave it out](16-the-ferro-tool.md#files-and-directories).

A package needs no `main` to be tested. If it has one, `ferro test` doesn't run it.

### Packages

In a program of several [packages](23-packages.md), a test file belongs to one of them and sees its private names. It can import others, also some that the package itself doesn't import, but not one that imports its own package: that would be a circle (E0502). Nobody can import what a test file declares.

## Tests

**A test is a function in a test file whose name starts with `test_`.** It has no parameters, no type parameters and no result (E0507). Other functions in the file, such as `two_items` above, are helpers. So are methods, and a function called `test_...` in a file that isn't a test file is an ordinary function.

A test passes if it returns, and fails if it [panics](05-printing-panics-and-overflow.md#assert-and-assert_eq). `assert` and `assert_eq` panic when something isn't as it should be, and so do `unwrap()` on an `Err`, an index out of bounds and an integer overflow.

- **Each test runs in a process of its own.** A test that panics or crashes ends only itself, and tests share nothing. Several run at the same time, so they can't count on an order.
- **Standard input is empty.** [`read_line`](15-input-and-files.md#read_line) returns `None`.
- **A test runs in the directory of its package,** wherever you started `ferro test`. `read_file(&"testdata/small.txt")` finds a file that is stored with the tests.
- **A test may run for 60 seconds.** A test that runs for longer is stopped and fails. `--timeout=<seconds>` changes the limit.

## Running tests

| Command | Runs |
|---|---|
| `ferro test` | The tests of every package of the [module](23-packages.md#modules-and-packages) that the current directory is in. Without a `ferro.mod`, those of the current directory |
| `ferro test stack` | Those of the package in the directory `stack` |
| `ferro test --filter pop` | Only tests with `pop` in their names |

`--jobs <n>` runs at most `n` tests at once. The default is one for each core of the machine. `--timeout=<seconds>` sets how long each test may run, 60 seconds by default. `--release`, `--cc=<path>`, `--timings` and `--color=<when>` mean the same as for [the other commands](16-the-ferro-tool.md#options).

## What it prints

One line says how the package did. Then comes each failed test, in the order of the source, with everything it wrote to standard output and standard error:

```console
$ ferro test
FAIL  stack   3 of 4 tests failed

--- test_pop_takes_the_last_item
panic at stack_test.fe:11:5: assertion failed: `a == b`
  a: Some(1)
  b: Some(2)

--- test_depth
measuring
the test was killed by signal 11 (SIGSEGV)

--- test_wait
the test timed out after 60 s
```

The output of tests that pass isn't shown. So a `println` in a test does no harm, and helps when the test fails.

A test that ends in another way than by a panic has a last line that says how. `SIGSEGV` in a Ferro program nearly always means that a function calls itself without end, until the stack is full. A test that runs for longer than the limit is stopped, and says so.

If the package doesn't compile, the errors go to standard error as with `ferro check`, and no test runs:

```console
FAIL  stack   doesn't compile
```

In a module, there is a line for each package, with its whole path. Packages without tests are listed too, and one that doesn't compile doesn't stop the others:

```console
$ ferro test
ok    shop               no tests
FAIL  shop.stock         1 of 7 tests failed

--- test_never_below_zero
panic at stock/item_test.fe:4:5: assertion failed: `a == b`
  a: -20
  b: 0

ok    shop.stock.food    3 tests
```

The exit status is 0 if all tests passed, or if there were none to run, and 1 if a test failed or the package didn't compile.
