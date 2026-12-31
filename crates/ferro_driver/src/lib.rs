//! The compiler pipeline as a library: used by the `ferro` binary and by the
//! integration test harness.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use ferro_codegen_c::CodegenOptions;
use ferro_diag::{Diagnostic, SourceMap};
use ferro_fir::FirModule;
use ferro_sema::Tables;
use ferro_syntax::Interner;
use ferro_syntax::ast::Module;

pub mod interrupt;
mod load;
mod program;

pub use load::{module_packages, package_name};
pub use program::Program;

thread_local! {
    static STAGE: Cell<&'static str> = const { Cell::new("startup") };
}

/// The pipeline stage currently running on this thread (for ICE reports).
pub fn current_stage() -> &'static str {
    STAGE.with(|s| s.get())
}

fn set_stage(name: &'static str) {
    STAGE.with(|s| s.set(name));
}

/// Wall-clock time per stage, printed by `--timings`.
#[derive(Debug, Default)]
pub struct Timings {
    pub entries: Vec<(&'static str, Duration)>,
}

impl Timings {
    pub fn report(&self) -> String {
        let mut out = String::new();
        for (name, d) in &self.entries {
            out.push_str(&format!(
                "{name:>10}  {:>9.3} ms\n",
                d.as_secs_f64() * 1000.0
            ));
        }
        let total: Duration = self.entries.iter().map(|(_, d)| *d).sum();
        out.push_str(&format!(
            "{:>10}  {:>9.3} ms\n",
            "total",
            total.as_secs_f64() * 1000.0
        ));
        out
    }
}

fn stage<T>(name: &'static str, timings: &mut Timings, f: impl FnOnce() -> T) -> T {
    set_stage(name);
    let start = Instant::now();
    let result = f();
    timings.entries.push((name, start.elapsed()));
    result
}

/// Stack size of the thread the compiler runs on. Every stage up to
/// lowering recurses over the syntax tree, so a deeply nested expression
/// (a generated `1 + 1 + ...` with thousands of terms) needs far more
/// than the 8 MiB of a main thread or the 2 MiB of a spawned one. The
/// memory is only reserved until the recursion reaches it.
pub const COMPILER_STACK_SIZE: usize = 256 * 1024 * 1024;

/// Runs `f` on a new thread with a `COMPILER_STACK_SIZE` stack and
/// returns its result. A panic in `f` (an internal compiler error)
/// continues on the calling thread; the `ferro` binary's panic hook has
/// already reported it by then, with the stage the compiler thread was in.
fn on_compiler_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let compiler = std::thread::Builder::new()
            .name("ferro".to_string())
            .stack_size(COMPILER_STACK_SIZE)
            .spawn_scoped(scope, f)
            .expect("cannot start the compiler thread");
        compiler
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

pub struct Frontend {
    pub module: Module,
    pub interner: Interner,
    pub tables: Tables,
    /// The lowered program, which passed the borrow checker.
    pub fir: FirModule,
    /// Warnings from parsing and checking (there were no errors).
    pub warnings: Vec<Diagnostic>,
}

/// Parse, type-check, lower to FIR, borrow-check and look for functions
/// that need endlessly many copies: every check that can reject a program,
/// but for one. Generic functions are checked once, as they are written, so
/// only `compile_to_c` finds out if they need too many copies. Returns all
/// diagnostics, warnings included, if any error was reported.
pub fn check(program: &Program, timings: &mut Timings) -> Result<Frontend, Vec<Diagnostic>> {
    on_compiler_stack(|| check_here(program, program.needs_main, timings))
}

/// `check`, on the current thread.
fn check_here(
    program: &Program,
    needs_main: bool,
    timings: &mut Timings,
) -> Result<Frontend, Vec<Diagnostic>> {
    let load::Parsed {
        module,
        interner,
        mut diags,
        time,
    } = load::parse(program);
    timings.entries.push(("parse", time));
    // A parse error may have dropped `main`; don't pile "no `main`" on top.
    let require_main = needs_main && !diags.has_errors();
    let tables = stage("typecheck", timings, || {
        let mut tables = ferro_sema::check_with(&module, &interner, &mut diags, require_main);
        if program.testing {
            let is_test_file = |f| program::is_test_file(&program.sources.file(f).name);
            ferro_sema::find_tests(&module, &interner, is_test_file, &mut tables, &mut diags);
        }
        tables
    });
    if diags.has_errors() {
        return Err(diags.into_vec());
    }
    let mut fir = stage("lower", timings, || {
        ferro_fir::lower_module(&module, &tables, &interner)
    });
    stage("borrowck", timings, || {
        ferro_borrowck::check(&fir, &mut diags)
    });
    if diags.has_errors() {
        return Err(diags.into_vec());
    }
    stage("drops", timings, || {
        ferro_borrowck::elaborate_drops(&mut fir)
    });
    stage("growth", timings, || {
        ferro_fir::growth::check(&fir, &mut diags)
    });
    if diags.has_errors() {
        return Err(diags.into_vec());
    }
    Ok(Frontend {
        module,
        interner,
        tables,
        fir,
        warnings: diags.into_vec(),
    })
}

/// C source for a program, and the warnings found while compiling it.
pub struct Compiled {
    pub c: String,
    pub warnings: Vec<Diagnostic>,
    /// The names of the tests, for a program that is `testing`. The
    /// executable runs the one whose index is its argument.
    pub tests: Vec<String>,
}

/// Run the whole pipeline up to C source.
pub fn compile_to_c(
    program: &Program,
    release: bool,
    timings: &mut Timings,
) -> Result<Compiled, Vec<Diagnostic>> {
    let fe = on_compiler_stack(|| check_here(program, !program.testing, timings))?;
    let tests = fe.tables.tests.iter().map(|&test| {
        let name = fe.tables.fn_info(test).name;
        fe.interner.get(name).to_string()
    });
    let tests = tests.collect();
    let generic = fe.fir.has_generics();
    validate(&fe.fir, timings);
    let fir = stage("specialize", timings, || {
        ferro_fir::mono::specialize(fe.fir)
    });
    let fir = match fir {
        Ok(fir) => fir,
        Err(d) => {
            let mut diags = fe.warnings;
            diags.push(*d);
            return Err(diags);
        }
    };
    if generic {
        validate(&fir, timings);
    }
    let c = stage("codegen", timings, || {
        let opts = CodegenOptions {
            checked: !release,
            c_file: format!("{}.c", program.output),
        };
        ferro_codegen_c::generate(&fir, &program.sources, &opts)
    });
    Ok(Compiled {
        c,
        warnings: fe.warnings,
        tests,
    })
}

/// Checks the FIR in debug builds of the compiler.
fn validate(fir: &FirModule, timings: &mut Timings) {
    if cfg!(debug_assertions) {
        stage("validate", timings, || {
            // A panic here is reported as an internal compiler error.
            if let Err(e) = ferro_fir::validate(fir) {
                panic!("{e}");
            }
        });
    }
}

pub use ferro_fmt::Error as FormatError;

/// The text of a source file in the Ferro style. Nothing but the syntax of
/// the program is checked.
pub fn format(text: &str) -> Result<String, FormatError> {
    on_compiler_stack(|| {
        stage("format", &mut Timings::default(), || {
            ferro_fmt::format(text)
        })
    })
}

/// Render diagnostics as plain text, separated by blank lines.
pub fn render_diagnostics(diags: &[Diagnostic], sources: &SourceMap) -> String {
    render_all(diags, sources, ferro_diag::render)
}

/// Render diagnostics like [`render_diagnostics`], with ANSI colours for a
/// terminal.
pub fn render_diagnostics_color(diags: &[Diagnostic], sources: &SourceMap) -> String {
    render_all(diags, sources, ferro_diag::render_color)
}

fn render_all(
    diags: &[Diagnostic],
    sources: &SourceMap,
    render: fn(&Diagnostic, &SourceMap) -> String,
) -> String {
    diags
        .iter()
        .map(|d| render(d, sources))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Default, Clone)]
