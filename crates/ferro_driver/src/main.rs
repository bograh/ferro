//! `ferro` command-line interface.

mod fmt;
mod test;

use std::ffi::{OsStr, OsString};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use ferro_diag::{Diagnostic, Severity, SourceMap};
use ferro_driver::{BuildError, BuildOptions, Program, Sanitize, Timings, interrupt};

const USAGE: &str = "\
usage: ferro <command> [path] [options]
       ferro run [path] [options] [--] [arguments for the program]...
       ferro fmt [--check] [<file.fe> | <directory> | -]...

The path is a `.fe` file, or a directory whose `.fe` files are one package.
Without one, it is the current directory; for `test`, it is every package of
the module. The packages that it imports are found from the `ferro.mod` in its
directory or above.

commands:
  run      compile and run the program
  build    compile to an executable
  check    report errors without compiling
  test     run the tests in the `_test.fe` files
  fmt      rewrite source files in the Ferro style: the given ones, or all
           in the current directory and below; `-` formats stdin to stdout

options:
  --timings      print time spent in each compiler stage
  --color=<when> colour diagnostics: auto, always or never (default: auto)

option for `check`:
  --all          check every package of the module

options for `run`, `build` and `test`:
  --release      optimize (-O2) and wrap on integer overflow
  --cc=<path>    C compiler to use (default: $CC, tcc, cc)

options for `run` and `build`:
  --emit=c       also write the generated C to <name>.c
  -o <path>      output path, only for `build` (default: <name>)

For `run`, the arguments after the path go to the program. Write `--` before
them if the first starts with `-`: `ferro run main.fe -- -v`.

options for `test`:
  --filter <text>  only run tests with <text> in their names
  --jobs <n>       run at most <n> tests at once (default: one per core)
  --timeout=<s>    fail a test that runs for more than <s> seconds
                   (default: 60)

option for `fmt`, which only takes `--color` besides it:
  --check        change nothing, and list the files that would change

ferro --help     print this help
ferro --version  print the version
";

/// What the command line asks for.
enum Request {
    Help,
    Version,
    Compile(Args),
}

struct Args {
    command: String,
    /// `None` is the current directory, or for `test` the whole module.
    path: Option<PathBuf>,
    all: bool,
    release: bool,
    emit_c: bool,
    timings: bool,
    cc: Option<String>,
    out: Option<PathBuf>,
    color: ColorChoice,
    /// Only run tests whose names contain this.
    filter: Option<String>,
    /// How many tests may run at once.
    jobs: Option<usize>,
    /// How many seconds a test may run.
    timeout: u64,
    /// For `run`: the arguments for the program.
    program_args: Vec<OsString>,
}

impl Args {
    fn path(&self) -> &Path {
        self.path.as_deref().unwrap_or(Path::new("."))
    }

    fn build_options(&self) -> BuildOptions {
        BuildOptions {
            release: self.release,
            sanitize: Sanitize::None,
            cc: self.cc.clone(),
        }
    }
}

/// When to colour diagnostics, from `--color`.
#[derive(Clone, Copy)]
enum ColorChoice {
    /// Colour when the output is a terminal and `NO_COLOR` is unset or empty.
    Auto,
    Always,
    Never,
}

impl ColorChoice {
    fn parse(value: &str) -> Result<ColorChoice, String> {
        match value {
            "auto" => Ok(ColorChoice::Auto),
            "always" => Ok(ColorChoice::Always),
            "never" => Ok(ColorChoice::Never),
            _ => Err(format!(
                "unknown `--color` value `{value}` (expected auto, always or never)"
            )),
        }
    }

    /// Whether to colour what we print to `output`, stdout or stderr.
    fn enabled(self, output: &impl IsTerminal) -> bool {
        match self {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => auto_color(
                output.is_terminal(),
                std::env::var_os("NO_COLOR").as_deref(),
            ),
        }
    }
}

/// What `--color=auto` does, given whether the output is a terminal and the
/// value of `NO_COLOR`.
fn auto_color(is_tty: bool, no_color: Option<&OsStr>) -> bool {
    is_tty && no_color.is_none_or(|v| v.is_empty())
}

