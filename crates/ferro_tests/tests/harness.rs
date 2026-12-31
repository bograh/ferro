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
//! `// sanitize: thread` adds the program to the ThreadSanitizer pass, which
//! builds it with clang and `-fsanitize=thread` and runs it by the same
//! rules. TSan can't be combined with ASan, so it is a pass of its own, and
//! only for the programs that say so: a few that use `Rc` counts,
//! printing, `read_line` and `std.mem.drop`, which threads would share.
//!
//! Each `expect-stderr` text must appear as a full line of stderr, in order.
//!
//! `// args: a b c` gives the program arguments, split at whitespace.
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
//! A directory in one of these places is one test too: a program of all the
//! `.fe` files in it, as `ferro run` and `ferro check` see it. The
//! annotations of a run program can stand in any of its files. An `error` or
//! `warning` annotation is about the file it stands in. With a `ferro.mod`,
//! the packages below it that it imports are part of it. A directory in
//! `tests/fail` with `_test.fe` files is a package under `ferro test`, which
//! includes them.
//!
//! A program that runs for more than 60 seconds is killed and fails, and
//! only the first 16 MiB of its stdout and stderr are kept.
//!
//! `bench_program_checks` and `bench_generic_program_checks` generate a
//! small version of the benchmark program with `bench/gen.py` and check,
//! build and run it; they are skipped when `python3` is not on `PATH`, like
//! `bench_script_paths`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferro_diag::SourceFile;
use ferro_driver::{BuildError, BuildOptions, Program, Sanitize, Timings};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The programs in `dir`: the `.fe` files, and the directories.
fn programs(dir: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir() || p.extension().is_some_and(|e| e == "fe"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no .fe files in {dir}");
    paths
}

/// The programs the run passes compile and execute: `tests/run` and the
/// examples.
fn run_files() -> Vec<PathBuf> {
    let mut files = programs("tests/run");
    files.extend(programs("examples"));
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

/// How long a test program may run before it is killed and fails.
const RUN_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);
/// How much of a test program's stdout or stderr is kept. The rest is read
/// and dropped, so a program that prints without end can't use up memory.
const OUTPUT_LIMIT: usize = 16 << 20;

/// Waits for `child` and collects its output, as `wait_with_output` does,
/// but kills it after `RUN_LIMIT`. `Err` says that it was killed.
fn finish(mut child: std::process::Child) -> Result<std::process::Output, String> {
    fn keep(mut from: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut buf = [0u8; 8192];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                let room = OUTPUT_LIMIT.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
            kept
        })
    }
    let stdout = keep(child.stdout.take().unwrap());
    let stderr = keep(child.stderr.take().unwrap());
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > RUN_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            let out = stdout.join().unwrap();
            let tail = String::from_utf8_lossy(&out[out.len().saturating_sub(500)..]).into_owned();
            return Err(format!(
                "killed after {} s; the end of its stdout:\n{tail}",
                RUN_LIMIT.as_secs()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    Ok(std::process::Output {
        status,
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    })
}

fn load(path: &Path) -> Program {
    Program::load(path).unwrap_or_else(|e| panic!("{e}"))
}

/// The program in `path` for a fail test, with its tests if there are any.
fn load_with_tests(path: &Path) -> Program {
    let is_test = |e: std::fs::DirEntry| e.file_name().to_string_lossy().ends_with("_test.fe");
    let mut files = std::fs::read_dir(path).into_iter().flatten().flatten();
    if !files.any(is_test) {
        return load(path);
    }
    Program::load_tests(path).unwrap_or_else(|e| panic!("{e}"))
}

/// The text of all files of `program`. The empty line between two
/// files ends an `// expect:` block.
fn all_text(program: &Program) -> String {
    let files = program.sources.files().iter();
    let texts: Vec<&str> = files.map(|f| f.text.as_str()).collect();
    texts.join("\n\n")
}

struct Expect {
    stdout: String,
    exit: i32,
    stderr: Vec<String>,
    release: bool,
    stdin: String,
    /// Whether the ThreadSanitizer pass runs it.
    thread: bool,
    /// The program's arguments.
    args: Vec<String>,
}

fn parse_expect(src: &str) -> Expect {
    let mut stdout = String::new();
    let mut exit = 0;
    let mut stderr = vec![];
    let mut release = false;
    let mut thread = false;
    let mut stdin = String::new();
    let mut args = vec![];
    let mut in_block = false;
    for line in src.lines() {
        let line = line.trim();
        if let Some(code) = line.strip_prefix("// expect-exit:") {
            exit = code.trim().parse().expect("bad expect-exit");
        } else if line == "// mode: release" {
            release = true;
        } else if line == "// sanitize: thread" {
            thread = true;
        } else if let Some(text) = line.strip_prefix("// expect-stderr:") {
            // The second line of a message can start with spaces.
            stderr.push(text.strip_prefix(' ').unwrap_or(text).to_string());
        } else if let Some(text) = line.strip_prefix("// args:") {
            args.extend(text.split_whitespace().map(String::from));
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
        thread,
        args,
    }
}

/// A diagnostic, or an annotation that expects one: its code, and where
/// its primary label starts (line 0 of the first file if it has none). An
/// annotation without a column matches any column on its line.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Reported {
    code: String,
    file: String,
    line: usize,
    col: Option<usize>,
}

impl std::fmt::Display for Reported {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} @ {}:{}", self.code, self.file, self.line)?;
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

/// The `// error:` and `// warning:` annotations of `file`.
fn parse_errors(file: &SourceFile) -> Vec<Reported> {
    let errors = file
        .text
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
                file: file.name.clone(),
                line: line.parse().expect("bad line number"),
                col,
            }
        });
    errors.collect()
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
            let at = (&g.code, &g.file, g.line) == (&e.code, &e.file, e.line);
            at && (e.col.is_none() || g.col == e.col)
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

