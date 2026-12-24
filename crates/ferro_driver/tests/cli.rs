//! Runs the built `ferro` binary to test its command-line behaviour.

use std::path::PathBuf;
use std::process::{Command, Output};

/// A program with one error (E0201), written to a fresh temporary directory.
fn bad_program() -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-cli").unwrap();
    let path = dir.join("bad.fe");
    std::fs::write(&path, "fn main() {\n    println(\"{}\", x)\n}\n").unwrap();
    path
}

/// Runs `ferro check bad.fe` with extra arguments and `NO_COLOR` set or
/// cleared. stderr is a pipe, never a terminal.
fn check(args: &[&str], no_color: Option<&str>) -> Output {
    let file = bad_program();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ferro"));
    cmd.arg("check").arg(&file).args(args);
    match no_color {
        Some(v) => cmd.env("NO_COLOR", v),
        None => cmd.env_remove("NO_COLOR"),
    };
    let out = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
    out
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn color_always_colours_errors() {
    let out = check(&["--color=always"], None);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("\x1b[1;31merror[E0201]\x1b[0m"), "{err}");
    assert!(
        err.contains("\n\x1b[1;31merror\x1b[0m: could not compile `bad.fe`"),
        "{err}"
    );
}

#[test]
fn color_never_is_plain() {
    let out = check(&["--color=never"], None);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("error[E0201]"), "{err}");
    assert!(!err.contains('\x1b'), "{err}");
}

#[test]
fn color_auto_is_plain_on_a_pipe() {
    let out = check(&[], None);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("error[E0201]"), "{err}");
    assert!(!err.contains('\x1b'), "{err}");
}

#[test]
fn color_always_overrides_no_color() {
    let out = check(&["--color=always"], Some("1"));
    assert!(stderr(&out).contains("\x1b[1;31merror"));
}

#[test]
fn unknown_color_value_is_a_usage_error() {
    let out = check(&["--color=bogus"], None);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("unknown `--color` value `bogus` (expected auto, always or never)")
    );
}

#[test]
fn color_always_colours_warnings() {
    let dir = ferro_driver::temp_dir("ferro-cli").unwrap();
    let file = dir.join("warn.fe");
    std::fs::write(
        &file,
        "fn main() {\n    match 1 {\n        _ => {}\n        2 => {}\n    }\n}\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .arg("check")
        .arg(&file)
        .arg("--color=always")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(0));
    let err = stderr(&out);
    assert!(err.starts_with("\x1b[1;33mwarning[W0402]\x1b[0m"), "{err}");
}
