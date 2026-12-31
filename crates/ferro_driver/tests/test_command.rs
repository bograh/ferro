//! `ferro test`: which functions are tests, what it prints and its exit
//! status, tests that crash or print a lot, and interrupting it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A fresh directory called `app`, holding `files` as (name, contents).
fn app(files: &[(&str, &str)]) -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-test-command")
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

/// `ferro test` with `args`, to run in `dir`.
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ferro"));
    cmd.arg("test")
        .args(args)
        .current_dir(dir)
        .env_remove("NO_COLOR");
    cmd
}

fn ferro_test(dir: &Path, args: &[&str]) -> Output {
    command(dir, args).output().unwrap()
}

/// Asserts the exit status and the whole of both outputs.
#[track_caller]
fn expect(out: &Output, status: i32, wanted_stdout: &str, wanted_stderr: &str) {
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    let got = (out.status.code(), text(&out.stdout), text(&out.stderr));
    let wanted = (Some(status), wanted_stdout.into(), wanted_stderr.into());
    assert_eq!(got, wanted);
}

const COUNTER: &str = "\
type Counter struct { n: int }
impl Counter {
    fn new() -> Counter { Counter { n: 0 } }
    fn add(&mut self, by: int) { self.n += by }
}
fn largest[T: Ord + Copy](a: T, b: T) -> T { if a < b { b } else { a } }
// Not a test, because of its file.
fn test_value(n: int) -> int { n }
";

