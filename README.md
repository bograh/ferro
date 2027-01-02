# Ferro

Ferro is a compiled programming language for people who like Go's simple syntax, fast builds and goroutines but want Rust's memory safety: ownership instead of a garbage collector, enums with data, `Option`/`Result` instead of nil, and no data races. It is an early learning project at v0.4.1, and it is not ready for production use.

## What it can do

- Compiles a `.fe` file, or a directory of them, to a native executable by generating C and handing it to `cc`.
- Splits larger programs into packages with `import`. What isn't marked `pub` is private to its package.
- Uses Go-shaped syntax: `fn`, `let`/`var`, no semicolons, and `if`, `for` and `match` without parentheses.
- Supports integers of every width, floats, `bool`, `char`, tuples, structs with methods, and enums with data.
- Knows functions that never return, `-> !`, as `panic` is known.
- Has `match` with exhaustiveness checking, guards, `|` patterns, `if let` and `while let`.
- Checks ownership at compile time: moves, `.clone()`, `&T`/`&mut T` borrows and aliasing rules, all without lifetime annotations.
- Frees memory deterministically, with no garbage collector.
- Provides `Box[T]`, `Rc[T]`, `String`, `Vec[T]`, `Option[T]` and `Result[T, E]` with the `?` operator.
- Has generic functions, types and methods, with bounds such as `Copy`, `Clone`, `Eq` and `Ord`, compiled to one copy for each type.
- Has traits with default methods and associated functions, for your own types and the built-in ones, and as bounds in generic code.
- Has functions as values and closures, which own what they capture or borrow it for a call, and methods such as `map`, `filter` and `sort_by` that take them.
- Mixes types behind one trait with `dyn`: `Vec[Box[dyn Shape]]`, `fn show(s: &dyn Shape)`.
- Prints your own types with `{}` once they implement `Display`, and builds strings with `format`.
- Runs functions at the same time with `go`, on every core, and waits for their results with `Task[T]`. A hundred thousand goroutines at once is normal.
- Passes values between goroutines through channels, `chan[T](capacity)`, and waits on several at once with `select`, with timeouts from `std.time.after_ms`.
- Rules out data races with ownership alone: a goroutine owns what it is given, an `Rc` can be shared but not changed, and a `Mutex[T]` changes a shared value. There is no `Send`, `Sync` or `Arc`.
- Stops a program in which every goroutine waits forever, and says who waits where.
- Starts no threads and compiles no scheduler for a program that doesn't use goroutines.
- Reads standard input with `read_line`, files with `read_file`, and its arguments with `std.process.args()`; ends with a status of its choice with `std.process.exit`.
- Panics with a source location on overflow, division by zero, out-of-bounds indexing, `unwrap` of `None`/`Err`, and a stack overflow, also in a goroutine.
- Has `assert(cond)` and `assert_eq(a, b)`, which panic with the condition or both values, and `panic` with a format string like that of `println`.
- Reports errors with a code, the source line, and a hint when a fix is mechanical.
- Runs programs with `ferro run`, passing on the arguments after the path, builds them with `ferro build`, and type-checks them without generating code with `ferro check`, or every package of a module with `ferro check --all`.
- Runs tests with `ferro test`: functions called `test_...` in `_test.fe` files, each in its own process.
- Formats source files in one style with `ferro fmt`, which checks that it never changes what a program means.
- Comes with example programs in [`examples/`](examples/README.md).

The [language guide](web/src/content/docs/docs/index.md) covers every feature, and the [error reference](web/src/content/docs/docs/17-errors.md) explains each error code.

## Install

### Requirements

| Requirement | Version | Needed for |
|---|---|---|
| Linux on x86-64 | Any recent distribution | The only tested platform |
| Rust toolchain (`cargo`) | 1.88 or newer (edition 2024, with `let` chains) | Building the compiler |
| C compiler, `cc` (gcc or clang) | Any C11 compiler | Compiling the generated C. Required. |
| `tcc` | Any | Optional. It makes debug builds faster and is used automatically when it is on `PATH`. |
| Python 3 | Any | Optional. Only for the benchmark in [`bench/`](bench/README.md). |

### Steps

1. Clone the repository:

   ```console
   git clone https://github.com/bograh/ferro.git
   cd ferro
   ```

2. Build and install the `ferro` binary into `~/.cargo/bin`:

   ```console
   cargo install --path crates/ferro_driver
   ```

3. Check that it works:

   ```console
   $ printf 'fn main() {\n    println("hello, {}", 40 + 2)\n}\n' > hello.fe
   $ ferro run hello.fe
   hello, 42
   ```

To use a C compiler other than the default, set `$CC` or pass `--cc=<path>`. To run the compiler's test suite, use `cargo test --workspace`. [CI](.github/workflows/ci.yml) runs it with gcc, tcc and clang on every pull request, under AddressSanitizer and UndefinedBehaviorSanitizer, and the goroutine programs under ThreadSanitizer, along with `ferro test` and `ferro fmt --check` on the examples, `cargo fmt`, `cargo clippy`, a build with Rust 1.88 and a build of the website.
