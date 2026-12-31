//! Runs the C programs in `tests/runtime` (repo root), which test the
//! scheduler through its C interface (`ferro_sched.h`). Each starts with
//! `#define FERRO_SCHED 1`, so the driver builds it with the scheduler.
//!
//! Annotations, in comments at the end of the file, as for run tests:
//!
//! ```text
//! // expect:
//! // line one
//! // expect-exit: 101
//! // expect-stderr: panic in goroutine * at f.c:3:9: boom
//! // stderr: exact
//! // env: FERRO_THREADS=1
//! // stdin: text
//! // check: whole-lines
//! // alone
//! ```
//!
//! - `expect-stderr` lines must appear in stderr as full lines, in order.
//!   A `*` in one matches any text. With `stderr: exact` they must be all
//!   of stderr.
//! - `env` sets a variable for the program; `stdin` gives it a line of
//!   input.
//! - `check: whole-lines` replaces `expect:`: every line of stdout is
//!   `g <goroutine> line <n> <filler>` or `main done`, `main done` is
//!   there, and each goroutine's lines are numbered 0, 1, 2, ... without a
//!   gap.
//! - `alone` runs the program after the others, by itself, and with
//!   `FERRO_TEST_LIMITS` set unless it is built with a sanitizer.
//!
//! Sanitizer reports fail a test in every pass. The passes: the default C
//! compiler in debug and release mode, ASan and UBSan, tcc, and
//! ThreadSanitizer with clang.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ferro_driver::{BuildOptions, Timings};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn programs() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(root().join("tests/runtime"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "c"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no .c files in tests/runtime");
    paths
}

#[derive(Default)]
struct Expect {
    stdout: String,
    exit: i32,
    stderr: Vec<String>,
    stderr_exact: bool,
    env: Vec<(String, String)>,
    stdin: String,
    whole_lines: bool,
    alone: bool,
}

fn parse_expect(src: &str) -> Expect {
    let mut e = Expect::default();
    let mut in_block = false;
    for line in src.lines() {
        let line = line.trim();
        if let Some(code) = line.strip_prefix("// expect-exit:") {
            e.exit = code.trim().parse().expect("bad expect-exit");
        } else if let Some(text) = line.strip_prefix("// expect-stderr:") {
            e.stderr
                .push(text.strip_prefix(' ').unwrap_or(text).to_string());
        } else if line == "// stderr: exact" {
            e.stderr_exact = true;
        } else if let Some(text) = line.strip_prefix("// env:") {
            let (k, v) = text.trim().split_once('=').expect("expected `// env: K=V`");
            e.env.push((k.to_string(), v.to_string()));
        } else if let Some(text) = line.strip_prefix("// stdin:") {
            e.stdin.push_str(text.strip_prefix(' ').unwrap_or(text));
            e.stdin.push('\n');
        } else if line == "// check: whole-lines" {
            e.whole_lines = true;
        } else if line == "// alone" {
            e.alone = true;
        } else if line == "// expect:" {
            in_block = true;
        } else if in_block {
            match line.strip_prefix("//") {
                Some(rest) => {
                    e.stdout.push_str(rest.strip_prefix(' ').unwrap_or(rest));
                    e.stdout.push('\n');
                }
                None => in_block = false,
            }
        }
    }
    e
}

