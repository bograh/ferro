//! Runs every program in `tests/run`, `examples` and `tests/fail` (repo
//! root).
//!
//! `tests/run/*.fe` and `examples/*.fe`: compiled and executed, by the same
//! rules. Expected stdout is given by a comment block at the end of the
//! file:
//!
//! ```text
//! // expect:
//! // line one
//! // line two
//! // expect-exit: 101      (optional, default 0)
//! // expect-stderr: panic at f.fe:3:9: boom   (optional, repeatable)
//! ```
//!
//! `// mode: release` builds the file in release mode (integer overflow wraps).
//! The sanitized pass builds it with sanitizers and release semantics too.
//!
//! Each `expect-stderr` text must appear as a full line of stderr, in order.
//!
//! `// stdin: text` gives the program a line of standard input; the lines
//! of all `stdin` annotations, in order, each end with a newline. Without
//! any, standard input is empty. `// stdin:` alone gives an empty line.
//! Like every annotation, the line is trimmed, so `text` can't end with
//! whitespace; input that needs exact bytes (`\r\n`, invalid UTF-8, no
//! final newline) is tested by `read_line_raw_bytes` below instead.
//!
//! A program runs in the repository root, so it can read files by paths
//! such as `tests/run/read_file.fe`.
//!
//! `tests/fail/*.fe`: must produce exactly the listed errors and warnings:
//! `// error: E0201 @ 3` means error code E0201 with its primary label on
//! line 3, and `// warning: W0402 @ 7` a warning on line 7. A column pins
//! the label's start too: `// error: E0301 @ 8:19` means line 8, column 19
//! (1-based, counting chars). A file with only warnings compiles.
//! Run programs must compile without warnings, and each example must have
//! an `// expect:` block.
//!
//! `bench_program_checks` and `bench_generic_program_checks` generate a
//! small version of the benchmark program with `bench/gen.py` and check,
//! build and run it; they are skipped when `python3` is not on `PATH`, like
//! `bench_script_paths`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferro_diag::SourceFile;
use ferro_driver::{BuildError, BuildOptions, Timings};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn fe_files(dir: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "fe"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .fe files in {dir}");
    files
}

/// The programs the run passes compile and execute: `tests/run` and the
/// examples.
fn run_files() -> Vec<PathBuf> {
    let mut files = fe_files("tests/run");
    files.extend(fe_files("examples"));
    assert_unique_stems(&files);
    files
}

/// The run passes name each executable and C file after its source's stem
/// and write them to one directory.
fn assert_unique_stems(files: &[PathBuf]) {
    let mut seen = std::collections::HashSet::new();
    for path in files {
        assert!(
            seen.insert(path.file_stem()),
            "two run programs share a file stem: {}",
            path.display()
        );
    }
}

/// Whether `src` has the line that starts an expected-output block.
fn has_expect_block(src: &str) -> bool {
    src.lines().any(|l| l.trim() == "// expect:")
}

#[test]
fn an_expect_block_needs_its_own_line() {
    assert!(has_expect_block("fn main() {}\n  // expect:  \n// hi\n"));
    assert!(!has_expect_block("// expect: hi\n"));
    assert!(!has_expect_block("// Ends with an `// expect:` block.\n"));
}

#[test]
#[should_panic(expected = "share a file stem")]
fn run_programs_must_not_share_a_stem() {
    assert_unique_stems(&["tests/run/a.fe".into(), "examples/a.fe".into()]);
}

fn load(path: &Path) -> SourceFile {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    SourceFile::new(name, std::fs::read_to_string(path).unwrap())
}

struct Expect {
    stdout: String,
    exit: i32,
    stderr: Vec<String>,
    release: bool,
    stdin: String,
}

fn parse_expect(src: &str) -> Expect {
    let mut stdout = String::new();
    let mut exit = 0;
    let mut stderr = vec![];
    let mut release = false;
    let mut stdin = String::new();
    let mut in_block = false;
    for line in src.lines() {
        let line = line.trim();
        if let Some(code) = line.strip_prefix("// expect-exit:") {
            exit = code.trim().parse().expect("bad expect-exit");
        } else if line == "// mode: release" {
            release = true;
        } else if let Some(text) = line.strip_prefix("// expect-stderr:") {
            stderr.push(text.trim().to_string());
        } else if let Some(text) = line.strip_prefix("// stdin:") {
            stdin.push_str(text.strip_prefix(' ').unwrap_or(text));
            stdin.push('\n');
        } else if line == "// expect:" {
            in_block = true;
        } else if in_block {
            match line.strip_prefix("//") {
                Some(rest) => {
                    stdout.push_str(rest.strip_prefix(' ').unwrap_or(rest));
                    stdout.push('\n');
                }
                None => in_block = false,
            }
        }
    }
    Expect {
        stdout,
        exit,
        stderr,
        release,
        stdin,
    }
}

