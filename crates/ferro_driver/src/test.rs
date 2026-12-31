//! `ferro test`: builds one executable for each package, and runs every
//! test in a process of its own.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ferro_diag::Diagnostic;
use ferro_driver::{BuildError, Program, Timings, interrupt};

use crate::{Args, build_failed, error_count, print, report, warn};

/// A package to test: its directory, and what it is called.
struct Package {
    dir: PathBuf,
    name: String,
}

/// The packages to test, in the order in which they are reported: the one in
/// the directory `path`, or without it every package of the module. Outside
/// of a module that is the current directory.
fn packages(path: Option<&Path>) -> Result<Vec<Package>, String> {
    if path.is_none()
        && let Some(found) = ferro_driver::module_packages(Path::new("."))?
    {
        if found.is_empty() {
            return Err("no `.fe` files in the module".to_string());
        }
        let packages = found.into_iter().map(|(dir, name)| Package { dir, name });
        return Ok(packages.collect());
    }
    let dir = path.unwrap_or(Path::new(".")).to_path_buf();
    let name = ferro_driver::package_name(&dir)?;
    Ok(vec![Package { dir, name }])
}

/// A test that failed.
struct Failure {
    name: String,
    /// Everything it wrote.
    output: Vec<u8>,
    /// How it ended, if it didn't panic. A panic has said so itself.
    reason: Option<String>,
}

/// What came of the tests of one package.
struct Tested {
    /// The number of tests that ran.
    ran: usize,
    /// In the order of the source.
    failures: Vec<Failure>,
}

pub fn test(args: &Args) -> ExitCode {
    let packages = match packages(args.path.as_deref()) {
        Ok(packages) => packages,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    if let Err(e) = interrupt::clean_up_on_signals() {
        eprintln!("error: cannot watch for signals: {e}");
        return ExitCode::from(1);
    }
    let names = packages.iter().map(|p| p.name.chars().count());
    let width = names.max().unwrap_or(0);
    let color = args.color.enabled(&std::io::stdout());
    let mut ran = 0;
    let mut failed = false;
    let mut reported = HashSet::new();
    // Whether the last thing printed was the output of a test.
    let mut after_output = false;
    for package in &packages {
        let mut timings = Timings::default();
        // One at a time, because each has all the packages that it imports.
        let result = match Program::load_tests(&package.dir) {
            Ok(program) => test_package(package, &program, args, &mut reported, &mut timings),
            Err(e) => {
                eprintln!("error: {e}");
                if packages.len() == 1 {
                    return ExitCode::from(1);
                }
                None
            }
        };
        let line = match &result {
            None => "doesn't compile".to_string(),
            Some(Tested { ran: 0, .. }) => "no tests".to_string(),
            Some(Tested { ran: 1, failures }) if failures.is_empty() => "1 test".to_string(),
            Some(Tested { ran, failures }) if failures.is_empty() => format!("{ran} tests"),
            Some(Tested { ran, failures }) => {
                format!("{} of {ran} tests failed", failures.len())
            }
        };
        let (ok, failures) = match result {
            None => (false, vec![]),
            Some(tested) => {
                ran += tested.ran;
                (tested.failures.is_empty(), tested.failures)
            }
        };
        failed |= !ok;
        let status = match (ok, color) {
            (true, false) => "ok    ",
            (true, true) => "\x1b[1;32mok\x1b[0m    ",
            (false, false) => "FAIL  ",
            (false, true) => "\x1b[1;31mFAIL\x1b[0m  ",
        };
        let gap = if after_output { "\n" } else { "" };
        let name = &package.name;
        print(&format!("{gap}{status}{name:width$}   {line}\n"));
        after_output = !failures.is_empty();
        for failure in &failures {
            print_failure(failure, color);
        }
        if args.timings {
            eprint!("{}", timings.report());
        }
    }
    if failed {
        return ExitCode::from(1);
    }
    if ran == 0 {
        print(&match &args.filter {
            Some(text) => format!("\nno test has `{text}` in its name\n"),
            None => "\nno tests: a test is a function `test_...` in a file `..._test.fe`\n".into(),
        });
    }
    ExitCode::SUCCESS
}

/// Prints the name of a failed test and what it wrote, which can be any
/// bytes.
fn print_failure(failure: &Failure, color: bool) {
    let name = &failure.name;
    let mut text = match color {
        true => format!("\n\x1b[1m--- {name}\x1b[0m\n"),
        false => format!("\n--- {name}\n"),
    }
    .into_bytes();
    text.extend(&failure.output);
    if !text.ends_with(b"\n") {
        text.push(b'\n');
    }
    if let Some(reason) = &failure.reason {
        text.extend(reason.bytes());
        text.push(b'\n');
    }
    let _ = std::io::stdout().write_all(&text);
}

/// Builds and runs the tests of `package`. `None` if it doesn't compile,
/// which has been reported then. `reported` has the errors and warnings of
/// the packages before, which can be about one that they all import.
fn test_package(
    package: &Package,
    program: &Program,
    args: &Args,
    reported: &mut HashSet<String>,
    timings: &mut Timings,
) -> Option<Tested> {
    let color = args.color.enabled(&std::io::stderr());
    let fail = |e: BuildError| {
        let _ = build_failed(e, program, color);
        None
    };
    let is_new = |d: &Diagnostic| {
        reported.insert(ferro_driver::render_diagnostics(
            std::slice::from_ref(d),
            &program.sources,
        ))
    };
    let compiled = match ferro_driver::compile_to_c(program, args.release, timings) {
        Ok(compiled) => compiled,
        Err(mut diags) => {
            let errors = error_count(&diags);
            diags.retain(is_new);
            let _ = report(&diags, errors, program, color);
            return None;
        }
    };
    let mut warnings = compiled.warnings;
    warnings.retain(is_new);
    warn(&warnings, program, color);
    let wanted = |name: &str| args.filter.as_ref().is_none_or(|text| name.contains(text));
    // The number of a test is its argument to the executable.
    let tests = compiled.tests.into_iter().enumerate();
    let tests: Vec<(usize, String)> = tests.filter(|(_, name)| wanted(name)).collect();
    if tests.is_empty() {
        return Some(Tested {
            ran: 0,
            failures: vec![],
        });
    }
    // The tests run in another directory, so the path must be absolute.
    let dir = ferro_driver::temp_dir("ferro-test").and_then(std::path::absolute);
    let dir = match dir {
        Ok(dir) => dir,
        Err(e) => {
            let e = format!("cannot create temporary directory: {e}");
            return fail(BuildError::Io(e));
        }
    };
    let exe = dir.join("tests");
    let tested = match ferro_driver::build_c(&compiled.c, &exe, &args.build_options(), timings) {
        Ok(()) => {
            let start = Instant::now();
            let limit = Duration::from_secs(args.timeout);
            let failures = run_tests(&exe, &package.dir, &tests, args.jobs, limit);
            timings.entries.push(("tests", start.elapsed()));
            Some(Tested {
                ran: tests.len(),
                failures,
            })
        }
        Err(e) => fail(e),
    };
    interrupt::remove_dir(&dir);
    tested
}

/// Runs `tests`, numbers and names, in the directory `dir`, up to `jobs` at
/// once. A test that runs for longer than `limit` fails.
fn run_tests(
    exe: &Path,
    dir: &Path,
    tests: &[(usize, String)],
    jobs: Option<usize>,
    limit: Duration,
) -> Vec<Failure> {
    let cores = || std::thread::available_parallelism().map_or(1, |n| n.get());
    let jobs = jobs.unwrap_or_else(cores).min(tests.len());
    let results: Vec<OnceLock<Option<Failure>>> = tests.iter().map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((number, name)) = tests.get(i) else {
                        break;
                    };
                    let _ = results[i].set(run_test(exe, dir, *number, name, limit));
                }
            });
        }
    });
    let results = results.into_iter().map(OnceLock::into_inner);
    results.flatten().flatten().collect()
}