fn parse_args() -> Result<Request, String> {
    parse_args_from(std::env::args_os().skip(1))
}

fn parse_args_from(all: impl Iterator<Item = OsString>) -> Result<Request, String> {
    let mut all = all.peekable();
    let command = all.next().ok_or("missing command")?;
    let command = command
        .into_string()
        .map_err(|c| format!("unknown command `{}`", c.display()))?;
    match command.as_str() {
        "run" | "build" | "check" | "test" => {}
        "help" | "--help" | "-h" => return Ok(Request::Help),
        "--version" | "-V" => return Ok(Request::Version),
        _ => return Err(format!("unknown command `{command}`")),
    }
    // An option that does nothing would leave the user looking for its effect.
    let only_for = |option: &str, commands: &[&str]| match commands.contains(&&*command) {
        true => Ok(()),
        false => {
            let commands: Vec<String> = commands.iter().map(|c| format!("`{c}`")).collect();
            let commands = match commands.split_last() {
                Some((last, rest)) if !rest.is_empty() => {
                    format!("{} and {last}", rest.join(", "))
                }
                _ => commands.concat(),
            };
            Err(format!("`{option}` only applies to {commands}"))
        }
    };
    let compiling = ["run", "build", "test"];
    let mut args = Args {
        command: command.clone(),
        path: None,
        all: false,
        release: false,
        emit_c: false,
        timings: false,
        cc: None,
        out: None,
        color: ColorChoice::Auto,
        filter: None,
        jobs: None,
        timeout: 60,
        program_args: vec![],
    };
    let mut path = None;
    // `run` hands the arguments after the path to the program. They need
    // not be UTF-8.
    let starts_program = |path: &Option<PathBuf>| command == "run" && path.is_some();
    while let Some(a) = all.next() {
        if starts_program(&path) && (a == "--" || !a.to_string_lossy().starts_with('-')) {
            if a != "--" {
                args.program_args.push(a);
            }
            args.program_args.extend(all.by_ref());
            break;
        }
        if a == "--" && command == "run" {
            // `ferro run -- -v`: the program in the current directory.
            args.program_args.extend(all.by_ref());
            break;
        }
        let a = a
            .into_string()
            .map_err(|a| format!("`{}` isn't valid UTF-8", a.display()))?;
        let mut it = std::iter::from_fn(|| all.next().and_then(|a| a.into_string().ok()));
        match a.as_str() {
            "--help" | "-h" => return Ok(Request::Help),
            "--all" => {
                only_for("--all", &["check"])?;
                args.all = true;
            }
            "--release" => {
                only_for("--release", &compiling)?;
                args.release = true;
            }
            "--emit=c" => {
                only_for("--emit=c", &["run", "build"])?;
                args.emit_c = true;
            }
            "--timings" => args.timings = true,
            "-o" => {
                only_for("-o", &["build"])?;
                let path = it.next().filter(|p| !p.is_empty());
                args.out = Some(path.ok_or("`-o` needs a path")?.into());
            }
            "--filter" => {
                only_for("--filter", &["test"])?;
                args.filter = Some(it.next().ok_or("`--filter` needs a text")?);
            }
            "--jobs" => {
                only_for("--jobs", &["test"])?;
                let jobs = it.next().and_then(|n| n.parse().ok());
                let jobs = jobs.filter(|&n| n > 0);
                args.jobs = Some(jobs.ok_or("`--jobs` needs a number, 1 or more")?);
            }
            _ if a == "--timeout" || a.starts_with("--timeout=") => {
                only_for("--timeout", &["test"])?;
                let secs = a.strip_prefix("--timeout=").and_then(|n| n.parse().ok());
                let secs = secs.filter(|&n| n > 0);
                args.timeout = secs.ok_or("`--timeout` needs a number of seconds, 1 or more")?;
            }
            _ if a.starts_with("--cc=") => {
                only_for("--cc", &compiling)?;
                args.cc = Some(a["--cc=".len()..].to_string());
            }
            _ if a.starts_with("--color=") => {
                args.color = ColorChoice::parse(&a["--color=".len()..])?;
            }
            _ if a.starts_with('-') && starts_program(&path) => {
                return Err(format!(
                    "unknown option `{a}`; to pass it to the program, write `--` before it"
                ));
            }
            _ if a.starts_with('-') => return Err(format!("unknown option `{a}`")),
            _ if path.is_none() => path = Some(PathBuf::from(a)),
            _ => return Err(format!("unexpected argument `{a}`")),
        }
    }
    if let Some(path) = path {
        if command == "test" && path.is_file() {
            return Err(format!(
                "`{}` is a file (`test` takes the directory of a package)",
                path.display()
            ));
        }
        if path.exists() && !path.is_dir() && path.extension().is_none_or(|e| e != "fe") {
            return Err(format!(
                "`{}` is not a Ferro source file (expected a `.fe` extension)",
                path.display()
            ));
        }
        args.path = Some(path);
    }
    Ok(Request::Compile(args))
}

