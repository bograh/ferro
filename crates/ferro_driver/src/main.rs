//! `ferro` command-line interface.

use std::ffi::OsStr;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use ferro_diag::{Diagnostic, Severity, SourceMap};
use ferro_driver::{BuildError, BuildOptions, LoadOptions, Program, Timings};

const USAGE: &str = "\
usage: ferro <command> [path] [options]

The path is a `.fe` file, or a directory whose `.fe` files are one package.
Without one, it is the current directory. The packages that it imports are
found from the `ferro.mod` in its directory or above.

commands:
  run      compile and run the program
  build    compile to an executable
  check    report errors without compiling

options:
  --timings      print time spent in each compiler stage
  --color=<when> colour diagnostics: auto, always or never (default: auto)

option for `check`:
  --all          check every package of the module

options for `run` and `build`:
  --release      optimize (-O2) and wrap on integer overflow
  --emit=c       also write the generated C to <name>.c
  --cc=<path>    C compiler to use (default: $CC, tcc, cc)
  -o <path>      output path, only for `build` (default: <name>)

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
    path: PathBuf,
    all: bool,
    release: bool,
    emit_c: bool,
    timings: bool,
    cc: Option<String>,
    out: Option<PathBuf>,
    color: ColorChoice,
}

/// When to colour diagnostics, from `--color`.
#[derive(Clone, Copy)]
enum ColorChoice {
    /// Colour when stderr is a terminal and `NO_COLOR` is unset or empty.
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

    /// Whether to colour what we print to stderr.
    fn enabled(self) -> bool {
        match self {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => auto_color(
                std::io::stderr().is_terminal(),
                std::env::var_os("NO_COLOR").as_deref(),
            ),
        }
    }
}

/// What `--color=auto` does, given whether stderr is a terminal and the
/// value of `NO_COLOR`.
fn auto_color(is_tty: bool, no_color: Option<&OsStr>) -> bool {
    is_tty && no_color.is_none_or(|v| v.is_empty())
}

fn parse_args() -> Result<Request, String> {
    let mut it = std::env::args().skip(1);
    let command = it.next().ok_or("missing command")?;
    match command.as_str() {
        "run" | "build" | "check" => {}
        "help" | "--help" | "-h" => return Ok(Request::Help),
        "--version" | "-V" => return Ok(Request::Version),
        _ => return Err(format!("unknown command `{command}`")),
    }
    // An option that does nothing would leave the user looking for its effect.
    let only_for = |option: &str, commands: &[&str]| match commands.contains(&&*command) {
        true => Ok(()),
        false => {
            let commands: Vec<String> = commands.iter().map(|c| format!("`{c}`")).collect();
            let commands = commands.join(" and ");
            Err(format!("`{option}` only applies to {commands}"))
        }
    };
    let compiling = ["run", "build"];
    let mut args = Args {
        command: command.clone(),
        path: PathBuf::from("."),
        all: false,
        release: false,
        emit_c: false,
        timings: false,
        cc: None,
        out: None,
        color: ColorChoice::Auto,
    };
    let mut path = None;
    while let Some(a) = it.next() {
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
                only_for("--emit=c", &compiling)?;
                args.emit_c = true;
            }
            "--timings" => args.timings = true,
            "-o" => {
                only_for("-o", &["build"])?;
                let path = it.next().filter(|p| !p.is_empty());
                args.out = Some(path.ok_or("`-o` needs a path")?.into());
            }
            _ if a.starts_with("--cc=") => {
                only_for("--cc", &compiling)?;
                args.cc = Some(a["--cc=".len()..].to_string());
            }
            _ if a.starts_with("--color=") => {
                args.color = ColorChoice::parse(&a["--color=".len()..])?;
            }
            _ if a.starts_with('-') => return Err(format!("unknown option `{a}`")),
            _ if path.is_none() => path = Some(PathBuf::from(a)),
            _ => return Err(format!("unexpected argument `{a}`")),
        }
    }
    if let Some(path) = path {
        if path.exists() && !path.is_dir() && path.extension().is_none_or(|e| e != "fe") {
            return Err(format!(
                "`{}` is not a Ferro source file (expected a `.fe` extension)",
                path.display()
            ));
        }
        args.path = path;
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
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let options = LoadOptions {
        all: args.all,
        ..LoadOptions::default()
    };
    let program = match Program::load_with(&args.path, options) {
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
    let color = args.color.enabled();
    if args.command == "check" {
        return match ferro_driver::check(program, timings) {
            Ok(fe) => {
                warn(&fe.warnings, program, color);
                ExitCode::SUCCESS
            }
            Err(diags) => report(&diags, program, color),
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
                execute(&out)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(BuildError::Compile(diags)) => report(&diags, program, color),
        Err(BuildError::Io(e)) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
        Err(BuildError::CcFailed { cc, stderr }) => {
            let stderr = match stderr.trim() {
                "" => "(the C compiler printed nothing)",
                text => text,
            };
            eprintln!(
                "internal compiler error in cc: the generated C failed to compile with `{cc}`\n{stderr}"
            );
            eprintln!(
                "note: if `--cc` or `$CC` names an unusual C compiler, that may be the cause; \
                 otherwise this is a bug in ferro"
            );
            ExitCode::from(101)
        }
    };
    if let Some(dir) = temp {
        let _ = std::fs::remove_dir_all(dir);
    }
    code
}

/// Compiles `program` to the executable `out`, and to C if `--emit=c` asks
/// for it. Returns the warnings.
fn build(
    args: &Args,
    program: &Program,
    out: &Path,
    timings: &mut Timings,
) -> Result<Vec<Diagnostic>, BuildError> {
    let opts = BuildOptions {
        release: args.release,
        sanitize: false,
        cc: args.cc.clone(),
    };
    let compiled = ferro_driver::compile_to_c(program, args.release, timings);
    let compiled = compiled.map_err(BuildError::Compile)?;
    if args.emit_c {
        let path = format!("{}.c", program.output);
        std::fs::write(&path, &compiled.c)
            .map_err(|e| BuildError::Io(format!("cannot write `{path}`: {e}")))?;
    }
    ferro_driver::build_c(&compiled.c, out, &opts, timings)?;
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

/// Prints a failed compile's diagnostics and summary line to stderr.
fn report(diags: &[Diagnostic], program: &Program, color: bool) -> ExitCode {
    eprint!("{}", render(diags, &program.sources, color));
    let n = diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let error = if color {
        "\x1b[1;31merror\x1b[0m"
    } else {
        "error"
    };
    eprintln!(
        "\n{error}: could not compile `{}` due to {n} previous error(s)",
        program.name
    );
    ExitCode::from(1)
}

fn execute(program: &Path) -> ExitCode {
    match Command::new(program).status() {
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
