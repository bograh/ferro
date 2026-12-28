//! Programs of several files through the `ferro` binary: `run`, `build` and
//! `check` with a directory, and without a path. Then `--help`, `--version`
//! and the options that a command doesn't have.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const MAIN: &str = "fn main() {\n    println(\"{}\", double(4))\n}\n";
const DOUBLE: &str = "fn double(n: int) -> int { n * 2 }\n";

/// A fresh directory called `app`, holding `files` as (name, contents).
fn app(files: &[(&str, &str)]) -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-directories")
        .unwrap()
        .join("app");
    std::fs::create_dir(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

fn remove(app: &Path) {
    std::fs::remove_dir_all(app.parent().unwrap()).unwrap();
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

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Asserts the exit status and the whole of both outputs.
#[track_caller]
fn expect(out: &Output, status: i32, wanted_stdout: &str, wanted_stderr: &str) {
    let got = (out.status.code(), stdout(out), stderr(out));
    let wanted = (Some(status), wanted_stdout.into(), wanted_stderr.into());
    assert_eq!(got, wanted);
}

#[test]
fn run_takes_a_directory_or_the_current_one() {
    let app = app(&[
        ("main.fe", MAIN),
        ("double.fe", DOUBLE),
        // None of these is part of the program.
        ("double_test.fe", DOUBLE),
        (".#main.fe", "not Ferro"),
        ("notes.txt", "not Ferro"),
    ]);
    std::fs::create_dir_all(app.join("sub.fe")).unwrap();
    std::fs::write(app.join("sub.fe/x.fe"), "not Ferro").unwrap();
    let parent = app.parent().unwrap();
    expect(&ferro(&app, &["run"]), 0, "8\n", "");
    expect(&ferro(&app, &["run", "."]), 0, "8\n", "");
    expect(&ferro(parent, &["run", "app"]), 0, "8\n", "");
    expect(&ferro(parent, &["run", "app/", "--release"]), 0, "8\n", "");
    expect(&ferro(&app.join("sub.fe"), &["run", ".."]), 0, "8\n", "");
    // It leaves nothing behind.
    assert_eq!(std::fs::read_dir(&app).unwrap().count(), 6);
    remove(&app);
}

#[test]
fn a_file_alone_stays_that_file() {
    let app = app(&[
        ("main.fe", MAIN),
        ("double.fe", DOUBLE),
        ("one_test.fe", "fn main() { println(\"one\") }"),
    ]);
    let out = ferro(&app, &["check", "main.fe"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("error[E0201]: cannot find function `double`"),
        "{err}"
    );
    // A file is checked as a program, which needs a `main`.
    let out = ferro(&app, &["check", "double.fe"]);
    assert!(stderr(&out).contains("error[E0211]"), "{}", stderr(&out));
    // `_test.fe` is only left out of directories.
    expect(&ferro(&app, &["run", "one_test.fe"]), 0, "one\n", "");
    remove(&app);
}

#[test]
fn check_of_a_directory_needs_no_main() {
    let app = app(&[("double.fe", DOUBLE)]);
    expect(&ferro(&app, &["check"]), 0, "", "");
    let wanted = "\
error[E0211]: no `main` function found
  = hint: add `fn main() { ... }`

error: could not compile `app` due to 1 previous error(s)
";
    expect(&ferro(&app, &["run"]), 1, "", wanted);
    expect(&ferro(&app, &["build"]), 1, "", wanted);
    // If there is one, it has to be right.
    std::fs::write(app.join("main.fe"), "fn main(x: int) {}").unwrap();
    let out = ferro(&app, &["check"]);
    assert!(stderr(&out).contains("error[E0211]"), "{}", stderr(&out));
    remove(&app);
}

#[test]
fn build_names_the_executable_after_the_directory() {
    let app = app(&[("main.fe", MAIN), ("double.fe", DOUBLE)]);
    let run = |exe: &Path| stdout(&Command::new(exe).output().unwrap());
    expect(&ferro(&app, &["build", "--emit=c"]), 0, "", "");
    assert_eq!(run(&app.join("app")), "8\n");
    let c = std::fs::read_to_string(app.join("app.c")).unwrap();
    for file in ["main.fe", "double.fe"] {
        let path = app.join(file).canonicalize().unwrap();
        let path = ferro_codegen_c::c_string(&path.to_string_lossy());
        assert!(c.contains(&format!(" {path}\n")), "no #line for {file}");
    }
    assert!(c.contains(" \"app.c\"\n"));

    // From elsewhere, it is written to the current directory.
    let parent = app.parent().unwrap();
    let elsewhere = parent.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    expect(&ferro(&elsewhere, &["build", "../app"]), 0, "", "");
    assert_eq!(run(&elsewhere.join("app")), "8\n");

    // Next to the directory, its name is taken.
    let taken = "\
error: cannot write `app`: it is a directory
note: `-o <path>` gives the executable another name
";
    expect(&ferro(parent, &["build", "app"]), 1, "", taken);
    expect(&ferro(parent, &["build", "app", "-o", "prog"]), 0, "", "");
    assert_eq!(run(&parent.join("prog")), "8\n");
    remove(&app);
}

#[test]
fn build_refuses_to_overwrite_any_input() {
    let app = app(&[("main.fe", MAIN), ("app", DOUBLE)]);
    std::fs::rename(app.join("app"), app.join("double.fe")).unwrap();
    let wanted = "error: the output path `double.fe` is the input file\n";
    let out = ferro(&app, &["build", "-o", "double.fe"]);
    expect(&out, 1, "", wanted);
    // A directory whose own name is that of one of its files.
    let odd = app.parent().unwrap().join("double.fe");
    std::fs::rename(&app, &odd).unwrap();
    expect(&ferro(&odd, &["build"]), 1, "", wanted);
    let text = std::fs::read_to_string(odd.join("double.fe")).unwrap();
    assert_eq!(text, DOUBLE);
    remove(&odd);
}

#[test]
fn messages_name_files_relative_to_the_directory() {
    let app = app(&[
        ("a.fe", "// first\nfn main() { boom() }\n"),
        ("b.fe", "\n\nfn boom() { panic(\"b\") }\n"),
    ]);
    let parent = app.parent().unwrap();
    let out = ferro(parent, &["run", "app"]);
    expect(&out, 101, "", "panic at b.fe:3:13: b\n");
    // Errors come in the order of the file names.
    std::fs::write(app.join("c.fe"), "fn boom() { 1 }\nfn c() { x }\n").unwrap();
    std::fs::write(app.join("Z.fe"), "fn z() { y }\n").unwrap();
    let out = ferro(parent, &["check", "app"]);
    let wanted = "\
error[E0212]: the function `boom` is defined multiple times
 --> c.fe:1:4
  |
1 | fn boom() { 1 }
  |    ^^^^ redefined here
  |
 ::: b.fe:3:4
  |
3 | fn boom() { panic(\"b\") }
  |    ---- first defined here

error[E0201]: cannot find value `y` in this scope
 --> Z.fe:1:10
  |
1 | fn z() { y }
  |          ^ not found in this scope

error[E0202]: mismatched types
 --> c.fe:1:13
  |
1 | fn boom() { 1 }
  |             ^ expected `()`, found `i64`

error[E0201]: cannot find value `x` in this scope
 --> c.fe:2:10
  |
2 | fn c() { x }
  |          ^ not found in this scope

error: could not compile `app` due to 4 previous error(s)
";
    expect(&out, 1, "", wanted);
    remove(&app);
}

#[test]
fn directories_without_a_program() {
    let app = app(&[]);
    let parent = app.parent().unwrap();
    let wanted = "error: no `.fe` files in `app`\n";
    for command in ["run", "build", "check"] {
        expect(&ferro(parent, &[command, "app"]), 1, "", wanted);
    }
    expect(
        &ferro(&app, &["run"]),
        1,
        "",
        "error: no `.fe` files in `.`\n",
    );
    std::fs::write(app.join("a_test.fe"), MAIN).unwrap();
    let wanted = "error: no `.fe` files in `app` other than tests (`_test.fe`)\n";
    expect(&ferro(parent, &["run", "app"]), 1, "", wanted);
    let out = ferro(parent, &["run", "missing"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("error: cannot read `missing`: "), "{err}");
    remove(&app);
}

/// A sparse file takes no space on the disk, and it isn't read.
#[test]
fn more_source_than_positions_is_an_error() {
    let app = app(&[("a.fe", MAIN)]);
    let big = std::fs::File::create(app.join("big.fe")).unwrap();
    if big.set_len(1 << 32).is_err() {
        eprintln!("skipping more_source_than_positions_is_an_error: no large files here");
    } else {
        let wanted = "error: a program can't have more than 4 GiB of source\n";
        expect(&ferro(&app, &["check"]), 1, "", wanted);
        expect(&ferro(&app, &["check", "big.fe"]), 1, "", wanted);
    }
    remove(&app);
}

#[test]
fn help_and_version() {
    let dir = app(&[]);
    for args in [
        &["--help"][..],
        &["-h"],
        &["help"],
        &["run", "--help"],
        &["check", "missing.fe", "-h"],
    ] {
        let out = ferro(&dir, args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(
            stdout(&out).starts_with("usage: ferro <command>"),
            "{args:?}"
        );
        assert_eq!(stderr(&out), "");
    }
    let version = format!("ferro {}\n", env!("CARGO_PKG_VERSION"));
    expect(&ferro(&dir, &["--version"]), 0, &version, "");
    remove(&dir);
}

#[test]
fn options_that_a_command_ignores_are_usage_errors() {
    let app = app(&[("main.fe", "fn main() {}")]);
    for (args, message) in [
        (&["run", "-o", "x"][..], "`-o` only applies to `build`"),
        (&["check", "-o", "x"], "`-o` only applies to `build`"),
        (
            &["check", "main.fe", "--emit=c"],
            "`--emit=c` only applies to `run` and `build`",
        ),
        (
            &["check", "--release"],
            "`--release` only applies to `run`, `build` and `test`",
        ),
        (
            &["check", "--cc=tcc"],
            "`--cc` only applies to `run`, `build` and `test`",
        ),
    ] {
        let out = ferro(&app, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let start = format!("error: {message}\n\nusage: ");
        assert!(stderr(&out).starts_with(&start), "{}", stderr(&out));
    }
    assert_eq!(std::fs::read_dir(&app).unwrap().count(), 1);
    remove(&app);
}

/// The C that is written is the one that is built, and `--timings` counts
/// the work once.
#[test]
fn emit_c_compiles_once() {
    let app = app(&[("main.fe", "fn main() { println(\"hi\") }")]);
    let out = ferro(&app, &["run", "--emit=c", "--timings"]);
    assert_eq!(stdout(&out), "hi\n");
    assert_eq!(stderr(&out).matches(" codegen ").count(), 1);
    assert!(app.join("app.c").exists());
    // The C is written even if the C compiler can't be started.
    std::fs::remove_file(app.join("app.c")).unwrap();
    let out = ferro(&app, &["build", "--emit=c", "--cc=./missing"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(app.join("app.c").exists());
    std::fs::create_dir(app.join("main.c")).unwrap();
    let out = ferro(&app, &["build", "main.fe", "--emit=c"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("error: cannot write `main.c`: "), "{err}");
    remove(&app);
}
