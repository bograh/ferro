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

/// A program that prints its arguments, written to a fresh temporary
/// directory as `dir/args.fe`; returns `dir`.
fn args_program() -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-cli").unwrap();
    std::fs::write(
        dir.join("args.fe"),
        "fn main() {\n    println(\"{:?}\", std.process.args())\n    print(\"end\")\n    std.process.exit(4)\n}\n",
    )
    .unwrap();
    dir
}

/// Runs `ferro` in `dir` with `args`.
fn ferro_in(dir: &std::path::Path, args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ferro"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn run_passes_arguments_on() {
    use std::ffi::OsStr;
    let dir = args_program();
    let os = |s: &'static str| OsStr::new(s);
    let cases: &[(&[&OsStr], &str)] = &[
        (&[os("run"), os("args.fe")], "[]"),
        (
            &[os("run"), os("args.fe"), os("a"), os("b c")],
            r#"["a", "b c"]"#,
        ),
        // Options before the first argument are `ferro`'s, those after it
        // the program's.
        (
            &[os("run"), os("args.fe"), os("--release"), os("a"), os("-v")],
            r#"["a", "-v"]"#,
        ),
        (
            &[os("run"), os("args.fe"), os("--"), os("-v"), os("--")],
            r#"["-v", "--"]"#,
        ),
        // A directory, and the current one.
        (&[os("run"), os("."), os("x")], r#"["x"]"#),
        (&[os("run"), os("--"), os("-x")], r#"["-x"]"#),
    ];
    for (args, printed) in cases {
        let out = ferro_in(&dir, args);
        // The status and the output without a newline get through.
        assert_eq!(out.status.code(), Some(4), "{args:?}: {}", stderr(&out));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout, format!("{printed}\nend"), "{args:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn run_wants_dash_dash_before_an_option_for_the_program() {
    let dir = args_program();
    let out = ferro_in(&dir, &["run".as_ref(), "args.fe".as_ref(), "-v".as_ref()]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out)
            .contains("unknown option `-v`; to pass it to the program, write `--` before it"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn build_takes_no_arguments_for_the_program() {
    let dir = args_program();
    let out = ferro_in(&dir, &["build".as_ref(), "args.fe".as_ref(), "a".as_ref()]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("unexpected argument `a`"));
}

/// Arguments that aren't UTF-8 reach the program, converted lossily.
#[cfg(unix)]
#[test]
fn run_passes_invalid_utf8_lossily() {
    use std::os::unix::ffi::OsStrExt;
    let dir = args_program();
    let bad = std::ffi::OsStr::from_bytes(b"a\xffb");
    let out = ferro_in(&dir, &["run".as_ref(), "args.fe".as_ref(), bad]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(4), "{}", stderr(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout, "[\"a\u{FFFD}b\"]\nend");
}