pub struct BuildOptions {
    pub release: bool,
    /// The sanitizers to build with (used by the test harness).
    pub sanitize: Sanitize,
    /// C compiler to use; defaults to `$CC`, then `tcc` (debug only), then `cc`.
    pub cc: Option<String>,
}

/// Which sanitizers a build has. Both kinds build with `-O1 -g`, and stop
/// the program at the first report.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Sanitize {
    #[default]
    None,
    /// AddressSanitizer and UBSan.
    Address,
    /// ThreadSanitizer, which can't be combined with AddressSanitizer.
    Thread,
}

#[derive(Debug)]
pub enum BuildError {
    /// The program has errors; render them with `render_diagnostics`.
    Compile(Vec<Diagnostic>),
    /// The output can't be written, the C compiler could not be started
    /// or the build directory failed: a problem with the environment.
    Io(String),
    /// The C compiler `cc` rejected our output, printing `output`: a
    /// compiler bug, unless `cc` is an unusual compiler.
    CcFailed { cc: String, output: String },
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
        .unwrap_or(false)
}

fn pick_cc(opts: &BuildOptions) -> String {
    if let Some(cc) = &opts.cc {
        return cc.clone();
    }
    if let Ok(cc) = std::env::var("CC") {
        return cc;
    }
    if !opts.release && opts.sanitize == Sanitize::None && on_path("tcc") {
        return "tcc".to_string();
    }
    "cc".to_string()
}