/// Prints `text` to stdout. If nobody reads it, as in `ferro --help | true`,
/// that is no error.
fn print(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}

fn install_ice_hook() {
    std::panic::set_hook(Box::new(|info| {
        eprintln!(
            "internal compiler error in {}: {info}",
            ferro_driver::current_stage()
        );
        eprintln!("note: this is a bug in ferro; please report it with the input program");
        std::process::exit(101);
    }));
}

fn main() -> ExitCode {
    install_ice_hook();
    let usage_error = |e: String| {
        eprintln!("error: {e}\n\n{USAGE}");
        ExitCode::from(2)
    };
    if std::env::args_os().nth(1).is_some_and(|a| a == "fmt") {
        return fmt::run(std::env::args_os().skip(2)).unwrap_or_else(usage_error);
    }
    let args = match parse_args() {
        Ok(Request::Compile(a)) => a,
        Ok(Request::Help) => {
            print(USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Request::Version) => {
            print(concat!("ferro ", env!("CARGO_PKG_VERSION"), "\n"));
            return ExitCode::SUCCESS;
        }
        Err(e) => return usage_error(e),
    };
    if args.command == "test" {
        return test::test(&args);
    }
    let path = args.path();
    let program = match args.all {
        true => Program::load_all(path),
        false => Program::load(path),
    };
    let program = match program {
        Ok(program) => program,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let mut timings = Timings::default();
    let code = run(&args, &program, &mut timings);
    if args.timings {
        eprint!("{}", timings.report());
    }
    code
}

fn run(args: &Args, program: &Program, timings: &mut Timings) -> ExitCode {
    let color = args.color.enabled(&std::io::stderr());
    if args.command == "check" {
        return match ferro_driver::check(program, timings) {
            Ok(fe) => {
                warn(&fe.warnings, program, color);
                ExitCode::SUCCESS
            }
            Err(diags) => report(&diags, error_count(&diags), program, color),
        };
    }
    let (out, temp) = if args.command == "build" {
        let out = match &args.out {
            Some(out) => out.clone(),
            None => PathBuf::from(&program.output),
        };
        let mut inputs = program.sources.files().iter();
        if inputs.any(|f| is_same_file(&out, Path::new(f.path.as_deref().unwrap_or(&f.name)))) {
            let out = out.display();
            eprintln!("error: the output path `{out}` is the input file");
            return ExitCode::from(1);
        }
        if args.out.is_none() && out.is_dir() {
            let out = out.display();
            eprintln!("error: cannot write `{out}`: it is a directory");
            eprintln!("note: `-o <path>` gives the executable another name");
            return ExitCode::from(1);
        }
        (out, None)
    } else {
        match ferro_driver::temp_dir("ferro-run") {
            Ok(dir) => (dir.join(&program.output), Some(dir)),
            Err(e) => {
                eprintln!("error: cannot create temporary directory: {e}");
                return ExitCode::from(1);
            }
        }
    };
    let code = match build(args, program, &out, timings) {
        Ok(warnings) => {
            warn(&warnings, program, color);
            if args.command == "run" {
                execute(&out, &args.program_args)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => build_failed(e, program, color),
    };
    if let Some(dir) = temp {
        interrupt::remove_dir(&dir);
    }
    code
}

/// Prints why `program` couldn't be built to stderr.
fn build_failed(error: BuildError, program: &Program, color: bool) -> ExitCode {
    match error {
        BuildError::Compile(diags) => report(&diags, error_count(&diags), program, color),
        BuildError::Io(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
        BuildError::CcFailed { cc, output } => {
            let output = match output.trim() {
                "" => "(the C compiler printed nothing)",
                text => text,
            };
            eprintln!(
                "internal compiler error in cc: the generated C failed to compile with `{cc}`\n{output}"
            );
            eprintln!(
                "note: if `--cc` or `$CC` names an unusual C compiler, that may be the cause; \
                 otherwise this is a bug in ferro"
            );
            ExitCode::from(101)
        }
    }
}

/// Compiles `program` to the executable `out`, and to C if `--emit=c` asks
/// for it. Returns the warnings.
fn build(
    args: &Args,
    program: &Program,
    out: &Path,
    timings: &mut Timings,
) -> Result<Vec<Diagnostic>, BuildError> {
    let compiled = ferro_driver::compile_to_c(program, args.release, timings);
    let compiled = compiled.map_err(BuildError::Compile)?;
    if args.emit_c {
        let path = format!("{}.c", program.output);
        std::fs::write(&path, &compiled.c)
            .map_err(|e| BuildError::Io(format!("cannot write `{path}`: {e}")))?;
    }
    ferro_driver::build_c(&compiled.c, out, &args.build_options(), timings)?;
    Ok(compiled.warnings)
}

/// Renders diagnostics for stderr, coloured if `color`.
fn render(diags: &[Diagnostic], sources: &SourceMap, color: bool) -> String {
    if color {
        ferro_driver::render_diagnostics_color(diags, sources)
    } else {
        ferro_driver::render_diagnostics(diags, sources)
    }
}

/// True if `out` is an existing file that is the file `input`, by any
/// name: the same path, a symbolic link or a hard link.
fn is_same_file(out: &Path, input: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (std::fs::metadata(out), std::fs::metadata(input)) {
            return (a.dev(), a.ino()) == (b.dev(), b.ino());
        }
    }
    match (out.canonicalize(), input.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Prints warnings from a successful compile to stderr.
fn warn(warnings: &[Diagnostic], program: &Program, color: bool) {
    if warnings.is_empty() {
        return;
    }
    eprint!("{}", render(warnings, &program.sources, color));
    eprintln!(
        "\nwarning: `{}` generated {} warning(s)",
        program.name,
        warnings.len()
    );
}

fn error_count(diags: &[Diagnostic]) -> usize {
    let errors = diags.iter().filter(|d| d.severity == Severity::Error);
    errors.count()
}

/// Prints a failed compile's diagnostics and summary line, which says that
/// there were `n` errors, to stderr.
fn report(diags: &[Diagnostic], n: usize, program: &Program, color: bool) -> ExitCode {
    report_as("compile", diags, n, &program.sources, &program.name, color)
}

/// The same for something else that failed: `could not <what>`.
fn report_as(
    what: &str,
    diags: &[Diagnostic],
    n: usize,
    sources: &SourceMap,
    name: &str,
    color: bool,
) -> ExitCode {
    eprint!("{}", render(diags, sources, color));
    let error = if color {
        "\x1b[1;31merror\x1b[0m"
    } else {
        "error"
    };
    eprintln!("\n{error}: could not {what} `{name}` due to {n} previous error(s)");
    ExitCode::from(1)
}

fn execute(program: &Path, args: &[OsString]) -> ExitCode {
    match Command::new(program).args(args).status() {
        Ok(status) => match status.code() {
            Some(c) => ExitCode::from(c as u8),
            None => {
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    if let Some(sig) = status.signal() {
                        return ExitCode::from(128u8.wrapping_add(sig as u8));
                    }
                }
                ExitCode::from(1)
            }
        },
        Err(e) => {
            eprintln!("error: cannot run `{}`: {e}", program.display());
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_colour_needs_a_terminal_and_no_no_color() {
        assert!(auto_color(true, None));
        assert!(auto_color(true, Some(OsStr::new(""))));
        assert!(!auto_color(true, Some(OsStr::new("1"))));
        assert!(!auto_color(false, None));
    }
}
