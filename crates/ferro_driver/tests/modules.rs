//! Modules on disk: `ferro.mod`, packages that import each other, what they
//! are called, and `check --all` and `test` for all of them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A fresh directory with `files` as (path, contents).
fn module(files: &[(&str, &str)]) -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-modules").unwrap().join("dir");
    std::fs::create_dir(&dir).unwrap();
    for (name, text) in files {
        write(&dir, name, text);
    }
    dir
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn remove(dir: &Path) {
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

fn ferro(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

/// Asserts the exit status and the whole of both outputs of `ferro args`.
#[track_caller]
fn expect(dir: &Path, args: &[&str], status: i32, stdout: &str, stderr: &str) {
    let out = ferro(dir, args);
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    let got = (out.status.code(), text(&out.stdout), text(&out.stderr));
    assert_eq!(got, (Some(status), stdout.into(), stderr.into()));
}

/// The codes and places of the errors and warnings of `ferro args`.
#[track_caller]
fn reported(dir: &Path, args: &[&str]) -> Vec<String> {
    let err = String::from_utf8(ferro(dir, args).stderr).unwrap();
    assert!(!err.contains("internal"), "{err}");
    let mut found = vec![];
    let mut code = None;
    for line in err.lines() {
        if let Some((_, rest)) = line.split_once('[')
            && line.starts_with(['e', 'w'])
        {
            code = rest.split_once(']').map(|(code, _)| code);
        }
        if let Some((_, place)) = line.split_once("--> ")
            && let Some(code) = code.take()
        {
            let line = place.rsplit_once(':').unwrap().0;
            found.push(format!("{code} {line}"));
        }
    }
    found
}

const TEXT: &str = "pub fn twice(n: int) -> int { n + n }\n";

#[test]
fn programs_in_a_module() {
    let main = "import app.text\nfn main() { println(\"{}\", text.twice(4)) }\n";
    let dir = module(&[
        ("ferro.mod", "// The top.\nmodule app\n"),
        ("main.fe", main),
        ("text/text.fe", TEXT),
        ("cmd/word-count/a.fe", main),
        ("cmd/word-count/b.fe", "fn b() { panic(\"b\") }\n"),
        (
            "cmd/alone.fe",
            "import app.text as t\nfn main() { println(\"{}\", t.twice(1))\n    panic(\"end\") }\n",
        ),
    ]);
    expect(&dir, &["run"], 0, "8\n", "");
    expect(&dir, &["run", "main.fe"], 0, "8\n", "");
    // The module is found from below.
    expect(&dir.join("cmd"), &["run", "word-count"], 0, "8\n", "");
    expect(&dir.join("cmd/word-count"), &["run"], 0, "8\n", "");
    expect(&dir.join("text"), &["check"], 0, "", "");
    // A single file, named from the top of the module wherever it is run.
    let end = "panic at cmd/alone.fe:3:5: end\n";
    expect(&dir, &["run", "cmd/alone.fe"], 101, "2\n", end);
    expect(&dir.join("cmd"), &["run", "alone.fe"], 101, "2\n", end);
    // Executables.
    expect(&dir, &["build"], 0, "", "");
    assert!(dir.join("app").is_file());
    let args = ["build", "cmd/word-count", "--emit=c"];
    expect(&dir, &args, 0, "", "");
    assert!(dir.join("word-count").is_file() && dir.join("word-count.c").is_file());
    expect(
        &dir.join("cmd"),
        &["check", "missing.fe"],
        1,
        "",
        "error: cannot read `missing.fe`: No such file or directory (os error 2)\n",
    );
    remove(&dir);
}

#[test]
fn a_package_that_cannot_run() {
    let dir = module(&[("ferro.mod", "module app"), ("text/text.fe", TEXT)]);
    let wanted = "error[E0211]: no `main` function found
  = hint: add `fn main() { ... }`

error: could not compile `app.text` due to 1 previous error(s)
";
    expect(&dir, &["run", "text"], 1, "", wanted);
    expect(&dir, &["run"], 1, "", "error: no `.fe` files in `.`\n");
    remove(&dir);
}

#[test]
fn a_broken_module_file() {
    let dir = module(&[("main.fe", "fn main() {}\n"), ("sub/a.fe", TEXT)]);
    let root = dir.canonicalize().unwrap();
    for (text, line, message) in [
        ("", 1, "expected a line `module <name>`"),
        (
            "module app\nuse x\n",
            2,
            "expected `module <name>`, found `use x`",
        ),
        ("\nmodule std", 2, "no module can be called `std`"),
        ("module a\nmodule b", 2, "the module has a name already"),
        (
            "module my-app",
            1,
            "`my-app` can't be the name of a module: it needs letters, digits and `_`, and can't start with a digit or `_`",
        ),
    ] {
        write(&dir, "ferro.mod", text);
        let wanted = format!("error: {}/ferro.mod:{line}: {message}\n", root.display());
        for args in [
            &["check"][..],
            &["run", "main.fe"],
            &["check", "sub"],
            &["check", "--all"],
            &["test"],
        ] {
            expect(&dir, args, 1, "", &wanted);
        }
    }
    std::fs::write(dir.join("ferro.mod"), [0xff, 0xfe]).unwrap();
    let out = ferro(&dir, &["check"]);
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.starts_with("error: cannot read `"), "{err}");
    remove(&dir);
}

/// `ferro check` looks at one package and its imports, `--all` at every one.
#[test]
fn check_all() {
    let dir = module(&[
        ("main.fe", "fn main() {}\n"),
        ("b/b.fe", "import app.a\npub fn b() -> int { a.a() }\n"),
        (
            "a/a.fe",
            "import app.b\npub fn a() -> int { b.b() }\nfn wrong() -> int { true }\n",
        ),
        ("a/a_test.fe", "not looked at"),
        ("tool-1/main.fe", "import app.none\nfn main(n: int) {}\n"),
        ("tool-1/deep/a.fe", "import app.c\nfn main() {}\n"),
        ("c/c.fe", "pub fn c() {}\n"),
        (".git/a.fe", "not looked at"),
        ("_old/a.fe", "not looked at"),
        ("vendor/ferro.mod", "module vendor\n"),
        ("vendor/a.fe", "not looked at"),
        ("vendor/sub/a.fe", "not looked at"),
        ("only_tests/a_test.fe", "not looked at"),
        ("nothing/readme.txt", "not looked at"),
    ]);
    let alone = ferro(&dir, &["check", "--all"]);
    let err = String::from_utf8(alone.stderr).unwrap();
    assert_eq!(alone.status.code(), Some(1));
    assert_eq!(
        err,
        "error: `.` isn't in a module: there is no `ferro.mod` in its directory or above\n"
    );
    write(&dir, "ferro.mod", "module app");
    expect(&dir, &["check"], 0, "", "");
    let wanted = [
        "E0503 tool-1/main.fe:1",
        "E0502 b/b.fe:1",
        "E0211 tool-1/main.fe:2",
        "E0202 a/a.fe:3",
    ];
    assert_eq!(reported(&dir, &["check", "--all"]), wanted);
    // From anywhere in the module.
    assert_eq!(reported(&dir, &["check", "--all", "tool-1/deep"]), wanted);
    assert_eq!(reported(&dir.join("c"), &["check", "--all"]), wanted);
    // Not from a place that doesn't exist.
    let nowhere = ferro(&dir, &["check", "--all", "nowhere"]);
    let err = String::from_utf8(nowhere.stderr).unwrap();
    assert_eq!(nowhere.status.code(), Some(1));
    assert!(err.starts_with("error: cannot read `nowhere`: "), "{err}");
    write(&dir, "b/b.fe", "pub fn b() -> int { 1 }\n");
    write(&dir, "a/a.fe", "pub fn a() -> int { 1 }\n");
    write(&dir, "tool-1/main.fe", "fn main() {}\n");
    assert_eq!(
        reported(&dir, &["check", "--all"]),
        ["W0501 tool-1/deep/a.fe:1"]
    );
    for args in [
        &["run", "--all"][..],
        &["build", "--all"],
        &["test", "--all"],
    ] {
        let out = ferro(&dir, args);
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(
            err.starts_with("error: `--all` only applies to `check`\n"),
            "{err}"
        );
    }
    remove(&dir);
}

/// Packages are only read if something imports them, and once.
#[test]
fn only_what_is_imported() {
    let dir = module(&[
        ("ferro.mod", "module app"),
        (
            "main.fe",
            "import app.a\nimport app.b\nfn main() { println(\"{} {}\", a.a(), b.b()) }\n",
        ),
        ("a/a.fe", "import app.b as x\npub fn a() -> int { x.b() }\n"),
        (
            "b/b.fe",
            "pub fn b() -> int { 1 }\nfn wrong() { 1 + true }\n",
        ),
        ("c/c.fe", "not a program"),
        ("b/c/c.fe", "not a program"),
    ]);
    assert_eq!(reported(&dir, &["check"]), ["E0202 b/b.fe:2"]);
    write(&dir, "b/b.fe", "pub fn b() -> int { 1 }\n");
    expect(&dir, &["run"], 0, "1 1\n", "");
    remove(&dir);
}

/// Without the import of its trait, a method can't be called, although the
/// import isn't named. So it is no import that can be removed (W0501).
#[test]
fn imports_for_methods() {
    let dir = module(&[
        ("ferro.mod", "module app"),
        (
            "main.fe",
            "import app.near\nimport app.other\nfn main() { println(\"{} {}\", 5.go(), b()) }\n",
        ),
        ("b.fe", "import app.sum\nfn b() -> int { sum.zero() }\n"),
        // The trait is in a package that this one imports.
        (
            "near/a.fe",
            "import app.far\npub fn n() -> int { far.f() }\n",
        ),
        (
            "far/a.fe",
            "pub fn f() -> int { 1 }\npub trait Go { fn go(&self) -> int }\nimpl Go for int { fn go(&self) -> int { *self } }\n",
        ),
        ("sum/a.fe", "pub fn zero() -> int { 0 }\n"),
        ("other/a.fe", "pub trait Other { fn go2(&self) }\n"),
    ]);
    assert_eq!(reported(&dir, &["run"]), ["W0501 main.fe:2"]);
    // Another import that is used brings the trait too.
    write(&dir, "b.fe", "import app.far\nfn b() -> int { far.f() }\n");
    assert_eq!(
        reported(&dir, &["run"]),
        ["W0501 main.fe:1", "W0501 main.fe:2"]
    );
    write(
        &dir,
        "main.fe",
        "fn main() { println(\"{}\", 5.go() + b()) }\n",
    );
    expect(&dir, &["run"], 0, "6\n", "");
    remove(&dir);
}

#[cfg(unix)]
#[test]
fn links_between_directories() {
    let dir = module(&[
        ("ferro.mod", "module app"),
        (
            "main.fe",
            "import app.link\nfn main() { println(\"{}\", link.twice(1)) }\n",
        ),
        ("text/text.fe", TEXT),
    ]);
    std::os::unix::fs::symlink("text", dir.join("link")).unwrap();
    // One that never ends.
    std::os::unix::fs::symlink("..", dir.join("text/up")).unwrap();
    expect(&dir, &["run"], 0, "2\n", "");
    expect(&dir, &["check", "--all"], 0, "", "");
    remove(&dir);
}

const TEST: &str = "fn test_twice() { assert_eq(twice(2), 4) }\n";

#[test]
fn tests_of_a_module() {
    let dir = module(&[
        ("ferro.mod", "module app"),
        // Not even `main.fe` can import tests.
        (
            "main.fe",
            "import app.text\nfn main() {}\nfn four() -> int { text.twice(2) }\n",
        ),
        ("main_test.fe", "fn test_four() { assert_eq(four(), 4) }\n"),
        ("text/text.fe", TEXT),
        (
            "text/text_test.fe",
            &format!("{TEST}fn test_fails() {{ panic(\"no\") }}\n"),
        ),
        (
            "text/wide/a.fe",
            "import app.text\npub fn wide() -> int { text.twice(8) }\n",
        ),
        // Tests can import what the package doesn't.
        ("util/util.fe", "pub fn one() -> int { 1 }\n"),
        (
            "util/util_test.fe",
            "import app.text.wide\nimport app.text\nfn test_all() { assert_eq(one() + wide.wide() + text.twice(1), 19) }\n",
        ),
        (
            "only-tests/a_test.fe",
            "fn test_file() { assert_eq(read_file(&\"a.txt\"), Ok(\"a\")) }\n",
        ),
        ("only-tests/a.txt", "a"),
    ]);
    let wanted = "\
ok    app              1 test
ok    app.only-tests   1 test
FAIL  app.text         1 of 2 tests failed

--- test_fails
panic at text/text_test.fe:2:19: no

ok    app.text.wide    no tests
ok    app.util         1 test
";
    expect(&dir, &["test"], 1, wanted, "");
    // The whole module, from anywhere in it.
    expect(&dir.join("text/wide"), &["test"], 1, wanted, "");
    // One package.
    let wide = "ok    app.text.wide   no tests\n\nno tests: a test is a function `test_...` in a file `..._test.fe`\n";
    expect(&dir, &["test", "text/wide"], 0, wide, "");
    expect(
        &dir.join("text"),
        &["test", "../util"],
        0,
        "ok    app.util   1 test\n",
        "",
    );
    expect(
        &dir.join("util"),
        &["test", "."],
        0,
        "ok    app.util   1 test\n",
        "",
    );
    let filtered = "\
ok    app              1 test
ok    app.only-tests   no tests
ok    app.text         no tests
ok    app.text.wide    no tests
ok    app.util         no tests
";
    expect(&dir, &["test", "--filter", "four"], 0, filtered, "");
    remove(&dir);
}

/// Errors and warnings of a package are printed once, even if others import
/// it, and don't keep the rest from being tested.
#[test]
fn tests_of_a_module_with_errors() {
    let dir = module(&[
        ("ferro.mod", "module app"),
        ("a/a.fe", "pub fn a() -> int { true }\n"),
        ("b/b.fe", "import app.a\npub fn b() -> int { a.a() }\n"),
        ("c/c.fe", "import app.d\npub fn c() {}\n"),
        ("c/c_test.fe", "fn test_c() { c() }\n"),
        ("d/d.fe", "import app.c\n"),
        ("e/e.fe", "import app.f\npub fn e() {}\n"),
        ("e/e_test.fe", "fn test_e() { e() }\n"),
        ("f/f.fe", "import app.e\n"),
        ("f/g/g.fe", "import app.h\npub fn g() {}\n"),
        ("f/g/g_test.fe", "fn test_g() { g() }\n"),
        ("h/h.fe", "pub fn h() {}\n"),
    ]);
    // A circle through a test file is one too.
    write(
        &dir,
        "h/h_test.fe",
        "import app.f.g\nfn test_h() { g.g() }\n",
    );
    std::fs::write(dir.join("h/other.txt"), "").unwrap();
    let out = ferro(&dir, &["test"]);
    let wanted = "\
FAIL  app.a     doesn't compile
FAIL  app.b     doesn't compile
FAIL  app.c     doesn't compile
FAIL  app.d     doesn't compile
FAIL  app.e     doesn't compile
FAIL  app.f     doesn't compile
ok    app.f.g   1 test
FAIL  app.h     doesn't compile
";
    assert_eq!(String::from_utf8_lossy(&out.stdout), wanted);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(err.matches("error[E0202]").count(), 1, "{err}");
    assert_eq!(
        err.matches("warning[W0501]: the import `app.h`").count(),
        1,
        "{err}"
    );
    assert!(
        err.contains("circle: `app.h` -> `app.f.g` -> `app.h`"),
        "{err}"
    );
    assert!(
        err.contains("error: could not compile `app.b` due to 1 previous error(s)\n"),
        "{err}"
    );
    remove(&dir);
}

/// Types are named with their package where they come from another one, in
/// errors of the checker and of the later stages.
#[test]
fn names_in_messages() {
    let dir = module(&[
        ("ferro.mod", "module app"),
        (
            "text/table.fe",
            "\
import app.html.table as html
pub type Table struct { pub rows: int }
pub fn bad() -> html.Table { Table { rows: 1 } }
",
        ),
        (
            "html/table/table.fe",
            "\
pub type Table struct { pub cells: int }
pub type Pair[T] struct { pub a: T }
",
        ),
        (
            "sql/table/table.fe",
            "pub type Table struct { pub name: String }\n",
        ),
    ]);
    // The messages, the labels of what they are about, and the notes.
    let messages = |path: &str| {
        let err = String::from_utf8(ferro(&dir, &["check", path]).stderr).unwrap();
        let lines = err.lines().filter_map(|l| match l.split_once("^ ") {
            Some((_, label)) => Some(label.to_string()),
            None if l.starts_with("error[") => Some(l.split_once(": ")?.1.to_string()),
            None => Some(l.split_once("note: ")?.1.to_string()),
        });
        lines.collect::<Vec<_>>()
    };
    let mismatch = "mismatched types";
    let wanted = [mismatch, "expected `table.Table`, found `Table`"];
    assert_eq!(messages("text"), wanted);
    write(
        &dir,
        "text/table.fe",
        "\
import app.html.table as html
pub type Table struct { pub rows: int }
pub type Mine struct { x: int }
fn use_up[T](x: T) {}
pub fn moved(t: Table, p: html.Pair[Mine]) {
    use_up(t)
    use_up(t)
    use_up(p)
    use_up(p)
}
",
    );
    let moved = |name: &str, ty: &str| {
        [
            format!("use of moved value `{name}`"),
            "value used here after move".to_string(),
            format!("`{name}` has type `{ty}`, which is moved, not copied"),
        ]
    };
    let wanted = [moved("t", "Table"), moved("p", "table.Pair[Mine]")].concat();
    assert_eq!(messages("text"), wanted);
    write(
        &dir,
        "text/table.fe",
        "\
import app.html.table as html
pub type Table struct { pub rows: int }
pub fn grow[T](x: T, n: int) { if n > 0 { grow(html.Pair { a: x }, n - 1) } }
",
    );
    let wanted = [
        "this call of `grow` needs endlessly many copies of it",
        "`T` of `grow` is `table.Pair[T]` here, and larger each time around",
        "a generic function is compiled once for each type it is used with",
    ];
    assert_eq!(messages("text"), wanted);
    write(
        &dir,
        "text/table.fe",
        "pub type Table struct { pub rows: int }\n",
    );
    // Two that end in the same name have their whole paths.
    write(
        &dir,
        "main.fe",
        "\
import app.html.table
import app.sql.table as t
import app.text
fn main() {
    let a: table.Table = t.Table { name: \"x\" }
    let b: text.Table = table.Pair { a: 1 }
}
",
    );
    let wanted = [
        mismatch,
        "expected `app.html.table.Table`, found `app.sql.table.Table`",
        mismatch,
        "expected `text.Table`, found `app.html.table.Pair[i64]`",
    ];
    assert_eq!(messages("."), wanted);
    remove(&dir);
}
