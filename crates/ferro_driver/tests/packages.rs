//! Programs of several packages, made through the library, without imports or
//! a `ferro.mod`. Equal names in different packages are different
//! things, in the checker and in the generated C.

use std::process::Command;

use ferro_diag::SourceFile;
use ferro_driver::{BuildOptions, Program, Sanitize, Timings};
use ferro_syntax::ast::{ExprKind, PackageId};

/// A program of `packages`, each with its files as (name, text). The first
/// one has `main`.
fn program(packages: &[&[(&str, &str)]]) -> Program {
    let mut program = Program::new("app");
    for (i, files) in packages.iter().enumerate() {
        let files = files
            .iter()
            .map(|(name, text)| SourceFile::new(*name, *text));
        assert_eq!(program.add_package(files), Ok(PackageId(i as u32)));
    }
    program
}

/// The warnings or errors, as `check` finds them.
fn check(program: &Program) -> String {
    let diags = match ferro_driver::check(program, &mut Timings::default()) {
        Ok(fe) => fe.warnings,
        Err(diags) => diags,
    };
    ferro_driver::render_diagnostics(&diags, &program.sources)
}

/// One of everything that has a name, each under the same names. `$N` makes
/// the packages do different things.
const NAMES: &str = r#"
type Point struct { x: int, extra: $T }
type Kind enum { One(n: int), $V }
type Pair[A] struct { a: A, b: $T }
trait Named {
    fn name(&self) -> String { format("default $N of {}", self.short()) }
    fn short(&self) -> String
}
impl Named for Point { fn short(&self) -> String { format("$N{}", self.x) } }
impl Named for Kind { fn short(&self) -> String { "kind $N" }
    fn name(&self) -> String { "own $N" } }
impl Point {
    fn new(x: int) -> Point { Point { x: x, extra: $E } }
    fn sum(&self) -> int { self.x + $N }
}
impl[A: Clone] Pair[A] { fn first(&self) -> A { self.a.clone() } }
impl Display for Point { fn to_string(&self) -> String { "point $N" } }
impl Eq for Point {}
fn same[T: Named](x: &T) -> String { x.name() }
fn helper(p: &Point) -> int { let sum = p.sum(); let add = fn(n: int) => n + sum; add($N) }
fn all() {
    let p = Point.new(1)
    let q: Pair[Point] = Pair { a: Point.new(2), b: $E }
    println("$N: {:?} {} {} {}", p, p, helper(&p), p == q.first())
    println("$N: {:?} {}", q, same(&q.a))
    let k: Kind = $V
    let named: Box[dyn Named] = Box.new(Point.new(3))
    match &k { One(n) => println("{}", n), $V => println("$N: {} {}", same(&k), named.name()) }
}
"#;

fn names(n: &str, ty: &str, value: &str, variant: &str) -> String {
    let text = NAMES.replace("$N", n).replace("$T", ty);
    text.replace("$E", value).replace("$V", variant)
}

/// Every package is run by a function that `main` can't call yet, so the
/// test makes the call.
fn run_all(packages: &[&[(&str, &str)]]) -> String {
    let program = program(packages);
    let compiled = ferro_driver::compile_to_c(&program, false, &mut Timings::default());
    let compiled = compiled
        .unwrap_or_else(|d| panic!("{}", ferro_driver::render_diagnostics(&d, &program.sources)));
    let calls: String = (1..packages.len())
        .map(|p| format!("    f{p}_all();\n"))
        .collect();
    let start = "int main(void) {\n    f_main();\n";
    assert!(compiled.c.contains(start));
    let c = compiled.c.replace(start, &format!("{start}{calls}"));
    let dir = ferro_driver::temp_dir("ferro-packages").unwrap();
    let exe = dir.join("app");
    let opts = BuildOptions {
        sanitize: Sanitize::Address,
        ..BuildOptions::default()
    };
    if let Err(e) = ferro_driver::build_c(&c, &exe, &opts, &mut Timings::default()) {
        panic!("{e:?}\n{c}");
    }
    let output = Command::new(&exe).output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    String::from_utf8(output.stdout).unwrap() + &stderr
}