/// Runs one test. `None` if it passes.
fn run_test(exe: &Path, dir: &Path, number: usize, name: &str, limit: Duration) -> Option<Failure> {
    let mut cmd = Command::new(exe);
    cmd.arg(number.to_string()).current_dir(dir);
    // Tests already run one per core, so each runs its goroutines on two
    // threads unless the environment says otherwise.
    if std::env::var_os("FERRO_THREADS").is_none() {
        cmd.env("FERRO_THREADS", "2");
    }
    let (output, reason) = match interrupt::run_for(cmd, Some(limit)) {
        Ok(ran) if ran.timed_out => {
            let secs = limit.as_secs();
            (
                ran.output,
                Some(format!("the test timed out after {secs} s")),
            )
        }
        Ok(ran) if ran.status.success() => return None,
        Ok(ran) => (ran.output, how_it_ended(ran.status)),
        Err(e) => (vec![], Some(format!("cannot run the test: {e}"))),
    };
    Some(Failure {
        name: name.to_string(),
        output,
        reason,
    })
}

/// How a failed test ended, unless it panicked.
fn how_it_ended(status: ExitStatus) -> Option<String> {
    match status.code() {
        // The exit status of a panic.
        Some(101) => None,
        Some(code) => Some(format!("the test exited with status {code}")),
        None => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(signal) = status.signal() {
                    let name = match signal_name(signal) {
                        Some(name) => format!(" ({name})"),
                        None => String::new(),
                    };
                    return Some(format!("the test was killed by signal {signal}{name}"));
                }
            }
            Some("the test was killed".to_string())
        }
    }
}

/// The names of the signals that have the same number on every Unix and
/// that are likely to end a program.
#[cfg(unix)]
fn signal_name(signal: i32) -> Option<&'static str> {
    Some(match signal {
        4 => "SIGILL",
        6 => "SIGABRT",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        15 => "SIGTERM",
        _ => return None,
    })
}
