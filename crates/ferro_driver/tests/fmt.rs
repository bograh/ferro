//! Runs `ferro fmt`: which files it finds, what it writes and prints, and
//! that it never damages a file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const UGLY: &str = "fn main(){\nprintln( \"hi\" ) // say it\n}";
const NICE: &str = "fn main() {\n    println(\"hi\")  // say it\n}\n";
const BROKEN: &str = "fn main( {\n}\n";

/// A fresh directory holding `files`, as (path, contents).
fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-fmt").unwrap();
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// Runs `ferro fmt` with `args` in `dir`; `input` is its standard input.
fn fmt(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .arg("fmt")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may end without reading it.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

/// Checks the exit status and what was printed; `stderr` must start with
/// the text given.
#[track_caller]
fn expect(out: &Output, status: i32, stdout: &str, stderr: &str) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(status), "{err}");
    assert_eq!(text(&out.stdout), stdout);
    assert!(err.starts_with(stderr), "{err}");
    assert_eq!(err.is_empty(), stderr.is_empty(), "{err}");
}

#[track_caller]
fn expect_file(dir: &Path, name: &str, text: &str) {
    assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), text);
}

/// Nothing is left behind: `dir` has only these entries.
#[track_caller]
fn expect_entries(dir: &Path, names: &[&str]) {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    found.sort();
    assert_eq!(found, names);
}

