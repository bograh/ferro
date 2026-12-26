# Examples

Small, complete Ferro programs. Each one starts with a comment that says what it does, and ends with an `// expect:` block that shows its output. The test suite runs every example and checks that output.

| Example | What it shows |
|---|---|
| [`fizzbuzz.fe`](fizzbuzz.fe) | A `for` loop over a range and a `match` on a tuple |
| [`shapes.fe`](shapes.fe) | The program from the design spec: an enum with data, a struct with a method, `match` as an expression, `Result` and `?` |
| [`bintree.fe`](bintree.fe) | A binary search tree: a recursive enum through `Box`, recursion, `&` and `&mut` references, `std.mem.replace`, `.clone()` |
| [`rc.fe`](rc.fe) | A document with undo and branches: versions that share their history through `Rc`, `Rc.count`, `Rc.ptr_eq`, `Rc.try_unwrap` |
| [`json_tokenizer.fe`](json_tokenizer.fe) | A JSON tokenizer: enums with data, a struct with methods, `match` on chars, `Result` and `Option` with `?`, building strings |
| [`wordfreq.fe`](wordfreq.fe) | Word frequencies in a text file: `read_file`, a `Vec` of `(String, int)` pairs searched one by one, sorting by hand |
| [`generics.fe`](generics.fe) | A priority queue for any type of item and priority: generic structs and functions, `impl` blocks with the bound `Ord`, written type arguments |

Run them from the repository root, because `wordfreq.fe` reads `examples/wordfreq.txt` by that path:

```console
$ ferro run examples/fizzbuzz.fe
1
2
Fizz
...
```

`wordfreq.fe` asks which file to count, with a prompt on standard error. Press Enter, or give it empty standard input, to count the words of `examples/wordfreq.txt`. To count another file, type its path, or give it on standard input:

```console
$ echo notes.txt | ferro run examples/wordfreq.fe
```

The [language guide](../web/src/content/docs/docs/index.md) explains every feature the examples use.