/// Builds and runs one run program; `Err` describes the failure. The
/// ThreadSanitizer pass skips a program without `// sanitize: thread`.
fn run_one(
    path: &Path,
    out_dir: &Path,
    sanitize: Sanitize,
    cc: &Option<String>,
) -> Result<(), String> {
    let program = load(path);
    let text = all_text(&program);
    let mut expect = parse_expect(&text);
    let example = path.parent().is_some_and(|d| d.ends_with("examples"));
    if example && !has_expect_block(&text) {
        return Err(format!(
            "{}: an example needs an `// expect:` block",
            program.name
        ));
    }
    if sanitize == Sanitize::Thread && !expect.thread {
        return Ok(());
    }
    let exe = out_dir.join(path.file_stem().unwrap());
    let opts = BuildOptions {
        sanitize,
        release: expect.release,
        cc: cc.clone(),
    };
    match ferro_driver::build_executable(&program, &exe, &opts, &mut Timings::default()) {
        Ok(w) if w.is_empty() => {}
        Ok(w) => {
            return Err(format!(
                "{}: unexpected warnings:\n{}",
                program.name,
                ferro_driver::render_diagnostics(&w, &program.sources)
            ));
        }
        Err(BuildError::Compile(d)) => {
            return Err(format!(
                "{}: failed to compile:\n{}",
                program.name,
                ferro_driver::render_diagnostics(&d, &program.sources)
            ));
        }
        Err(e) => return Err(format!("{}: build error: {e:?}", program.name)),
    }
    let mut child = Command::new(&exe)
        .args(&expect.args)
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
    let output = finish(child).map_err(|e| format!("{}: {e}", program.name))?;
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
            program.name, expect.exit, expect.stdout, expect.stderr
        ));
    }
    Ok(())
}

