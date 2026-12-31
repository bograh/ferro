//! What the style looks like, rule by rule.

use ferro_fmt::{Error, format};

/// `from` becomes `to`, which stays as it is.
#[track_caller]
fn formats(from: &str, to: &str) {
    match format(from) {
        Ok(got) => assert!(got == to, "got:\n{got}\nexpected:\n{to}"),
        Err(e) => panic!("{e:?}"),
    }
    assert!(format(to).is_ok_and(|again| again == to), "not stable");
}

#[track_caller]
fn stays(text: &str) {
    formats(text, text);
}

/// The same for statements, which are put in a function.
#[track_caller]
fn body(from: &str, to: &str) {
    let indented: String = to
        .lines()
        .map(|l| match l {
            "" => "\n".to_string(),
            l => format!("    {l}\n"),
        })
        .collect();
    formats(
        &format!("fn f() {{\n{from}\n}}"),
        &format!("fn f() {{\n{indented}}}\n"),
    );
}

#[test]
fn spaces() {
    body("let  x:int=1+2 *-3", "let x: int = 1 + 2 * -3");
    body(
        "x+=a<b&&c|d||!e;y= - 1",
        "x += a < b && c | d || !e; y = -1",
    );
    body("f ( a,b ) [ 0 ] . g ? . 0 . 1", "f(a, b)[0].g?.0.1");
    body("let p = P{x:1,y}", "let p = P { x: 1, y }");
    body("if a{b}else{}", "if a { b } else {}");
    body("for i in 0 .. n {  }", "for i in 0..n {}");
    body("for i in - 1 .. - n {}", "for i in -1..-n {}");
    body("for i in 0 ..= n+1 {  }", "for i in 0..=n + 1 {}");
    body("for (var k , v) in pairs {}", "for (var k, v) in pairs {}");
    body("let P{var x,y:var z}=p", "let P { var x, y: var z } = p");
    body(
        "let f=fn( ( var a,b ):( int,int ) )=>a",
        "let f = fn((var a, b): (int, int)) => a",
    );
    body(
        "match x{A(_)|B=>1,2 ..= 3=>4}",
        "match x { A(_) | B => 1, 2..=3 => 4 }",
    );
    body(
        "let f=fn( x:int )->int{x}",
        "let f = fn(x: int) -> int { x }",
    );
    body("f( fn( )=>1 )( 2 )", "f(fn() => 1)(2)");
    body("return( 1,2 )", "return (1, 2)");
    formats(
        "type A[ T:Copy+Eq ] struct{f:fn( & T )->&mut fn( )}",
        "type A[T: Copy + Eq] struct { f: fn(&T) -> &mut fn() }\n",
    );
    formats(
        "impl[ T ]S for A[ T ]{fn f( & mut self,x:Box[ dyn S ] ){}}",
        "impl[T] S for A[T] { fn f(&mut self, x: Box[dyn S]) {} }\n",
    );
}

#[test]
fn one_side_or_two() {
    body("a = b -c", "a = b - c");
    body("f(-c, *d, &e, &&g)", "f(-c, *d, &e, &&g)");
    body("a - -b * *c & &d && &e", "a - -b * *c & &d && &e");
    body(
        "a[0] -1; a? -1; (a) -1; 'a' -1",
        "a[0] - 1; a? - 1; (a) - 1; 'a' - 1",
    );
    body("return -1", "return -1");
    // On a line of its own it starts a statement.
    body("a\n- b\n* c = 1\n& d", "a\n-b\n*c = 1\n&d");
    body("a -\nb", "a -\n    b");
    body("match x { - 1 | - 2 => - 3 }", "match x { -1 | -2 => -3 }");
    // `mut` is a name in most places.
    body(
        "&mut - x; &mut (a, b); &mut * c",
        "&mut -x; &mut (a, b); &mut *c",
    );
    body(
        "a & mut (x); mut -x; mut [1]",
        "a & mut(x); mut - x; mut[1]",
    );
}

/// Without a space these would become other tokens.
#[test]
fn tokens_that_would_run_together() {
    body("& & x", "& &x");
    body("& && x", "& &&x");
    body("&& & x", "&&&x");
    body("1 . 0", "1 .0");
    body("1 .foo(); 0x1 .0", "1.foo(); 0x1 .0");
    body("1.5 .0; t.0 .1; 1e5 .0", "1.5.0; t.0.1; 1e5 .0");
    body("for i in 0 .. 1.0 {}", "for i in 0..1.0 {}");
}

#[test]
fn text_is_kept() {
    body(
        r#"p( "  a\n\"//b" ,'"','\'' , '/' ,"\u{e9}é→" ,0xFF_u, 1_000)"#
            .replace("0xFF_u", "0xFF_0")
            .as_str(),
        r#"p("  a\n\"//b", '"', '\'', '/', "\u{e9}é→", 0xFF_0, 1_000)"#,
    );
    // A string can go over several lines, which are left alone.
    formats(
        "fn f() {\nlet s = \"a  \n\n\n  b\\n\r\n\"  // c\nx // d\n}",
        "fn f() {\n    let s = \"a  \n\n\n  b\\n\r\n\"  // c\n    x  // d\n}\n"
            .replace("\"  // c", "\"      // c")
            .as_str(),
    );
}

