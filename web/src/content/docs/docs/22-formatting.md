---
title: Formatting
description: "ferro fmt: the one Ferro style, what it changes, and what it never touches."
sidebar:
  label: 22. Formatting
---

`ferro fmt` rewrites source files in the one Ferro style. It has no settings, so there is nothing to discuss.

| Command | What it does |
|---|---|
| `ferro fmt` | Formats every `.fe` file in the current directory and below |
| `ferro fmt a.fe dir` | Formats those files, and the files in those directories and below |
| `ferro fmt --check` | Changes nothing, lists the files that aren't in the style, and exits with status 1 if there are any |
| `ferro fmt -` | Formats standard input to standard output, for editors. With `--check` it lists `<stdin>` |

It prints nothing when all went well. A program only needs the right syntax to be formatted: type errors don't matter.

So this:

```ferro
fn main(){
  let words=vec["iron","copper"]   // metals
  for w in &words {println("{}",w)}

  }
```

becomes this:

```ferro
fn main() {
    let words = vec["iron", "copper"]  // metals
    for w in &words { println("{}", w) }
}
```

## The style

**You choose the line breaks.** `ferro fmt` never joins two lines and never splits one. Whether a call stands on one line or on five is up to you; it decides everything else.

### Indentation

A line is indented by 4 spaces more than the line whose bracket or brace it is in. However many brackets one line opens, that is one level:

```ferro
shop.on_sale(fn(sale) {
    println("{}", sale.item)
})
```

A line that goes on with an expression gets one more level:

```ferro
let names = sales
    .filter(fn(s) => s.count > 1)
    .map(fn(s) => s.item.clone())
let total = price * count +
    shipping
```

A block belongs to the `if`, `match`, `fn` and so on that it comes from, even if its `{` is on a later line:

```ferro
if name.is_empty() ||
    count == 0 {
    return None
}
```

### Spaces

- One around `=`, `=>`, `->`, and operators with two sides. None after an operator with one side: `-x`, `!done`, `&mut v`.
- None inside `(..)` and `[..]`, before `,`, `:` and `;`, and around `.`, `..` and `..=`.
- One inside the braces of a block on one line: `{ x }`. An empty block is `{}`.
- None at the end of a line, and exactly one line break at the end of the file.

### Blank lines

At most one in a row, and none after an opening bracket, before a closing one, or at the start of the file.

A declaration of several lines is followed by a blank line if the next one has a body. Declarations of one line may stand together:

```ferro
type Point struct { x: int, y: int }
impl Display for Point {
    fn to_string(&self) -> String {
        format("({}, {})", self.x, self.y)
    }
}

fn origin() -> Point { Point { x: 0, y: 0 } }
```

### Comments

A comment on a line of its own is indented like the code that follows it, or like the rest of the block if it is the last thing in there.

Comments after code on neighbouring lines line up, two spaces after the longest line:

```ferro
let width = 80  // columns
let tab = 4     // spaces
```

A line that opens or closes a block doesn't take part in this, so its comment doesn't line up with those inside. The text of a comment never changes.

### Commas

A list that ends with a line break has a `,` after its last item, and one that ends on the line of its last item has none:

```ferro
let metals = vec[
    "iron",
    "copper",
]
let gases = vec["neon", "argon"]
```

Where a single item with a comma means something else than without, as in the tuple `(a,)` and the type argument in `f[int,]`, the comma stays as it is. It also stays, or stays away, between the arms of a `match` and in the declaration of a type, where the line break is enough.

## It never changes what a program means

After formatting, `ferro fmt` reads its own result again. The tokens must be the same, apart from the commas above and line breaks that end nothing, and so must the comments and the places where they stand. Formatting the result once more must change nothing. If any of this fails, it leaves the file alone and reports an internal error (exit status 101).

A file is only written if it changes. The new text goes to a file next to it that then takes its place, so there is a whole file at any time. Permissions stay, and a symbolic link still points to the same file, which is formatted.

A file with syntax errors is reported and left alone, and so is one that can't be read or written. The others are still formatted, and the exit status is 1.

## Which files it finds

In a directory, `ferro fmt` looks for files that end in `.fe`, in there and in the directories below. It leaves out:

- directories whose names start with `.` or `_`,
- files whose names start with `.`, which are mostly an editor's own,
- symbolic links to directories.

A file or directory that you name is formatted in any case. The name of a file must end in `.fe`; anything else is a usage error (exit status 2), and then no file is changed.

## In an editor

An editor that can send a file through a command needs just `ferro fmt -`. After a syntax error it prints nothing to standard output, so check the exit status, 1, before you replace the text. The errors go to standard error.