/// A fresh, empty temporary directory, unique per process and call.
pub fn temp_dir(prefix: &str) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    interrupt::create_dir(&dir)?;
    Ok(dir)
}

/// The command that starts `cc`, which will run in another directory: a
/// relative path in `cc` or in `PATH` still means one from the current
/// directory (in `PATH`, unless that directory's name has a `:`).
fn cc_command(cc: &str) -> std::io::Result<Command> {
    if cc.contains(std::path::MAIN_SEPARATOR) {
        return Ok(Command::new(std::path::absolute(cc)?));
    }
    let mut cmd = Command::new(cc);
    if let Some(paths) = std::env::var_os("PATH")
        && std::env::split_paths(&paths).any(|dir| dir.is_relative())
    {
        let cwd = std::env::current_dir()?;
        let dirs = std::env::split_paths(&paths).map(|dir| cwd.join(dir));
        // Fails if the current directory has a `:` in its name; `PATH`
        // then stays as it is.
        if let Ok(path) = std::env::join_paths(dirs) {
            cmd.env("PATH", path);
        }
    }
    Ok(cmd)
}

/// Whether a file can be created in `dir`.
fn can_create_in(dir: &Path) -> bool {
    let probe = dir.join(format!(".ferro-probe-{}", std::process::id()));
    let created = std::fs::File::create_new(&probe).is_ok();
    if created {
        let _ = std::fs::remove_file(&probe);
    }
    created
}

/// An error if the executable can't be written to `out`. Checked before
/// running the C compiler, which would fail on it as if the generated C
/// were wrong. Leaves the file system as it found it.
fn check_output_path(out: &Path) -> Result<(), BuildError> {
    let cannot_write =
        |reason: String| BuildError::Io(format!("cannot write `{}`: {reason}", out.display()));
    if out.is_dir() {
        return Err(cannot_write("it is a directory".to_string()));
    }
    let dir = match out.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    match std::fs::metadata(dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return Err(cannot_write(format!(
                "`{}` is not a directory",
                dir.display()
            )));
        }
        Err(e) => return Err(cannot_write(e.to_string())),
    }
    match std::fs::symlink_metadata(out) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::File::create_new(out).map_err(|e| cannot_write(e.to_string()))?;
            let _ = std::fs::remove_file(out);
        }
        Err(e) => return Err(cannot_write(e.to_string())),
        // Only a regular file is opened: opening a FIFO would block.
        Ok(_) if out.is_file() => {
            // A linker replaces a file it can't open (read-only, or a
            // program that is running) if the directory allows it.
            if let Err(e) = std::fs::OpenOptions::new().write(true).open(out)
                && !can_create_in(dir)
            {
                return Err(cannot_write(e.to_string()));
            }
        }
        Ok(_) => {}
    }
    Ok(())
}