/// A diagnostic, or an annotation that expects one: its code, and where
/// its primary label starts. An annotation without a column matches any
/// column on its line.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Reported {
    code: String,
    line: usize,
    col: Option<usize>,
}

impl std::fmt::Display for Reported {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} @ {}", self.code, self.line)?;
        match self.col {
            Some(col) => write!(f, ":{col}"),
            None => Ok(()),
        }
    }
}

fn list(reported: &[Reported]) -> String {
    let items: Vec<String> = reported.iter().map(|r| r.to_string()).collect();
    format!("[{}]", items.join(", "))
}

/// The `// error:` and `// warning:` annotations.
fn parse_errors(src: &str) -> Vec<Reported> {
    let mut errors: Vec<Reported> = src
        .lines()
        .filter_map(|l| {
            l.split_once("// error:")
                .or_else(|| l.split_once("// warning:"))
                .map(|(_, rest)| rest)
        })
        .map(|rest| {
            let (code, at) = rest.split_once('@').expect(
                "expected `// error: CODE @ LINE[:COL]` or `// warning: CODE @ LINE[:COL]`",
            );
            let (line, col) = match at.trim().split_once(':') {
                Some((line, col)) => (line, Some(col.parse().expect("bad column number"))),
                None => (at.trim(), None),
            };
            Reported {
                code: code.trim().to_string(),
                line: line.parse().expect("bad line number"),
                col,
            }
        })
        .collect();
    errors.sort();
    errors
}

/// Whether the diagnostics `got` (all with columns) are exactly the
/// `expected` annotations. Annotations with a column are matched first,
/// so one without a column can't take the diagnostic another one pins.
fn matches_annotations(expected: &[Reported], got: &[Reported]) -> bool {
    let mut left = got.to_vec();
    let (pinned, loose): (Vec<&Reported>, Vec<&Reported>) =
        expected.iter().partition(|e| e.col.is_some());
    for e in pinned.into_iter().chain(loose) {
        let hit = left.iter().position(|g| {
            g.code == e.code && g.line == e.line && (e.col.is_none() || g.col == e.col)
        });
        match hit {
            Some(i) => {
                left.remove(i);
            }
            None => return false,
        }
    }
    left.is_empty()
}