#[test]
fn formats_the_current_directory_and_below() {
    let dir = project(&[
        ("a.fe", UGLY),
        ("lib/b.fe", UGLY),
        ("lib/deep/c.fe", UGLY),
        ("lib/notes.txt", UGLY),
        (".hidden/d.fe", UGLY),
        ("_old/e.fe", UGLY),
        (".#f.fe", UGLY),
        ("nice.fe", NICE),
    ]);
    let out = fmt(&dir, &["--check"], "");
    expect(&out, 1, "a.fe\nlib/b.fe\nlib/deep/c.fe\n", "");
    expect_file(&dir, "a.fe", UGLY);

    expect(&fmt(&dir, &[], ""), 0, "", "");
    for name in ["a.fe", "lib/b.fe", "lib/deep/c.fe", "nice.fe"] {
        expect_file(&dir, name, NICE);
    }
    for name in ["lib/notes.txt", ".hidden/d.fe", "_old/e.fe", ".#f.fe"] {
        expect_file(&dir, name, UGLY);
    }
    expect(&fmt(&dir, &["--check"], ""), 0, "", "");
    expect_entries(&dir.join("lib"), &["b.fe", "deep", "notes.txt"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn formats_the_files_and_directories_given() {
    let dir = project(&[
        ("a.fe", UGLY),
        ("b.fe", UGLY),
        ("_lib/c.fe", UGLY),
        ("other/d.fe", UGLY),
    ]);
    // Each file is listed once. A directory that is named isn't skipped.
    let args = ["--check", "a.fe", "_lib", "./a.fe", "_lib/c.fe"];
    expect(&fmt(&dir, &args, ""), 1, "a.fe\n_lib/c.fe\n", "");
    expect(&fmt(&dir, &["a.fe", "_lib"], ""), 0, "", "");
    expect_file(&dir, "a.fe", NICE);
    expect_file(&dir, "_lib/c.fe", NICE);
    expect_file(&dir, "b.fe", UGLY);
    expect_file(&dir, "other/d.fe", UGLY);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_error_in_one_file_does_not_stop_the_others() {
    let dir = project(&[("a.fe", BROKEN), ("b.fe", UGLY)]);
    std::fs::write(dir.join("c.fe"), b"// \xff\n").unwrap();
    let out = fmt(&dir, &["a.fe", "missing.fe", "c.fe", "b.fe"], "");
    let start = "error[E0101]: expected a parameter name, found `{`\n --> a.fe:1:10\n";
    expect(&out, 1, "", start);
    let err = String::from_utf8_lossy(&out.stderr);
    for line in [
        "error: could not format `a.fe` due to 1 previous error(s)",
        "error: cannot read `missing.fe`: ",
        "error: cannot read `c.fe`: ",
    ] {
        assert!(err.contains(line), "{err}");
    }
    expect_file(&dir, "a.fe", BROKEN);
    expect_file(&dir, "b.fe", NICE);

    // With `--check` too, and only `b.fe` is missing from the list.
    let out = fmt(&dir, &["--check", "a.fe", "b.fe"], "");
    expect(&out, 1, "", start);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_program_only_needs_the_right_syntax() {
    let dir = project(&[("a.fe", "fn f() { nothing( 1 ) }\n")]);
    expect(&fmt(&dir, &[], ""), 0, "", "");
    expect_file(&dir, "a.fe", "fn f() { nothing(1) }\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dash_formats_standard_input() {
    let dir = project(&[]);
    expect(&fmt(&dir, &["-"], UGLY), 0, NICE, "");
    expect(&fmt(&dir, &["-"], ""), 0, "", "");
    expect(&fmt(&dir, &["-", "--check"], UGLY), 1, "<stdin>\n", "");
    expect(&fmt(&dir, &["-", "--check"], NICE), 0, "", "");
    let start = "error[E0101]: expected a parameter name, found `{`\n --> <stdin>:1:10\n";
    expect(&fmt(&dir, &["-"], BROKEN), 1, "", start);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mistakes_in_the_arguments_change_nothing() {
    let dir = project(&[("a.fe", UGLY), ("b.txt", UGLY)]);
    let cases: [(&[&str], &str); 5] = [
        (&["a.fe", "b.txt"], "error: `b.txt` is not a Ferro source"),
        (&["a.fe", "nowhere"], "error: `nowhere` is not a Ferro"),
        (&["a.fe", "--chek"], "error: unknown option `--chek`"),
        (&["a.fe", "-"], "error: `-` can't be used with other files"),
        (&["--color=red"], "error: unknown `--color` value `red`"),
    ];
    for (args, message) in cases {
        expect(&fmt(&dir, args, UGLY), 2, "", message);
    }
    expect_file(&dir, "a.fe", UGLY);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    #[test]
    fn keeps_permissions_and_leaves_formatted_files_alone() {
        let dir = project(&[("a.fe", UGLY), ("nice.fe", NICE)]);
        let set = |name: &str, mode| {
            let permissions = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(dir.join(name), permissions).unwrap();
        };
        set("a.fe", 0o750);
        let before = std::fs::metadata(dir.join("nice.fe")).unwrap();
        expect(&fmt(&dir, &[], ""), 0, "", "");
        expect_file(&dir, "a.fe", NICE);
        let mode = std::fs::metadata(dir.join("a.fe")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o750);
        // It is still the same file, not a new one with the same text.
        let after = std::fs::metadata(dir.join("nice.fe")).unwrap();
        assert_eq!(before.ino(), after.ino());

        // Root may write any file.
        std::fs::write(dir.join("a.fe"), UGLY).unwrap();
        set("a.fe", 0o444);
        if OpenOptions::new()
            .write(true)
            .open(dir.join("a.fe"))
            .is_err()
        {
            let out = fmt(&dir, &[], "");
            expect(&out, 1, "", "error: cannot write `a.fe`: ");
            expect_file(&dir, "a.fe", UGLY);
        }
        expect_entries(&dir, &["a.fe", "nice.fe"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    use std::fs::OpenOptions;

    #[test]
    fn follows_links_to_files_but_not_to_directories() {
        let dir = project(&[("src/a.fe", UGLY), ("elsewhere/b.fe", UGLY)]);
        let src = dir.join("src");
        symlink("a.fe", src.join("link.fe")).unwrap();
        symlink("..", src.join("up")).unwrap();
        symlink("nothing.fe", src.join("lost.fe")).unwrap();
        let out = fmt(&src, &[], "");
        expect(&out, 1, "", "error: cannot read `lost.fe`: ");
        expect_file(&src, "a.fe", NICE);
        let link = std::fs::symlink_metadata(src.join("link.fe")).unwrap();
        assert!(link.file_type().is_symlink());
        expect_file(&dir, "elsewhere/b.fe", UGLY);

        // A link on its own.
        std::fs::remove_file(src.join("lost.fe")).unwrap();
        std::fs::write(src.join("a.fe"), UGLY).unwrap();
        expect(&fmt(&src, &["link.fe"], ""), 0, "", "");
        expect_file(&src, "a.fe", NICE);
        expect_entries(&src, &["a.fe", "link.fe", "up"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