/// Compile `program` to a native executable at `out`. Returns the warnings.
pub fn build_executable(
    program: &Program,
    out: &Path,
    opts: &BuildOptions,
    timings: &mut Timings,
) -> Result<Vec<Diagnostic>, BuildError> {
    let Compiled { c, warnings, .. } =
        compile_to_c(program, opts.release, timings).map_err(BuildError::Compile)?;
    build_c(&c, out, opts, timings)?;
    Ok(warnings)
}

/// Compiles `c`, the C for a program, to a native executable at `out`.
pub fn build_c(
    c: &str,
    out: &Path,
    opts: &BuildOptions,
    timings: &mut Timings,
) -> Result<(), BuildError> {
    check_output_path(out)?;
    let io = |e: std::io::Error| BuildError::Io(e.to_string());
    let absolute_out = std::path::absolute(out).map_err(io)?;
    let cc = pick_cc(opts);
    let mut cmd = cc_command(&cc).map_err(io)?;
    let dir = temp_dir("ferro-build").map_err(io)?;
    std::fs::write(dir.join("main.c"), c).map_err(io)?;
    std::fs::write(dir.join(ferro_runtime::HEADER_NAME), ferro_runtime::HEADER).map_err(io)?;
    std::fs::write(dir.join(ferro_runtime::SOURCE_NAME), ferro_runtime::SOURCE).map_err(io)?;
    // Only a program that uses goroutines gets the scheduler, and threads.
    let sched = ferro_runtime::uses_scheduler(c);
    if sched {
        std::fs::write(
            dir.join(ferro_runtime::SCHED_HEADER_NAME),
            ferro_runtime::SCHED_HEADER,
        )
        .map_err(io)?;
        std::fs::write(
            dir.join(ferro_runtime::SCHED_SOURCE_NAME),
            ferro_runtime::SCHED_SOURCE,
        )
        .map_err(io)?;
    }

    cmd.arg("-std=c11");
    if sched {
        // Functions check the stack themselves; probing it before they can
        // would touch the stack below a goroutine's (`ferro_sched.h`).
        cmd.args(["-DFERRO_SCHED=1", "-fno-stack-clash-protection"]);
    }
    match opts.sanitize {
        Sanitize::Address => {
            cmd.args([
                "-O1",
                "-g",
                "-fsanitize=address,undefined",
                "-fno-omit-frame-pointer",
                "-fno-sanitize-recover=all",
            ]);
        }
        Sanitize::Thread => {
            cmd.args(["-O1", "-g", "-fsanitize=thread", "-fno-omit-frame-pointer"]);
        }
        Sanitize::None if opts.release => {
            cmd.arg("-O2");
        }
        Sanitize::None => {
            cmd.args(["-O0", "-g"]);
        }
    }
    // The C compiler runs in `dir` and is given the C files by name: tcc
    // puts the directory of the file it compiles in front of every
    // `#line` path, even an absolute one.
    cmd.current_dir(&dir)
        .arg("-o")
        .arg(absolute_out)
        .arg("main.c")
        .arg(ferro_runtime::SOURCE_NAME);
    if sched {
        cmd.args([ferro_runtime::SCHED_SOURCE_NAME, "-lpthread"]);
    }
    cmd.arg("-lm")
        // For its own temporary files, which it leaves behind when killed.
        .env("TMPDIR", std::path::absolute(&dir).map_err(io)?);
    let result = stage("cc", timings, || interrupt::run(cmd));
    interrupt::remove_dir(&dir);
    let (status, output) =
        result.map_err(|e| BuildError::Io(format!("could not run the C compiler `{cc}`: {e}")))?;
    if !status.success() {
        return Err(BuildError::CcFailed {
            cc,
            output: String::from_utf8_lossy(&output).into_owned(),
        });
    }
    Ok(())
}