#[test]
fn indentation() {
    body(
        "if a {\nb\n} else if c {\nd(\ne,\n[f\n)\n} else {\n}"
            .replace("[f", "f")
            .as_str(),
        "if a {\n    b\n} else if c {\n    d(\n        e,\n        f,\n    )\n} else {\n}",
    );
    // `else` on a line of its own.
    body("if a {\n}\nelse {\nb\n}", "if a {\n}\nelse {\n    b\n}");
    // One level for each line, however many brackets it opens.
    body("a(b(fn(x) {\nx\n}))", "a(b(fn(x) {\n    x\n}))");
    body(
        "a.map(fn(x) => x.y).each(b, fn(z) {\nz\n})",
        "a.map(fn(x) => x.y).each(b, fn(z) {\n    z\n})",
    );
    body(
        "let x = a\n.b()\n.c(fn(x) {\nx\n})\n.d",
        "let x = a\n    .b()\n    .c(fn(x) {\n        x\n    })\n    .d",
    );
    body(
        "let x =\na +\nb *\nc\nd",
        "let x =\n    a +\n    b *\n    c\nd",
    );
    body(
        "f(a +\nb, c\n.d())\nf(\na +\nb,\n)\nf({ a +\nb })",
        "f(a +\n    b, c\n    .d())\nf(\n    a +\n        b,\n)\nf({ a +\n        b })",
    );
    body("f(a,\nb, c(\nd))", "f(a,\n    b, c(\n        d))");
}

/// A block belongs to the line with the `if`, not to the line of its `{`.
#[test]
fn blocks_after_a_long_head() {
    body("if a &&\nb {\nc\n}", "if a &&\n    b {\n    c\n}");
    body(
        "if let P { x, .. } = a &&\nb {\nc\n} else if d ||\ne {\n}",
        "if let P { x, .. } = a &&\n    b {\n    c\n} else if d ||\n    e {\n}",
    );
    body(
        "match x {\nA |\nB => {\nc\n}\nC if d ||\ne => f(\n1\n)\n}",
        "match x {\n    A |\n        B => {\n        c\n    }\n    C if d ||\n        e => f(\n        1,\n    )\n}",
    );
    formats(
        "fn f(a: int,\nb: int) -> int {\na\n}\nfn g(\na: int\n) {\n}",
        "fn f(a: int,\n    b: int) -> int {\n    a\n}\n\nfn g(\n    a: int,\n) {\n}\n",
    );
}

#[test]
fn blank_lines() {
    formats(
        "\n\nfn f() {\n\n\na\n\n\n\nb\n\n}\n\n\n",
        "fn f() {\n    a\n\n    b\n}\n",
    );
    formats("\n \n// a\n\n\n// b\n\n", "// a\n\n// b\n");
    body("f(\n\na,\n\nb\n\n)", "f(\n    a,\n\n    b,\n)");
    body("if a { // b\n\n// c\n\n}", "if a {  // b\n    // c\n}");
    formats("", "");
    formats(" \n\t\n", "");
}

/// After a declaration of several lines, one with a body gets a blank line.
#[test]
fn blank_lines_between_declarations() {
    formats(
        "fn f() {\n}\nfn g() {}\nfn h() {}\n// i\nfn i() {\n}\n// j\n// j\ntype J struct {}",
        "fn f() {\n}\n\nfn g() {}\nfn h() {}\n// i\nfn i() {\n}\n\n// j\n// j\ntype J struct {}\n",
    );
    formats(
        "trait T {\nfn a() {\n}\nfn b()\nfn c() {\n}\nfn d() {}\n}\nimpl T for fn(int) {\nfn b() {\n}\nfn e() {}\n}",
        "trait T {\n    fn a() {\n    }\n    fn b()\n    fn c() {\n    }\n\n    fn d() {}\n}\n\nimpl T for fn(int) {\n    fn b() {\n    }\n\n    fn e() {}\n}\n",
    );
    // There is one already.
    stays("fn f() {\n}\n// about f\n\n// about g\nfn g() {}\n");
    // The first declaration of a file is as long as it looks.
    stays("// A file.\n// a\nfn f() {}\nfn g() {}\n");
}

#[test]
fn comments_on_their_own_line() {
    body(
        "//a\nif b {\n//c\n}\n// d\nelse {\ne\n//f\n}\n//g",
        "//a\nif b {\n    //c\n}\n// d\nelse {\n    e\n    //f\n}\n//g",
    );
    body(
        "a +\n// b\nc\n// d\n.e()",
        "a +\n    // b\n    c\n    // d\n    .e()",
    );
    body("f(\n// a\n)", "f(\n    // a\n)");
    body("f(a\n// b\n)", "f(a,\n    // b\n)");
    formats("fn f() {}\n// a \t\n  // b", "fn f() {}\n// a\n// b\n");
}

