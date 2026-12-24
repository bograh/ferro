//! Errors the `ferro` binary reports itself, about its input, its output
//! and the C compiler: none of them may lose the user's source file or be
//! reported as an internal compiler error unless they are one.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HELLO: &str = "fn main() {\n    println(\"hi\")\n}\n";

/// A fresh directory holding `files`, as (name, contents).
fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-driver-errors").unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

/// Runs `ferro` with `args` in `dir`.
fn ferro(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(args)
        .current_dir(dir)
        .env_remove("CC")
        .output()
        .unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn input_must_be_a_fe_file() {
    let dir = project(&[("prog", HELLO), ("prog.txt", HELLO)]);
    for (args, name) in [
        (&["build", "prog"][..], "prog"),
        (&["run", "prog.txt"][..], "prog.txt"),
        (&["check", "prog.txt"][..], "prog.txt"),
    ] {
        let out = ferro(&dir, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
        assert!(
            stderr(&out).starts_with(&format!(
                "error: `{name}` is not a Ferro source file (expected a `.fe` extension)\n"
            )),
            "{}",
            stderr(&out)
        );
    }
    // `build prog` used to write the executable over the source.
    assert_eq!(std::fs::read_to_string(dir.join("prog")).unwrap(), HELLO);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_refuses_to_overwrite_the_input() {
    let dir = project(&[("a.fe", HELLO)]);
    for o in ["a.fe", "./a.fe"] {
        let out = ferro(&dir, &["build", "a.fe", "-o", o]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert_eq!(
            stderr(&out),
            format!("error: the output path `{o}` is the input file\n")
        );
    }
    assert_eq!(std::fs::read_to_string(dir.join("a.fe")).unwrap(), HELLO);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unwritable_output_is_an_error_not_an_ice() {
    let dir = project(&[("a.fe", HELLO)]);
    std::fs::create_dir(dir.join("out")).unwrap();
    for (o, reason) in [
        ("out", "it is a directory"),
        ("missing/a", "No such file or directory"),
        ("a.fe/x", "`a.fe` is not a directory"),
    ] {
        let out = ferro(&dir, &["build", "a.fe", "-o", o]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(
            stderr(&out).starts_with(&format!("error: cannot write `{o}`: {reason}")),
            "{}",
            stderr(&out)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_c_compiler_is_an_error_not_an_ice() {
    let dir = project(&[("a.fe", HELLO)]);
    let out = ferro(&dir, &["build", "a.fe", "--cc=./no-such-cc"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).starts_with("error: could not run the C compiler `./no-such-cc`: "),
        "{}",
        stderr(&out)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn failing_c_compiler_is_named_in_the_ice() {
    let dir = project(&[("a.fe", HELLO)]);
    let out = ferro(&dir, &["build", "a.fe", "--cc=false"]);
    assert_eq!(out.status.code(), Some(101), "{}", stderr(&out));
    assert_eq!(
        stderr(&out),
        "internal compiler error in cc: the generated C failed to compile with `false`\n\
         (the C compiler printed nothing)\n\
         note: if `--cc` or `$CC` names an unusual C compiler, that may be the cause; \
         otherwise this is a bug in ferro\n"
    );
    assert!(!dir.join("a").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deeply_nested_expressions_do_not_overflow_the_stack() {
    // Each term nests the sum one level deeper on its left.
    let sum = vec!["1"; 5000].join(" + ");
    let parens = format!("{}1{}", "(".repeat(2000), ")".repeat(2000));
    let src = format!("fn main() {{\n    let a = {sum}\n    let b = {parens}\n}}\n");
    let dir = project(&[("deep.fe", &src)]);
    let out = ferro(&dir, &["check", "deep.fe"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let _ = std::fs::remove_dir_all(&dir);
}
