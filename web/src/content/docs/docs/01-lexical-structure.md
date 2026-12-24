---
title: Lexical structure
description: "Source files, comments, line breaks, literals and keywords."
sidebar:
  label: 1. Lexical structure
---

## Source files

Ferro source files use the `.fe` extension and must be UTF-8. Identifiers are ASCII: a letter or `_`, followed by letters, digits or `_`.

## Comments

```ferro
// A line comment runs to the end of the line.
/// A doc comment (three slashes) documents the item below it.
```

There are no block comments.

## Line breaks end statements

Ferro has no required semicolons. A line break ends the current statement, **unless**:

- the line ends with a token that obviously needs more: a binary operator (`+`, `-`, `*`, `==`, `&&`, `=` and so on), `,`, `(`, `[`, `{`, `:`, `->` or `=>`; or
- the next non-blank line starts with `.` (to allow method chains; `..` does not count).

```ferro
let total = price +
    tax                  // continues: the line above ends with `+`

let x = compute(
    1,
    2,                   // continues: the lines end with `(` and `,`
)

let y = a
    + b                  // ERROR: the line above ended the statement
```

Blank lines and lines that hold only comments are ignored. A `;` can separate several statements on one line: `f(); g()`.

An `else` may go on the line after the closing `}` of an `if`:

```ferro
if ready {
    go()
}
else {
    wait()
}
```

## Literals

| Kind | Examples |
|---|---|
| Integer | `42`, `1_000_000`, `0xff`, `0b1010`, `0o17` |
| Float | `1.5`, `2e3`, `1e-9` |
| Boolean | `true`, `false` |
| Character | `'a'`, `'\n'`, `'\u{e9}'` |
| String | `"hello"`, `"tab\there"`, `"quote: \""` |
| Unit | `()` |

`_` may separate digits anywhere in a number. An integer literal must fit in 64 bits (otherwise you get error E0003), and its type must be able to hold it (E0205; see [number literals](02-values-and-variables.md#number-literals-take-their-type-from-context)). `0..10` lexes as a range, not as a float, and `1.abs()` is a method call on `1`, because a `.` starts a fraction only when a digit follows it.

String and character escapes: `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, `\'` and `\u{XXXX}` (1–6 hex digits giving a Unicode scalar value).

`vec[a, b]` is a vector literal; see [Vectors](14-vectors.md). `vec` is not a keyword, but `vec` followed by `[` always starts a literal, so a variable named `vec` can't be indexed.

A string literal is a value of type `String`; see [Strings](13-strings.md). The format string of `print`/`println`/`eprintln` and the message of `panic` must be literals.

## Keywords

```
fn let var type struct enum impl match if else for in while loop
break continue return true false self Self
```

`for` and `in` start a [`for` loop](04-functions-and-control-flow.md#for). `mut` is not a keyword: it only appears after `&`, in `&mut T`, `&mut x` and `&mut self`.

## Operators and punctuation

```
+  -  *  /  %  ==  !=  <  <=  >  >=  &&  ||  !  &  |  ^  <<  >>
=  +=  -=  *=  /=  %=  ->  =>  :  ,  ;  .  ..  ..=  ?
(  )  {  }  [  ]
```