#[test]
fn comments_after_code_line_up() {
    body(
        "a // 1\nb(\"éé\") // 2\nccc\nd // 3\n\nee // 4",
        "a        // 1\nb(\"éé\")  // 2\nccc\nd  // 3\n\nee  // 4",
    );
    // Not with those in a block.
    body(
        "if abc { // 1\nd // 2\ne // 3\n} // 4\nf // 5",
        "if abc {  // 1\n    d  // 2\n    e  // 3\n}  // 4\nf  // 5",
    );
    body("f(a // 1\n)", "f(a,  // 1\n)");
}

#[test]
fn commas() {
    body("f(\na\n)", "f(\n    a,\n)");
    body("f(a, b,)", "f(a, b)");
    body("f(a,)", "f(a)");
    body("f(a,\nb)", "f(a,\n    b)");
    body("f(\na,)", "f(\n    a)");
    body("f(a, fn() {\nb\n})", "f(a, fn() {\n    b\n})");
    body("vec[1,]; vec[\n1\n]", "vec[1]; vec[\n    1,\n]");
    body("P { x: 1, }; P {\nx: 1\n}", "P { x: 1 }; P {\n    x: 1,\n}");
    formats(
        "fn f[T,](\nself\n) {}\ntype A[T,] enum { B(\nx: int\n), }\nimpl[T,] A[T] {}",
        "fn f[T](\n    self,\n) {}\n\ntype A[T] enum { B(\n    x: int,\n) }\n\nimpl[T] A[T] {}\n",
    );
    // Nothing may follow `..`.
    body(
        "let P {\nx,\n..\n} = p; let P { x, .. } = p",
        "let P {\n    x,\n    ..\n} = p; let P { x, .. } = p",
    );
    // Where line breaks separate items too, commas stay as they are.
    body(
        "match a {\nB => 1,\nC => 2\n}\nmatch a { B => 1, }",
        "match a {\n    B => 1,\n    C => 2\n}\nmatch a { B => 1 }",
    );
    stays("type A enum {\n    B,\n    C\n}\n");
    // The value of a block isn't an item.
    body("f({\na\n})", "f({\n    a\n})");
}

/// With one item, a comma can mean something.
#[test]
fn commas_that_mean_something() {
    body("(a,)", "(a,)");
    body("(a\n)", "(a\n)");
    body("(\na, )", "(\n    a,)");
    body("(a, b,)", "(a, b)");
    body("(\na, b\n)", "(\n    a, b,\n)");
    body(
        "let (a,): (int,) = &mut (b,)",
        "let (a,): (int,) = &mut (b,)",
    );
    body("f[int,](1); x.vec[0]", "f[int,](1); x.vec[0]");
    body("v[\ni\n]; x.vec[\n0\n]", "v[\n    i\n]; x.vec[\n    0\n]");
    body("a\n(b,)", "a\n(b,)");
}

#[test]
fn line_endings_and_tabs() {
    formats(
        "// a\r\nfn f() {\r\n\tx \r\n\r\n\r\n\ty // b\t\r\n}",
        "// a\nfn f() {\n    x\n\n    y  // b\n}\n",
    );
}

#[test]
fn lines_are_neither_joined_nor_split() {
    stays("fn f() { a; b }\nfn g() {}\n");
    body("a; b\nc;", "a; b\nc;");
    body(
        "let x = if a { 1 }\nelse { 2 }",
        "let x = if a { 1 }\nelse { 2 }",
    );
    formats("fn f() {} fn g() {}", "fn f() {} fn g() {}\n");
}

#[test]
fn packages() {
    formats(
        "// A file.\nimport b . c\nimport a  as  x // why\nimport a\nfn f() {}",
        "// A file.\nimport a\nimport a as x  // why\nimport b.c\nfn f() {}\n",
    );
    // Only within a group, and not around one of several lines.
    stays("import b\n\nimport a\n// about c\nimport c\n");
    stays("import b.\n    c\nimport a\n");
    formats(
        "pub  type A struct{\npub  x:t . B[ int ]\ny:t.C\n}\nimpl t . D for A{\nfn f(){}\n}\nimpl A{pub fn g(){}}",
        "pub type A struct {\n    pub x: t.B[int]\n    y: t.C\n}\n\nimpl t.D for A {\n    fn f() {}\n}\n\nimpl A { pub fn g() {} }\n",
    );
    body(
        "let p = t . P{x:1}\nmatch s {\nt.S.A( x )=>t.f( - x ),\nt.P{x,\n..}=>t.Q{\nz:1}\n}",
        "let p = t.P { x: 1 }\nmatch s {\n    t.S.A(x) => t.f(-x),\n    t.P { x,\n        .. } => t.Q {\n        z: 1 }\n}",
    );
    // `import` and `pub` are names everywhere else.
    body("import.x=pub(import)\npub", "import.x = pub(import)\npub");
}

#[test]
fn syntax_errors() {
    let codes = |src: &str| match format(src) {
        Err(Error::Syntax(diags)) => diags.iter().map(|d| d.code).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(codes("fn f( {}"), ["E0101"]);
    assert_eq!(codes("fn f() { $ \"a }"), ["E0001", "E0002", "E0101"]);
    assert_eq!(codes("\u{feff}fn f() {}"), ["E0001"]);
}