/// Whether `line` matches `pattern`, where each `*` matches any text.
fn glob(pattern: &str, line: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap();
    let Some(mut rest) = line.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    for (i, part) in parts.iter().enumerate() {
        if i == parts.len() - 1 {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.is_empty()
}

#[test]
fn glob_matches_stars() {
    assert!(glob("a*c", "abbbc"));
    assert!(glob("a*", "a"));
    assert!(glob("*", ""));
    assert!(glob("panic in goroutine * at x", "panic in goroutine 12 at x"));
    assert!(!glob("a*c", "abcd"));
    assert!(!glob("abc", "abcd"));
    assert!(!glob("a*b*c", "acb"));
}

/// Checks the output of `check: whole-lines`.
fn check_whole_lines(stdout: &str) -> Result<(), String> {
    let mut next: std::collections::HashMap<&str, u64> = Default::default();
    let mut main_done = false;
    for line in stdout.lines() {
        if line == "main done" {
            main_done = true;
            continue;
        }
        let words: Vec<&str> = line.split(' ').collect();
        let well_formed = words.len() == 5
            && words[0] == "g"
            && words[2] == "line"
            && words[4].len() == 64
            && words[4].bytes().all(|b| b == b'x');
        let Some(n) = words.get(3).and_then(|n| n.parse::<u64>().ok()) else {
            return Err(format!("not a whole line: {line:?}"));
        };
        if !well_formed {
            return Err(format!("not a whole line: {line:?}"));
        }
        let want = next.entry(words[1]).or_insert(0);
        if n != *want {
            return Err(format!("goroutine {} skipped from line {want} to {n}", words[1]));
        }
        *want += 1;
    }
    if !main_done {
        return Err("`main done` is missing".to_string());
    }
    if next.is_empty() {
        return Err("no goroutine printed".to_string());
    }
    Ok(())
}

/// A pass: how to build each program.
#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Debug,
    Release,
    Sanitized,
    Tcc,
    Tsan,
}

impl Pass {
    fn sanitized(self) -> bool {
        matches!(self, Pass::Sanitized | Pass::Tsan)
    }
}

/// Builds `src` to `exe`.
fn build(src: &str, exe: &Path, pass: Pass) -> Result<(), String> {
    if pass == Pass::Tsan {
        return build_tsan(src, exe);
    }
    let opts = BuildOptions {
        sanitize: pass == Pass::Sanitized,
        release: pass == Pass::Release,
        cc: (pass == Pass::Tcc).then(|| "tcc".to_string()),
    };
    ferro_driver::build_c(src, exe, &opts, &mut Timings::default())
        .map_err(|e| format!("build error: {e:?}"))
}

/// The driver has no ThreadSanitizer mode, so this pass runs clang itself,
/// the way the driver would.
fn build_tsan(src: &str, exe: &Path) -> Result<(), String> {
    let dir = ferro_driver::temp_dir("ferro-tsan").unwrap();
    let files = [
        ("main.c", src),
        (ferro_runtime::HEADER_NAME, ferro_runtime::HEADER),
        (ferro_runtime::SOURCE_NAME, ferro_runtime::SOURCE),
        (ferro_runtime::SCHED_HEADER_NAME, ferro_runtime::SCHED_HEADER),
        (ferro_runtime::SCHED_SOURCE_NAME, ferro_runtime::SCHED_SOURCE),
    ];
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let output = Command::new("clang")
        .args(["-std=c11", "-DFERRO_SCHED=1", "-O1", "-g", "-fsanitize=thread"])
        .arg("-o")
        .arg(exe)
        .args(["main.c", ferro_runtime::SOURCE_NAME, ferro_runtime::SCHED_SOURCE_NAME])
        .args(["-lpthread", "-lm"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    if !output.status.success() {
        return Err(format!(
            "clang failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

/// How long a program may run.
const TIMEOUT: Duration = Duration::from_secs(120);

/// Runs `exe` and returns its exit code (-1 if killed), stdout and stderr.
fn run(exe: &Path, e: &Expect, limits: bool) -> (i32, String, String) {
    let mut cmd = Command::new(exe);
    cmd.current_dir(root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("TSAN_OPTIONS", "halt_on_error=1:exitcode=66")
        .env_remove("FERRO_TEST_LIMITS");
    for (k, v) in &e.env {
        cmd.env(k, v);
    }
    if limits {
        cmd.env("FERRO_TEST_LIMITS", "1");
    }
    let mut child = cmd.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let text = e.stdin.clone();
    let writer = std::thread::spawn(move || {
        let _ = input.write_all(text.as_bytes());
    });
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = out.read_to_end(&mut s);
        s
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err.read_to_end(&mut s);
        s
    });
    let start = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code().unwrap_or(-1);
        }
        if start.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            break -1;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    writer.join().unwrap();
    let stdout = String::from_utf8_lossy(&reader.join().unwrap()).into_owned();
    let stderr = String::from_utf8_lossy(&err_reader.join().unwrap()).into_owned();
    (code, stdout, stderr)
}

/// Builds and runs one program; `Err` says what went wrong.
fn run_one(path: &Path, out_dir: &Path, pass: Pass) -> Result<(), String> {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let src = std::fs::read_to_string(path).unwrap();
    assert!(
        ferro_runtime::uses_scheduler(&src),
        "{name}: needs the line `{}`",
        ferro_runtime::SCHED_MARKER
    );
    let e = parse_expect(&src);
    let exe = out_dir.join(path.file_stem().unwrap());
    build(&src, &exe, pass).map_err(|err| format!("{name}: {err}"))?;
    let (code, stdout, stderr) = run(&exe, &e, e.alone && !pass.sanitized());
    let mut problems = vec![];
    if code != e.exit {
        problems.push(format!("exit {code}, expected {}", e.exit));
    }
    if e.whole_lines {
        if let Err(msg) = check_whole_lines(&stdout) {
            problems.push(msg);
        }
    } else if stdout != e.stdout {
        problems.push(format!("expected stdout:\n{}", e.stdout));
    }
    let mut lines = stderr.lines();
    if !e.stderr.iter().all(|want| lines.any(|l| glob(want, l))) {
        problems.push(format!("expected stderr lines {:?}", e.stderr));
    }
    if e.stderr_exact && stderr.lines().count() != e.stderr.len() {
        problems.push(format!("expected only the stderr lines {:?}", e.stderr));
    }
    for report in ["Sanitizer", "runtime error:", "ASan "] {
        if stderr.contains(report) {
            problems.push(format!("a sanitizer reported something ({report:?})"));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    // A program that floods stdout gets its stdout cut.
    let mut shown = stdout.clone();
    if shown.len() > 4000 {
        let mut cut = 4000;
        while !shown.is_char_boundary(cut) {
            cut -= 1;
        }
        shown.truncate(cut);
        shown.push_str("...\n");
    }
    Err(format!(
        "{name}: {}\ngot stdout:\n{shown}\nstderr:\n{stderr}",
        problems.join("\n")
    ))
}

/// Runs every program in `tests/runtime`, several at a time, then the
/// ones marked `alone` one by one.
fn run_all(pass: Pass) {
    let out_dir = ferro_driver::temp_dir("ferro-runtime-tests").unwrap();
    let (alone, together): (Vec<PathBuf>, Vec<PathBuf>) = programs()
        .into_iter()
        .partition(|p| parse_expect(&std::fs::read_to_string(p).unwrap()).alone);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failures = std::sync::Mutex::new(vec![]);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(path) = together.get(i) else { break };
                    if let Err(e) = run_one(path, &out_dir, pass) {
                        failures.lock().unwrap().push(e);
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    for path in &alone {
        if let Err(e) = run_one(path, &out_dir, pass) {
            failures.push(e);
        }
    }
    let _ = std::fs::remove_dir_all(&out_dir);
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} runtime test(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// Whether an executable called `name` is in a directory on `PATH`.
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

#[test]
fn runtime_tests() {
    run_all(Pass::Debug);
}

#[test]
fn runtime_tests_release() {
    run_all(Pass::Release);
}

#[test]
fn runtime_tests_sanitized() {
    run_all(Pass::Sanitized);
}

#[test]
fn runtime_tests_tcc() {
    if !on_path("tcc") {
        eprintln!("skipping runtime_tests_tcc: `tcc` is not on PATH");
        return;
    }
    run_all(Pass::Tcc);
}

/// ThreadSanitizer with clang: gcc's doesn't start on some newer kernels.
#[test]
fn runtime_tests_tsan() {
    if !on_path("clang") {
        eprintln!("skipping runtime_tests_tsan: `clang` is not on PATH");
        return;
    }
    run_all(Pass::Tsan);
}

/// A program without the marker is built without the scheduler: it can't
/// call it.
#[test]
fn no_marker_no_scheduler() {
    let dir = ferro_driver::temp_dir("ferro-no-sched").unwrap();
    let exe = dir.join("prog");
    let src = "#include \"ferro_rt.h\"\nint main(void) { return ferro_sched_main(0); }\n";
    let opts = BuildOptions {
        sanitize: false,
        release: false,
        cc: None,
    };
    let result = ferro_driver::build_c(src, &exe, &opts, &mut Timings::default());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(result.is_err(), "built a call to the scheduler without it");
}

/// The scheduler is ISO C11 apart from what `-pedantic-errors` allows:
/// `__asm__` and the compiler's built-ins.
#[test]
fn scheduler_is_iso_c11() {
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    if cc.contains("tcc") {
        eprintln!("skipping scheduler_is_iso_c11: `{cc}` has no -pedantic-errors");
        return;
    }
    let dir = ferro_driver::temp_dir("ferro-sched-iso").unwrap();
    let files = [
        (ferro_runtime::HEADER_NAME, ferro_runtime::HEADER),
        (ferro_runtime::SOURCE_NAME, ferro_runtime::SOURCE),
        (ferro_runtime::SCHED_HEADER_NAME, ferro_runtime::SCHED_HEADER),
        (ferro_runtime::SCHED_SOURCE_NAME, ferro_runtime::SCHED_SOURCE),
    ];
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let mut failures = vec![];
    for name in [ferro_runtime::SOURCE_NAME, ferro_runtime::SCHED_SOURCE_NAME] {
        let output = Command::new(&cc)
            .args(["-std=c11", "-pedantic-errors", "-fsyntax-only", "-DFERRO_SCHED=1"])
            .arg(dir.join(name))
            .output()
            .unwrap();
        if !output.status.success() {
            failures.push(format!(
                "{name}:\n{}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