#[test]
fn passing_tests() {
    let app = app(&[
        ("counter.fe", COUNTER),
        // It isn't run, and must not hide the tests.
        ("main.fe", "fn main() { panic(\"main\") }\n"),
        (
            "counter_test.fe",
            // Nothing calls the tests, yet `largest[char]` and the drops of
            // `Loud` are compiled.
            "\
type Loud struct { name: String }
impl Drop for Loud { fn drop(&mut self) { println(\"drop {}\", self.name) } }
impl Loud { fn test_method(&self, n: int) -> int { n } }
fn helper() -> Counter { Counter.new() }
fn test_add() -> () {
    var c = helper()
    c.add(2)
    println(\"nobody sees this\")
    assert_eq(c.n, 2)
}
fn test_generic() {
    let loud = Loud { name: \"x\" }
    assert_eq(largest('a', 'b'), 'b')
    assert_eq(loud.test_method(test_value(3)), 3)
}
",
        ),
        // Standard input is empty, and files are found from the package.
        (
            "files_test.fe",
            "\
fn test_input() { assert_eq(read_line(), None) }
fn test_file() { assert_eq(read_file(&\"notes.txt\"), Ok(\"hi\")) }
",
        ),
        ("notes.txt", "hi"),
    ]);
    let parent = app.parent().unwrap();
    expect(&ferro_test(&app, &[]), 0, "ok    app   4 tests\n", "");
    expect(
        &ferro_test(parent, &["app"]),
        0,
        "ok    app   4 tests\n",
        "",
    );
    let out = ferro_test(&app, &["--release", "--jobs", "1", "--filter", "_add"]);
    expect(&out, 0, "ok    app   1 test\n", "");
    let out = ferro_test(&app, &["--color=always"]);
    expect(&out, 0, "\x1b[1;32mok\x1b[0m    app   4 tests\n", "");
    // It leaves nothing in the package.
    assert_eq!(std::fs::read_dir(&app).unwrap().count(), 5);
    remove(&app);
}

/// The failures come in the order of the source, however long each test
/// takes, and with everything the test wrote.
#[test]
fn failing_tests() {
    let app = app(&[
        (
            "a.fe",
            "fn deep(n: int) -> int { if n < 0 { 0 } else { 1 + deep(n + 1) } }\n",
        ),
        ("z_test.fe", "fn test_first_of_z() { panic(\"z\") }\n"),
        (
            "b_test.fe",
            "\
fn test_slow() {
    var n: u32 = 0
    while n < 30_000_000 { n += 1 }
    println(\"out {}\", n)
    eprintln(\"err\")
    print(\"half a line, \")
    assert_eq(n, 1)
}
fn test_fine() { println(\"quiet\") }
fn test_crash() {
    println(\"before\")
    println(\"{}\", deep(1))
}
fn unlucky() -> Result[(), String] { Err(\"no luck\") }
fn test_error() { unlucky().unwrap() }
",
        ),
    ]);
    let wanted = "\
FAIL  app   4 of 5 tests failed

--- test_slow
out 30000000
err
half a line, panic at b_test.fe:7:5: assertion failed: `a == b`
  a: 30000000
  b: 1

--- test_crash
before
the test was killed by signal 11 (SIGSEGV)

--- test_error
panic at b_test.fe:15:29: called `unwrap()` on an `Err` value: \"no luck\"

--- test_first_of_z
panic at z_test.fe:1:24: z
";
    expect(&ferro_test(&app, &[]), 1, wanted, "");
    expect(&ferro_test(&app, &["--jobs", "2"]), 1, wanted, "");
    let out = ferro_test(&app, &["--filter", "z", "--color=always"]);
    let wanted = "\
\x1b[1;31mFAIL\x1b[0m  app   1 of 1 tests failed

\x1b[1m--- test_first_of_z\x1b[0m
panic at z_test.fe:1:24: z
";
    expect(&out, 1, wanted, "");
    remove(&app);
}

/// More output than a pipe holds, on both streams, from many tests at once.
/// It is printed byte for byte.
#[test]
fn a_lot_of_output_and_odd_bytes() {
    let mut tests = String::new();
    for i in 0..12 {
        tests += &format!("fn test_{i}() {{ flood({i}) }}\n");
    }
    let odd = b"\x1b[0m\r \xef\xbf\xbd \x07 \xe2\x82\xac";
    let app = app(&[
        (
            "flood.fe",
            "\
fn flood(i: int) {
    let odd = read_file(&\"odd\").unwrap()
    println(\"{}\", odd)
    for n in 0..20000 {
        println(\"out {} {}\", i, n)
        eprintln(\"err {} {}\", i, n)
    }
    if i % 2 == 0 { panic(\"{}\", odd) }
}
",
        ),
        ("flood_test.fe", &tests),
    ]);
    std::fs::write(app.join("odd"), odd).unwrap();
    let out = ferro_test(&app, &["--jobs", "12"]);
    let mut wanted = b"FAIL  app   6 of 12 tests failed\n".to_vec();
    for i in (0..12).step_by(2) {
        wanted.extend(format!("\n--- test_{i}\n").bytes());
        wanted.extend(odd);
        wanted.push(b'\n');
        for n in 0..20000 {
            wanted.extend(format!("out {i} {n}\nerr {i} {n}\n").bytes());
        }
        wanted.extend(b"panic at flood.fe:8:21: ");
        wanted.extend(odd);
        wanted.push(b'\n');
    }
    assert_eq!(out.status.code(), Some(1));
    // Not `assert_eq`, which would print megabytes.
    assert!(out.stdout == wanted, "the output differs");
    assert!(out.stderr.is_empty());
    remove(&app);
}

#[test]
fn a_package_that_does_not_compile() {
    let app = app(&[
        ("a.fe", "fn one() -> int { 1 }\n"),
        ("a_test.fe", "fn test_one() { assert_eq(one(), \"1\") }\n"),
    ]);
    let wanted = "\
error[E0202]: mismatched types
 --> a_test.fe:1:34
  |
1 | fn test_one() { assert_eq(one(), \"1\") }
  |                                  ^^^ expected `i64`, found `String`

error: could not compile `app` due to 1 previous error(s)
";
    let out = ferro_test(&app, &[]);
    expect(&out, 1, "FAIL  app   doesn't compile\n", wanted);
    // Even if the filter leaves out every test.
    let out = ferro_test(&app, &["--filter", "two"]);
    expect(&out, 1, "FAIL  app   doesn't compile\n", wanted);
    // The other commands don't look at the tests.
    let out = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["check"])
        .current_dir(&app)
        .output()
        .unwrap();
    expect(&out, 0, "", "");
    remove(&app);
}

#[test]
fn warnings_and_a_bad_compiler() {
    let app = app(&[(
        "a_test.fe",
        "fn test_a() { match 1 { _ => {}, 2 => {} } }\n",
    )]);
    let out = ferro_test(&app, &[]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"ok    app   1 test\n");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.starts_with("warning[W0402]"), "{err}");
    assert!(
        err.ends_with("\nwarning: `app` generated 1 warning(s)\n"),
        "{err}"
    );
    let out = ferro_test(&app, &["--cc=./missing"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"FAIL  app   doesn't compile\n");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("error: could not run the C compiler `./missing`"),
        "{err}"
    );
    remove(&app);
}

#[test]
fn no_tests() {
    let app = app(&[("a.fe", "fn test_a() {}\n")]);
    let wanted = "\
ok    app   no tests

no tests: a test is a function `test_...` in a file `..._test.fe`
";
    expect(&ferro_test(&app, &[]), 0, wanted, "");
    // A package of nothing but tests.
    std::fs::rename(app.join("a.fe"), app.join("a_test.fe")).unwrap();
    expect(&ferro_test(&app, &[]), 0, "ok    app   1 test\n", "");
    let wanted = "\
ok    app   no tests

no test has `b` in its name
";
    let out = ferro_test(&app, &["--filter", "b"]);
    expect(&out, 0, wanted, "");
    std::fs::remove_file(app.join("a_test.fe")).unwrap();
    let wanted = "error: no `.fe` files in `.`\n";
    expect(&ferro_test(&app, &[]), 1, "", wanted);
    remove(&app);
}

#[test]
fn options() {
    let app = app(&[("a_test.fe", "fn test_a() {}\n")]);
    for (args, message) in [
        (
            &["--emit=c"][..],
            "`--emit=c` only applies to `run` and `build`",
        ),
        (&["-o", "x"], "`-o` only applies to `build`"),
        (&["--jobs", "0"], "`--jobs` needs a number, 1 or more"),
        (&["--jobs", "x"], "`--jobs` needs a number, 1 or more"),
        (&["--jobs"], "`--jobs` needs a number, 1 or more"),
        (&["--filter"], "`--filter` needs a text"),
        (
            &["--timeout=0"],
            "`--timeout` needs a number of seconds, 1 or more",
        ),
        (
            &["--timeout=x"],
            "`--timeout` needs a number of seconds, 1 or more",
        ),
        (
            &["--timeout", "5"],
            "`--timeout` needs a number of seconds, 1 or more",
        ),
        (&["--sanitize"], "unknown option `--sanitize`"),
        (
            &["a_test.fe"],
            "`a_test.fe` is a file (`test` takes the directory of a package)",
        ),
    ] {
        let out = ferro_test(&app, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        let start = format!("error: {message}\n\nusage: ");
        assert!(err.starts_with(&start), "{err}");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["check", "--jobs", "1"])
        .current_dir(&app)
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.starts_with("error: `--jobs` only applies to `test`\n"),
        "{err}"
    );
    let out = ferro_test(&app, &["--timings"]);
    let err = String::from_utf8(out.stderr).unwrap();
    for stage in [" codegen ", " cc ", " tests "] {
        assert_eq!(err.matches(stage).count(), 1, "{err}");
    }
    remove(&app);
}

/// A test that runs for longer than the limit is killed, and fails with what
/// it wrote. The others still run.
#[test]
fn a_test_that_runs_too_long() {
    use std::time::{Duration, Instant};

    let app = app(&[(
        "a_test.fe",
        "\
fn spin() { loop {} }
fn test_endless() {
    println(\"started\")
    spin()
}
fn test_quick() {}
fn test_fails() { panic(\"no\") }
",
    )]);
    let start = Instant::now();
    let out = ferro_test(&app, &["--timeout=1"]);
    let wanted = "\
FAIL  app   2 of 3 tests failed

--- test_endless
started
the test timed out after 1 s

--- test_fails
panic at a_test.fe:7:19: no
";
    expect(&out, 1, wanted, "");
    assert!(start.elapsed() < Duration::from_secs(30));
    let out = ferro_test(&app, &["--timeout=1", "--filter", "quick"]);
    expect(&out, 0, "ok    app   1 test\n", "");
    let out = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["run", "--timeout=1"])
        .current_dir(&app)
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.starts_with("error: `--timeout` only applies to `test`\n"),
        "{err}"
    );
    remove(&app);
}

/// C compilers that aren't: what they write instead of an executable ends
/// in ways that no Ferro program does.
#[cfg(unix)]
#[test]
fn a_test_that_ends_without_a_panic() {
    let app = app(&[("a_test.fe", "fn test_a() {}\n")]);
    for (script, output) in [
        (
            "#!/bin/sh\necho one; echo two >&2; exit 3\n",
            "one\ntwo\nthe test exited with status 3\n",
        ),
        (
            "#!/bin/sh\nkill -9 $$\n",
            "the test was killed by signal 9 (SIGKILL)\n",
        ),
        (
            "#!/missing\n",
            "cannot run the test: No such file or directory (os error 2)\n",
        ),
    ] {
        std::fs::write(app.join("exe"), script).unwrap();
        let cc = format!(
            "#!/bin/sh\nwhile [ $1 != -o ]; do shift; done\ncp '{}' $2; chmod +x $2\n",
            app.join("exe").display()
        );
        std::fs::write(app.join("cc"), cc).unwrap();
        make_executable(&app.join("cc"));
        let out = ferro_test(&app, &["--cc=./cc"]);
        let wanted = format!("FAIL  app   1 of 1 tests failed\n\n--- test_a\n{output}");
        expect(&out, 1, &wanted, "");
    }
    remove(&app);
}

#[cfg(unix)]
fn make_executable(file: &Path) {
    let chmod = Command::new("chmod").arg("+x").arg(file).status().unwrap();
    assert!(chmod.success());
}

/// The processes that run a file below `dir`, or that were started with it
/// as an argument.
#[cfg(target_os = "linux")]
fn processes(dir: &Path) -> Vec<String> {
    let dir = dir.to_str().unwrap();
    let entries = std::fs::read_dir("/proc").unwrap().flatten();
    let command_lines = entries.filter_map(|e| std::fs::read(e.path().join("cmdline")).ok());
    command_lines
        .map(|c| String::from_utf8_lossy(&c).into_owned())
        .filter(|c| c.contains(dir))
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn an_interrupt_leaves_nothing_behind() {
    use std::os::unix::process::ExitStatusExt;
    use std::time::{Duration, Instant};

    let app = app(&[(
        "a_test.fe",
        "fn spin() { loop {} }\nfn test_a() { spin() }\nfn test_b() { spin() }\n",
    )]);
    // A C compiler that starts another program, which takes forever.
    let cc = app.join("cc");
    std::fs::write(&cc, "#!/bin/sh\ntail -f \"$0\"\n").unwrap();
    make_executable(&cc);
    let temp = app.join("temp");
    std::fs::create_dir(&temp).unwrap();
    let endless_cc = format!("--cc={}", cc.display());

    for (args, running) in [(&[][..], "/tests"), (&[&*endless_cc], "tail")] {
        for (name, number) in [("INT", 2), ("TERM", 15)] {
            // A shell starts background jobs with SIGINT ignored. `ferro`
            // respects that, and would never end if these tests are one.
            let ferro = command(&app, args);
            let mut cmd = Command::new("env");
            cmd.arg("--default-signal=INT")
                .arg(ferro.get_program())
                .args(ferro.get_args())
                .current_dir(ferro.get_current_dir().unwrap())
                .env("TMPDIR", &temp);
            let mut ferro = cmd.spawn().unwrap();
            let start = Instant::now();
            while !processes(&app).iter().any(|p| p.contains(running)) {
                let waited = start.elapsed();
                assert!(waited < Duration::from_secs(60), "{running} never ran");
                std::thread::sleep(Duration::from_millis(10));
            }
            let kill = Command::new("kill")
                .args([&format!("-{name}"), &ferro.id().to_string()])
                .status()
                .unwrap();
            assert!(kill.success());
            assert_eq!(ferro.wait().unwrap().signal(), Some(number));
            // `tail` isn't a child of `ferro`, which can't wait for it to
            // be gone. One that wasn't killed never ends.
            let start = Instant::now();
            while !processes(&app).is_empty() && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(processes(&app), [""; 0], "{name} {args:?}");
            assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
        }
    }
    remove(&app);
}

/// The example module, from its root and with the path of a package.
#[test]
fn the_wordcount_example() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/wordcount");
    let root = "ok    wordcount           2 tests\nok    wordcount.hashmap   6 tests\n";
    expect(&ferro_test(&dir, &[]), 0, root, "");
    let package = "ok    wordcount.hashmap   6 tests\n";
    expect(&ferro_test(&dir, &["hashmap"]), 0, package, "");
}
