# Examples

Small, complete Ferro programs, most of them in one file. Each one starts with a comment that says what it does, and ends with an `// expect:` block that shows its output. The test suite runs every example and checks that output.

| Example | What it shows |
|---|---|
| [`fizzbuzz.fe`](fizzbuzz.fe) | A `for` loop over a range and a `match` on a tuple |
| [`shapes.fe`](shapes.fe) | The program from the design spec: an enum with data, a struct with a method, `match` as an expression, `Result` and `?` |
| [`bintree.fe`](bintree.fe) | A binary search tree: a recursive enum through `Box`, recursion, `&` and `&mut` references, `std.mem.replace`, `.clone()` |
| [`rc.fe`](rc.fe) | A document with undo and branches: versions that share their history through `Rc`, `Rc.count`, `Rc.ptr_eq`, `Rc.try_unwrap` |
| [`json_tokenizer.fe`](json_tokenizer.fe) | A JSON tokenizer: enums with data, a struct with methods, `match` on chars, `Result` and `Option` with `?`, building strings |
| [`wordfreq.fe`](wordfreq.fe) | Word frequencies in a text file: `read_file`, a hash map with `String` keys, counting with a closure, `sort_by` |
| [`generics.fe`](generics.fe) | A priority queue for any type of item and priority: generic structs and functions, `impl` blocks with the bound `Ord`, written type arguments |
| [`traits.fe`](traits.fe) | Tables with aligned columns for lists of different types: a trait with a default method and an associated function, impls for a struct, an enum and pairs, `Display` and `format` |
| [`closures.fe`](closures.fe) | A shop that tells handlers about its sales: functions in vectors and fields, closures that own what they captured and one that counts, a function that returns a closure, `map`, `filter`, `sort_by` and `unwrap_or_else` |
| [`hashmap.fe`](hashmap.fe) | A generic hash map with `insert`, `get`, `remove` and growth: `Hash` and `Eq` as bounds and for your own keys, `update` and `each` with closures |
| [`search.fe`](search.fe) | The cheapest way through a map and the riddle of the two jugs: one search for any type of state, told what to do by closures, with paths that share steps through `Rc` |
| [`pipeline.fe`](pipeline.fe) | A chain of text filters put together at run time: `Box[dyn Step]` in a vector, a `&mut dyn` parameter, a struct with a function in it |
| [`wordcount/`](wordcount/main.fe) | `wordfreq.fe` split into packages and counting on every core: `ferro.mod`, `import`, `pub`, a hash map that other projects can copy, tests, and goroutines that share the words through `Rc`, take batches from a channel and give back their counts through `Task` |
| [`sieve.fe`](sieve.fe) | The prime sieve that Go made famous: a chain of 500 goroutines joined by channels, one filter per prime, that ends on its own when its last receiver is dropped |
| [`workers.fe`](workers.fe) | A pool of workers that fetch pages: jobs and answers on channels, `select` with a deadline from `std.time.after_ms`, and a count in `Rc[Mutex[int]]` |

Run them from the repository root, because `wordfreq.fe` and `wordcount` read `examples/wordfreq.txt` by that path:

```console
$ ferro run examples/fizzbuzz.fe
1
2
Fizz
...
```

`wordfreq.fe` asks which file to count, with a prompt on standard error. Press Enter, or give it empty standard input, to count the words of `examples/wordfreq.txt`. `ferro run examples/wordcount` does the same. To count another file, type its path, or give it on standard input:

```console
$ echo notes.txt | ferro run examples/wordfreq.fe
```

The tests of `wordcount` run in its directory:

```console
$ cd examples/wordcount
$ ferro test
ok    wordcount           2 tests
ok    wordcount.hashmap   8 tests
```

The [language guide](../web/src/content/docs/docs/index.md) explains every feature the examples use.