#[test]
fn equal_names_are_different_things() {
    let root = names("1", "String", "\"s\"", "Two") + "fn main() { all() }";
    let other = names("2", "Vec[int]", "vec[5]", "Three") + "fn main() -> int { 1 }";
    let got = run_all(&[&[("main.fe", &root)], &[("b/lib.fe", &other)]]);
    let expected = "\
1: Point { x: 1, extra: \"s\" } point 1 3 false
1: Pair { a: Point { x: 2, extra: \"s\" }, b: \"s\" } default 1 of 12
1: own 1 default 1 of 13
2: Point { x: 1, extra: [5] } point 2 5 false
2: Pair { a: Point { x: 2, extra: [5] }, b: [5] } default 2 of 22
2: own 2 default 2 of 23
";
    assert_eq!(got, expected);
}

#[test]
fn a_panic_names_the_file_of_its_package() {
    let main = "// one\n// two\nfn boom() {}\nfn main() { boom() }";
    let lib = "fn boom() { panic(\"b\") }\nfn all() { boom() }";
    let got = run_all(&[
        &[("main.fe", main)],
        &[("b/empty.fe", ""), ("b/lib.fe", lib)],
    ]);
    assert_eq!(got, "panic at b/lib.fe:1:13: b\n");
}

#[test]
fn a_package_does_not_see_the_names_of_another() {
    let lib = "\
type Thing struct { n: int }
type Kind enum { Round }
trait Shape { fn area(&self) -> int }
fn make() -> Thing { Thing { n: 1 } }
";
    let main = "\
fn main() { make() }
fn f(t: Thing) {}
fn g[T: Shape](t: T) {}
fn h() { let t = Thing { n: 1 } }
impl Thing { fn m(&self) {} }
impl Shape for int { fn area(&self) -> int { 1 } }
fn i() { Thing.new() }
fn j() { let k = Round; 1.area() }
";
    let program = program(&[&[("main.fe", main)], &[("b/lib.fe", lib)]]);
    let text = check(&program);
    for (line, code) in [
        (1, "E0201"),
        (2, "E0204"),
        (3, "E0204"),
        (4, "E0204"),
        (5, "E0204"),
        (6, "E0204"),
        (7, "E0201"),
        (8, "E0201"),
        (8, "E0225"),
    ] {
        let at = format!("--> main.fe:{line}:");
        let found = text
            .split("\n\n")
            .any(|d| d.contains(&at) && d.contains(code));
        assert!(found, "no {code} on line {line}:\n{text}");
    }
    assert_eq!(text.matches("error[").count(), 9, "{text}");
    // Not even in hints.
    let other = ["lib.fe", "Kind", "the trait `Shape`"];
    assert!(!other.iter().any(|s| text.contains(s)), "{text}");
}

/// What a package calls its own doesn't hide a built-in thing, or take a
/// name for a type parameter, anywhere else.
#[test]
fn names_that_shadow_built_ins_stay_in_their_package() {
    let own = "\
type Rc struct { n: int }
type T struct { n: int }
type Ordering enum { Up, Down }
fn println(x: Ordering) -> Rc { match x { Up => Rc { n: 1 }, Down => Rc { n: 2 } } }
fn all() { let _ = println(Up) }
";
    let builtin = "\
fn id[T](x: T) -> T { x }
fn order(a: int) -> Ordering { a.cmp(&1) }
fn main() {
    let r: Rc[int] = Rc.new(id(4))
    println(\"{} {:?}\", r, order(2))
}
";
    assert_eq!(
        check(&program(&[&[("main.fe", builtin)], &[("b/b.fe", own)]])),
        ""
    );
    let own_main = format!("{own}fn main() {{ all() }}");
    let builtin = builtin.replace("fn main", "fn all");
    let packages: &[&[(&str, &str)]] = &[&[("main.fe", &own_main)], &[("b/b.fe", &builtin)]];
    assert_eq!(run_all(packages), "4 Greater\n");
}

#[test]
fn main_is_looked_for_in_the_first_package() {
    let lib = ("b/b.fe", "fn main() {}");
    let mut program = program(&[&[("a.fe", "fn f() {}")], &[lib]]);
    assert!(check(&program).contains("error[E0211]: no `main` function found"));
    program.needs_main = false;
    assert_eq!(check(&program), "");
    // Compiling needs one all the same.
    let compiled = ferro_driver::compile_to_c(&program, false, &mut Timings::default());
    assert_eq!(compiled.err().unwrap()[0].code, "E0211");
}

/// The same name twice in one package is an error, in whichever files.
#[test]
fn errors_point_into_both_files() {
    let program = program(&[
        &[("main.fe", "fn main() {}\n")],
        &[("b/x.fe", "\nfn f() {}\n"), ("b/y.fe", "fn f() {}\n")],
    ]);
    assert_eq!(
        check(&program),
        "\
error[E0212]: the function `f` is defined multiple times
 --> b/y.fe:1:4
  |
1 | fn f() {}
  |    ^ redefined here
  |
 ::: b/x.fe:2:4
  |
2 | fn f() {}
  |    - first defined here
"
    );
}

#[test]
fn items_know_their_package_and_file() {
    let program = program(&[
        &[("main.fe", "fn main() { 1; }"), ("two.fe", "fn g() { 2; }")],
        &[("b/b.fe", "type T struct {}\nfn g() { 3; }")],
    ]);
    let fe = ferro_driver::check(&program, &mut Timings::default())
        .ok()
        .unwrap();
    let origins = fe.module.origins.iter();
    let origins: Vec<(u32, &str)> = origins
        .map(|o| (o.package.0, program.sources.file(o.file).name.as_str()))
        .collect();
    let expected = [(0, "main.fe"), (0, "two.fe"), (1, "b/b.fe"), (1, "b/b.fe")];
    assert_eq!(origins, expected);
    // No expression has the id of one in another file.
    let numbers = fe.module.exprs.iter().filter_map(|e| match e.kind {
        ExprKind::Int(n) => Some((n, program.sources.file_at(e.span.lo).name.as_str())),
        _ => None,
    });
    let numbers: Vec<(u64, &str)> = numbers.collect();
    assert_eq!(numbers, [(1, "main.fe"), (2, "two.fe"), (3, "b/b.fe")]);
}

/// Loading a program reports these, but this one wasn't loaded.
#[test]
fn imports_of_unknown_packages() {
    let program = program(&[&[(
        "main.fe",
        "import app.text\nfn main() { let p = text.P { x: 1 }; println(\"{}\", p.x) }",
    )]]);
    let errors = check(&program);
    let want = "error[E0502]: there is no package `app.text`\n --> main.fe:1:1";
    assert!(errors.starts_with(want), "{errors}");
    assert_eq!(errors.matches("error[").count(), 1, "{errors}");
}