/// Builds and runs one run program; `Err` describes the failure.
fn run_one(path: &Path, out_dir: &Path, sanitize: bool, cc: &Option<String>) -> Result<(), String> {
    let file = load(path);
    let mut expect = parse_expect(&file.text);
    let example = path.parent().is_some_and(|d| d.ends_with("examples"));
    if example && !has_expect_block(&file.text) {
        return Err(format!(
            "{}: an example needs an `// expect:` block",
            file.name
        ));
    }
    let exe = out_dir.join(path.file_stem().unwrap());
    let opts = BuildOptions {
        sanitize,
        release: expect.release,
        cc: cc.clone(),
    };
    match ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
        Ok(w) if w.is_empty() => {}
        Ok(w) => {
            return Err(format!(
                "{}: unexpected warnings:\n{}",
                file.name,
                ferro_driver::render_diagnostics(&w, &file)
            ));
        }
        Err(BuildError::Compile(d)) => {
            return Err(format!(
                "{}: failed to compile:\n{}",
                file.name,
                ferro_driver::render_diagnostics(&d, &file)
            ));
        }
        Err(e) => return Err(format!("{}: build error: {e:?}", file.name)),
    }
    let mut child = Command::new(&exe)
        .current_dir(root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Written from another thread, so a program that prints a lot before
    // it reads can't block both sides. A program that exits without
    // reading all of it is fine.
    let mut input = child.stdin.take().unwrap();
    let text = std::mem::take(&mut expect.stdin);
    let writer = std::thread::spawn(move || {
        let _ = input.write_all(text.as_bytes());
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let code = output.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut lines = stderr.lines();
    let stderr_ok = expect
        .stderr
        .iter()
        .all(|want| lines.any(|l| l == want.as_str()));
    if stdout != expect.stdout || code != expect.exit || !stderr_ok {
        return Err(format!(
            "{}: expected exit {} and stdout:\n{}\nand stderr lines {:?}\ngot exit {code} and stdout:\n{stdout}\nstderr:\n{stderr}",
            file.name, expect.exit, expect.stdout, expect.stderr
        ));
    }
    Ok(())
}

/// Runs every `tests/run` program and example, several at a time.
fn run_all(sanitize: bool, cc: Option<String>) {
    let out_dir = ferro_driver::temp_dir("ferro-tests").unwrap();
    let files = run_files();
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failures = std::sync::Mutex::new(vec![]);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    // An internal compiler error panics; report it as this
                    // file's failure instead of stopping every worker.
                    let result =
                        std::panic::catch_unwind(|| run_one(path, &out_dir, sanitize, &cc))
                            .unwrap_or_else(|_| {
                                Err(format!("{}: the compiler panicked", path.display()))
                            });
                    if let Err(e) = result {
                        failures.lock().unwrap().push(e);
                    }
                }
            });
        }
    });
    let _ = std::fs::remove_dir_all(&out_dir);
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} run test(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// `read_line` on input that a `// stdin:` annotation can't express: a
/// `\r\n` line ending, bytes that aren't UTF-8, trailing whitespace and a
/// last line without a newline.
#[test]
fn read_line_raw_bytes() {
    let src = r#"fn main() {
    while let Some(line) = read_line() {
        println("{:?} {}", line, line.len())
    }
    println("{:?}", read_line())
}
"#;
    let file = SourceFile::new("raw_bytes.fe".to_string(), src.to_string());
    let dir = ferro_driver::temp_dir("ferro-raw").unwrap();
    let exe = dir.join("raw_bytes");
    let opts = BuildOptions {
        sanitize: true,
        release: false,
        cc: None,
    };
    if let Err(e) = ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
        panic!("raw_bytes.fe failed to build: {e:?}");
    }
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"1\r\n\xff x\n\r\n  \t\n4").unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "",
        "unexpected stderr"
    );
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "\"1\" 1\n\"\u{fffd} x\" 5\n\"\" 0\n\"  \\t\" 3\n\"4\" 1\nNone\n"
    );
}

#[test]
fn run_tests() {
    run_all(false, None);
}

#[test]
fn run_tests_sanitized() {
    run_all(true, None);
}

/// Whether an executable called `name` is in a directory on `PATH`.
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

#[test]
fn run_tests_tcc() {
    if !on_path("tcc") {
        eprintln!("skipping run_tests_tcc: `tcc` is not on PATH");
        return;
    }
    run_all(false, Some("tcc".into()));
}