/// Runs every `tests/run` program and example, several at a time.
fn run_all(sanitize: Sanitize, cc: Option<String>) {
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
    let program = Program::from(SourceFile::new("raw_bytes.fe", src));
    let dir = ferro_driver::temp_dir("ferro-raw").unwrap();
    let exe = dir.join("raw_bytes");
    let opts = BuildOptions {
        sanitize: Sanitize::Address,
        release: false,
        cc: None,
    };
    if let Err(e) = ferro_driver::build_executable(&program, &exe, &opts, &mut Timings::default()) {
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
    let output = finish(child).unwrap();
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

/// Builds `src` as `name` with `sanitize` and runs it `runs` times with
/// empty input, on one goroutine thread and then two in turn, as on a CI
/// runner with two cores.
fn build_and_run(
    name: &str,
    src: &str,
    sanitize: Sanitize,
    runs: usize,
) -> Vec<std::process::Output> {
    let program = Program::from(SourceFile::new(format!("{name}.fe"), src));
    let dir = ferro_driver::temp_dir("ferro-go").unwrap();
    let exe = dir.join(name);
    let opts = BuildOptions {
        sanitize,
        release: false,
        cc: None,
    };
    if let Err(e) = ferro_driver::build_executable(&program, &exe, &opts, &mut Timings::default()) {
        panic!("{name}.fe failed to build: {e:?}");
    }
    let run = |i: usize| {
        let mut cmd = Command::new(&exe);
        cmd.env("FERRO_THREADS", (i % 2 + 1).to_string());
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        finish(cmd.spawn().unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let outputs = (0..runs).map(run).collect();
    let _ = std::fs::remove_dir_all(&dir);
    outputs
}

/// When `main` returns, the program ends while its goroutines print:
/// every line that came out is whole.
#[test]
fn main_returns_while_goroutines_print() {
    // A goroutine that never waits keeps its thread (spec 6.2), so each
    // waits a little now and then, which lets `main` run again on any
    // number of threads.
    let src = r#"fn talk(n: int) {
    var i = 0
    while true {
        println("goroutine {} says {}", n, i)
        i += 1
        if i % 100 == 0 {
            std.time.sleep_ms(1)
        }
    }
}

fn wait() {
    std.time.sleep_ms(60000)
    println("never")
}

fn main() {
    for n in 0..4 {
        go talk(n)
    }
    go wait()
    std.time.sleep_ms(20)
    println("main ends")
}
"#;
    for sanitize in [Sanitize::None, Sanitize::Address] {
        for output in build_and_run("main_returns", src, sanitize, 2) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{:?}: {stderr}", output.status);
            assert_eq!(stderr, "");
            let stdout = String::from_utf8(output.stdout).unwrap();
            assert!(stdout.ends_with('\n'), "a line is cut short");
            let mut ends = 0;
            for line in stdout.lines() {
                if line == "main ends" {
                    ends += 1;
                    continue;
                }
                let rest = line
                    .strip_prefix("goroutine ")
                    .unwrap_or_else(|| panic!("{line:?}"));
                let (n, i) = rest
                    .split_once(" says ")
                    .unwrap_or_else(|| panic!("{line:?}"));
                assert!(n.parse::<u8>().is_ok_and(|n| n < 4), "{line:?}");
                assert!(i.parse::<u64>().is_ok(), "{line:?}");
            }
            assert_eq!(ends, 1, "{stdout}");
        }
    }
}

/// Two goroutines that panic at the same time print one message.
#[test]
fn two_panics_print_one_message() {
    let src = r#"fn boom(n: int) {
    var i = 0
    while i < 1000 {
        i += 1
    }
    panic("boom {}", n)
}

fn main() {
    for n in 0..8 {
        go boom(n)
    }
    std.time.sleep_ms(60000)
}
"#;
    for output in build_and_run("two_panics", src, Sanitize::None, 5) {
        assert_eq!(output.status.code(), Some(101));
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(lines.len(), 1, "{stderr}");
        assert!(lines[0].starts_with("panic in goroutine "), "{stderr}");
        assert!(lines[0].contains(": boom "), "{stderr}");
    }
}

#[test]
fn run_tests() {
    run_all(Sanitize::None, None);
}

#[test]
fn run_tests_sanitized() {
    run_all(Sanitize::Address, None);
}

/// The programs marked `// sanitize: thread`, under ThreadSanitizer.
#[test]
fn run_tests_thread_sanitized() {
    if !on_path("clang") {
        eprintln!("skipping run_tests_thread_sanitized: `clang` is not on PATH");
        return;
    }
    let marked = run_files().into_iter().filter(|path| {
        let program = load(path);
        parse_expect(&all_text(&program)).thread
    });
    assert!(
        marked.count() > 0,
        "no run program has `// sanitize: thread`"
    );
    run_all(Sanitize::Thread, Some("clang".into()));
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
    run_all(Sanitize::None, Some("tcc".into()));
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
    // Programs with channels or goroutines include the scheduler's header.
    let sched_header = dir.join(ferro_runtime::SCHED_HEADER_NAME);
    std::fs::write(sched_header, ferro_runtime::SCHED_HEADER).unwrap();
    let mut failures = vec![];
    let mut sources = vec![dir.join(ferro_runtime::SOURCE_NAME)];
    for path in run_files() {
        let program = load(&path);
        let c = match ferro_driver::compile_to_c(&program, false, &mut Timings::default()) {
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
    for path in programs("tests/fail") {
        let program = load_with_tests(&path);
        let files = program.sources.files();
        let mut expected: Vec<Reported> = files.iter().flat_map(parse_errors).collect();
        expected.sort();
        assert!(
            !expected.is_empty(),
            "{}: no `// error:` or `// warning:` annotations",
            program.name
        );
        // An internal compiler error panics; report it as this file's
        // failure instead of hiding the results for the other files.
        let checked = std::panic::catch_unwind(|| {
            match ferro_driver::check(&program, &mut Timings::default()) {
                Ok(fe) => fe.warnings,
                Err(d) => d,
            }
        });
        let Ok(diags) = checked else {
            failures.push(format!("{}: the compiler panicked", program.name));
            continue;
        };
        let mut got: Vec<Reported> = diags
            .iter()
            .map(|d| {
                let (file, (line, col)) = match d.primary_span() {
                    Some(s) => {
                        let file = program.sources.file_at(s.lo);
                        (file, file.line_col(s.lo))
                    }
                    None => (&files[0], (0, 0)),
                };
                Reported {
                    code: d.code.to_string(),
                    file: file.name.clone(),
                    line,
                    col: Some(col),
                }
            })
            .collect();
        got.sort();
        if !matches_annotations(&expected, &got) {
            failures.push(format!(
                "{}: expected {}, got {}\n{}",
                program.name,
                list(&expected),
                list(&got),
                ferro_driver::render_diagnostics(&diags, &program.sources)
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
    let program = load(&path);
    match ferro_driver::check(&program, &mut Timings::default()) {
        Ok(fe) => assert!(
            fe.warnings.is_empty(),
            "unexpected warnings:\n{}",
            ferro_driver::render_diagnostics(&fe.warnings, &program.sources)
        ),
        Err(d) => panic!(
            "failed to check:\n{}",
            ferro_driver::render_diagnostics(&d, &program.sources)
        ),
    }
    let exe = dir.join("bench");
    let opts = BuildOptions {
        sanitize: Sanitize::None,
        release: false,
        cc: None,
    };
    if let Err(e) = ferro_driver::build_executable(&program, &exe, &opts, &mut Timings::default()) {
        panic!("bench.fe failed to build: {e:?}");
    }
    let mut cmd = Command::new(&exe);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let output = finish(cmd.spawn().unwrap()).unwrap();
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
