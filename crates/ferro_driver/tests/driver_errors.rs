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

#[cfg(unix)]
/// `ferro check` doesn't make the copies of generic functions, so only a
/// build finds out that there are too many. Not a compiler bug either.
#[test]
fn too_many_copies_of_a_generic_function() {
    let mut src = String::from("fn main() { f0(1, 2) }\n");
    for i in 0..20 {
        let next = i + 1;
        src += &format!(
            "fn f{i}[T](x: T, c: T) {{ if true {{ f{next}(vec[x], vec[c]) }} else {{ f{next}(Some(x), None) }} }}\n"
        );
    }
    src += "fn f20[T](x: T, c: T) {}\n";
    let dir = project(&[("many.fe", &src)]);
    let out = ferro(&dir, &["check", "many.fe"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let out = ferro(&dir, &["build", "many.fe"]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains("error[E0242]: the program needs more than 10000 copies of `f14`"),
        "{err}"
    );
    assert!(err.contains("--> many.fe:15:"), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn build_refuses_to_overwrite_a_link_to_the_input() {
    let dir = project(&[("a.fe", HELLO)]);
    std::fs::hard_link(dir.join("a.fe"), dir.join("hard.fe")).unwrap();
    std::os::unix::fs::symlink("a.fe", dir.join("soft.fe")).unwrap();
    for o in ["hard.fe", "soft.fe"] {
        let out = ferro(&dir, &["build", "a.fe", "-o", o]);
        assert_eq!(out.status.code(), Some(1), "{o}: {}", stderr(&out));
        assert_eq!(
            stderr(&out),
            format!("error: the output path `{o}` is the input file\n")
        );
        assert_eq!(std::fs::read_to_string(dir.join(o)).unwrap(), HELLO);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A relative `PATH` entry is made absolute, which can't be written into
/// `PATH` if the current directory has a `:` in its name.
#[cfg(unix)]
#[test]
fn relative_path_entry_in_a_directory_with_a_colon() {
    let dir = project(&[]);
    let cwd = dir.join("a:b");
    std::fs::create_dir(&cwd).unwrap();
    std::fs::write(cwd.join("a.fe"), HELLO).unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(PathBuf::from("tools")).chain(std::env::split_paths(&path));
    let out = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["build", "a.fe"])
        .current_dir(&cwd)
        .env_remove("CC")
        .env("PATH", std::env::join_paths(dirs).unwrap())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Writes an executable `dir/tools/mycc` that hands its arguments to `cc`.
#[cfg(unix)]
fn wrapper_cc(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(dir.join("tools")).unwrap();
    let script = dir.join("tools/mycc");
    std::fs::write(&script, "#!/bin/sh\nexec cc \"$@\"\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn relative_c_compiler_paths_start_from_the_current_directory() {
    let dir = project(&[("a.fe", HELLO)]);
    wrapper_cc(&dir);
    for cc in ["--cc=./tools/mycc", "--cc=tools/mycc"] {
        let out = ferro(&dir, &["build", "a.fe", cc]);
        assert_eq!(out.status.code(), Some(0), "{cc}: {}", stderr(&out));
    }
    // A relative `PATH` entry is relative to the current directory too.
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(PathBuf::from("tools")).chain(std::env::split_paths(&path));
    let out = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["build", "a.fe", "--cc=mycc"])
        .current_dir(&dir)
        .env("PATH", std::env::join_paths(dirs).unwrap())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn read_only_output_directory_is_an_error_not_an_ice() {
    use std::os::unix::fs::PermissionsExt;
    let dir = project(&[("a.fe", HELLO)]);
    let ro = dir.join("ro");
    std::fs::create_dir(&ro).unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root can write anywhere.
    if std::fs::write(ro.join("probe"), "").is_ok() {
        eprintln!("skipping read_only_output_directory_is_an_error_not_an_ice: running as root");
    } else {
        let out = ferro(&dir, &["build", "a.fe", "-o", "ro/a"]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(
            stderr(&out).starts_with("error: cannot write `ro/a`: Permission denied"),
            "{}",
            stderr(&out)
        );
    }
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn trailing_slash_output_is_an_error_not_an_ice() {
    let dir = project(&[("a.fe", HELLO)]);
    for o in ["a.fe/", "new/"] {
        let out = ferro(&dir, &["build", "a.fe", "-o", o]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(
            stderr(&out).starts_with(&format!("error: cannot write `{o}`: ")),
            "{}",
            stderr(&out)
        );
    }
    assert_eq!(std::fs::read_to_string(dir.join("a.fe")).unwrap(), HELLO);
    assert!(!dir.join("new").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn empty_output_path_is_a_usage_error() {
    let dir = project(&[("a.fe", HELLO)]);
    let tmp = dir.join("tmp");
    std::fs::create_dir(&tmp).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["build", "a.fe", "-o", ""])
        .current_dir(&dir)
        .env("TMPDIR", &tmp)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).starts_with("error: `-o` needs a path\n"),
        "{}",
        stderr(&out)
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn existing_output_is_replaced_even_if_read_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = project(&[("a.fe", HELLO), ("a", "old")]);
    std::fs::set_permissions(dir.join("a"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let out = ferro(&dir, &["build", "a.fe"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_ne!(std::fs::read(dir.join("a")).unwrap(), b"old");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The linker can replace a read-only file only if the directory allows it.
#[cfg(unix)]
#[test]
fn read_only_output_in_a_read_only_directory_is_an_error() {
    use std::os::unix::fs::PermissionsExt;
    let dir = project(&[("a.fe", HELLO)]);
    let ro = dir.join("ro");
    std::fs::create_dir(&ro).unwrap();
    std::fs::write(ro.join("a"), "old").unwrap();
    std::fs::set_permissions(ro.join("a"), std::fs::Permissions::from_mode(0o555)).unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root can write anywhere.
    if std::fs::write(ro.join("probe"), "").is_ok() {
        eprintln!(
            "skipping read_only_output_in_a_read_only_directory_is_an_error: running as root"
        );
    } else {
        let out = ferro(&dir, &["build", "a.fe", "-o", "ro/a"]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(
            stderr(&out).starts_with("error: cannot write `ro/a`: Permission denied"),
            "{}",
            stderr(&out)
        );
        assert_eq!(std::fs::read_to_string(ro.join("a")).unwrap(), "old");
    }
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