/// The generated C for every run program and example, and the runtime, must be
/// ISO C11: checked with `-pedantic-errors` (gcc and clang only).
#[test]
fn generated_c_is_iso_c11() {
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    if cc.contains("tcc") {
        eprintln!("skipping generated_c_is_iso_c11: `{cc}` has no -pedantic-errors");
        return;
    }
    let dir = ferro_driver::temp_dir("ferro-iso").unwrap();
    std::fs::write(dir.join(ferro_runtime::HEADER_NAME), ferro_runtime::HEADER).unwrap();
    std::fs::write(dir.join(ferro_runtime::SOURCE_NAME), ferro_runtime::SOURCE).unwrap();
    let mut failures = vec![];
    let mut sources = vec![dir.join(ferro_runtime::SOURCE_NAME)];
    for path in run_files() {
        let file = load(&path);
        let c = match ferro_driver::compile_to_c(&file, false, &mut Timings::default()) {
            Ok(compiled) => compiled.c,
            Err(_) => continue, // reported by run_tests
        };
        let c_path = dir.join(format!("{}.c", path.file_stem().unwrap().to_string_lossy()));
        std::fs::write(&c_path, c).unwrap();
        sources.push(c_path);
    }
    for c_path in &sources {
        let output = Command::new(&cc)
            .args(["-std=c11", "-pedantic-errors", "-fsyntax-only", "-I"])
            .arg(&dir)
            .arg(c_path)
            .output()
            .unwrap();
        if !output.status.success() {
            failures.push(format!(
                "{}:\n{}",
                c_path.display(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        failures.is_empty(),
        "{} file(s) are not ISO C11:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn fail_tests() {
    let mut failures = vec![];
    for path in fe_files("tests/fail") {
        let file = load(&path);
        let expected = parse_errors(&file.text);
        assert!(
            !expected.is_empty(),
            "{}: no `// error:` or `// warning:` annotations",
            file.name
        );
        // An internal compiler error panics; report it as this file's
        // failure instead of hiding the results for the other files.
        let checked = std::panic::catch_unwind(|| {
            match ferro_driver::check(&file, &mut Timings::default()) {
                Ok(fe) => fe.warnings,
                Err(d) => d,
            }
        });
        let Ok(diags) = checked else {
            failures.push(format!("{}: the compiler panicked", file.name));
            continue;
        };
        let mut got: Vec<Reported> = diags
            .iter()
            .map(|d| {
                let (line, col) = d.primary_span().map_or((0, 0), |s| file.line_col(s.lo));
                Reported {
                    code: d.code.to_string(),
                    line,
                    col: Some(col),
                }
            })
            .collect();
        got.sort();
        if !matches_annotations(&expected, &got) {
            failures.push(format!(
                "{}: expected {}, got {}\n{}",
                file.name,
                list(&expected),
                list(&got),
                ferro_driver::render_diagnostics(&diags, &file)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} fail test(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// The benchmark generator's program, at 3000 lines.
#[test]
fn bench_program_checks() {
    if !on_path("python3") {
        eprintln!("skipping bench_program_checks: `python3` is not on PATH");
        return;
    }
    check_bench_program(&[]);
}

/// The same with modules of generic code.
#[test]
fn bench_generic_program_checks() {
    if !on_path("python3") {
        eprintln!("skipping bench_generic_program_checks: `python3` is not on PATH");
        return;
    }
    check_bench_program(&["--generics"]);
}

/// The program that `bench/gen.py` writes when given `flags` must check with
/// no errors or warnings, build, and run to exit 0.
fn check_bench_program(flags: &[&str]) {
    let dir = ferro_driver::temp_dir("ferro-bench").unwrap();
    let path = dir.join("bench.fe");
    let status = Command::new("python3")
        .arg(root().join("bench/gen.py"))
        .args(flags)
        .args(["--lines", "3000", "-o"])
        .arg(&path)
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "bench/gen.py failed");
    let file = load(&path);
    match ferro_driver::check(&file, &mut Timings::default()) {
        Ok(fe) => assert!(
            fe.warnings.is_empty(),
            "unexpected warnings:\n{}",
            ferro_driver::render_diagnostics(&fe.warnings, &file)
        ),
        Err(d) => panic!(
            "failed to check:\n{}",
            ferro_driver::render_diagnostics(&d, &file)
        ),
    }
    let exe = dir.join("bench");
    let opts = BuildOptions {
        sanitize: false,
        release: false,
        cc: None,
    };
    if let Err(e) = ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
        panic!("bench.fe failed to build: {e:?}");
    }
    let output = Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.starts_with("checksum "),
        "bench.fe: exit {:?}, stdout:\n{stdout}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `bench/run.py` times the binary that `cargo` built, and doesn't call the
/// tree dirty because of its own results file.
#[test]
fn bench_script_paths() {
    if !on_path("python3") || !on_path("git") {
        eprintln!("skipping bench_script_paths: `python3` or `git` is not on PATH");
        return;
    }
    let dir = ferro_driver::temp_dir("ferro-bench-script").unwrap();
    std::fs::create_dir(dir.join("bench")).unwrap();
    std::fs::write(dir.join("bench/results.csv"), "date\n").unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&dir)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "results"]);
    std::fs::write(dir.join("bench/results.csv"), "date\nrow\n").unwrap();
    let script = r#"
import pathlib, sys
sys.path.insert(0, sys.argv[1])
import run
print(run.FERRO)
run.ROOT = pathlib.Path(sys.argv[2])
print("+dirty" in run.commit())
(run.ROOT / "new").write_text("")
print("+dirty" in run.commit())
"#;
    let output = Command::new("python3")
        .args(["-B", "-c", script])
        .arg(root().join("bench"))
        .arg(&dir)
        .env("CARGO_TARGET_DIR", "/elsewhere")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "/elsewhere/release/ferro\nFalse\nTrue\n",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
