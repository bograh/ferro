//! `ferro` command-line interface.

mod fmt;

use std::ffi::OsStr;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use ferro_diag::{Diagnostic, Severity, SourceFile};
use ferro_driver::{BuildError, BuildOptions, Timings};

const USAGE: &str = "\
usage: ferro <command> <file.fe> [options]
       ferro fmt [--check] [<file.fe> | <directory> | -]...

commands:
  run      compile and run the program
  build    compile to an executable
  check    report errors without compiling
  fmt      rewrite source files in the Ferro style: the given ones, or all
           in the current directory and below; `-` formats stdin to stdout

options:
  --release      optimize (-O2) and wrap on integer overflow
  --emit=c       also write the generated C to <name>.c
  --timings      print time spent in each compiler stage
  --cc=<path>    C compiler to use (default: $CC, tcc, cc)
  --check        with `fmt`: only list the files that would change
  --color=<when> colour diagnostics: auto, always or never (default: auto)
  -o <path>      output path for `build` (default: <name>)
";

struct Args {
    command: String,
    file: PathBuf,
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

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let command = it.next().ok_or("missing command")?;
    if !matches!(command.as_str(), "run" | "build" | "check") {
        return Err(format!("unknown command `{command}`"));
    }
    let mut args = Args {
        command,
        file: PathBuf::new(),
        release: false,
        emit_c: false,
        timings: false,
        cc: None,
        out: None,
        color: ColorChoice::Auto,
    };
    let mut file = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--release" => args.release = true,
            "--emit=c" => args.emit_c = true,
            "--timings" => args.timings = true,
            "-o" => {
                let path = it.next().filter(|p| !p.is_empty());
                args.out = Some(path.ok_or("`-o` needs a path")?.into());
            }
            _ if a.starts_with("--cc=") => args.cc = Some(a["--cc=".len()..].to_string()),
            _ if a.starts_with("--color=") => {
                args.color = ColorChoice::parse(&a["--color=".len()..])?;
            }
            _ if a.starts_with('-') => return Err(format!("unknown option `{a}`")),
            _ if file.is_none() => file = Some(PathBuf::from(a)),
            _ => return Err(format!("unexpected argument `{a}`")),
        }
    }
    args.file = file.ok_or("missing input file")?;
    if args.file.extension().is_none_or(|e| e != "fe") {
        return Err(format!(
            "`{}` is not a Ferro source file (expected a `.fe` extension)",
            args.file.display()
        ));
    }
    Ok(args)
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
        Ok(a) => a,
        Err(e) => return usage_error(e),
    };
    let text = match std::fs::read_to_string(&args.file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: cannot read `{}`: {e}", args.file.display());
            return ExitCode::from(1);
        }
    };
    let name = args
        .file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut file = SourceFile::new(name, text);
    // The generated C's `#line` directives name the absolute path, so a
    // debugger finds the source from any directory.
    file.path = std::fs::canonicalize(&args.file)
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let stem = args
        .file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or("out".into());
    let mut timings = Timings::default();
    let code = run(&args, &file, &stem, &mut timings);
    if args.timings {
        eprint!("{}", timings.report());
    }
    code
}

fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> ExitCode {
    let color = args.color.enabled();
    if args.command == "check" {
        return match ferro_driver::check(file, timings) {
            Ok(fe) => {
                warn(&fe.warnings, file, color);
                ExitCode::SUCCESS
            }
            Err(diags) => report(&diags, file, color),
        };
    }
    if args.emit_c {
        match ferro_driver::compile_to_c(file, args.release, &mut Timings::default()) {
            // Warnings are reported by the build below.
            Ok(compiled) => {
                if let Err(e) = std::fs::write(format!("{stem}.c"), compiled.c) {
                    eprintln!("error: cannot write `{stem}.c`: {e}");
                    return ExitCode::from(1);
                }
            }
            Err(diags) => return report(&diags, file, color),
        }
    }
    let opts = BuildOptions {
        release: args.release,
        sanitize: false,
        cc: args.cc.clone(),
    };
    let (out, temp) = match (&args.command[..], &args.out) {
        ("build", Some(o)) if is_same_file(o, &args.file) => {
            eprintln!("error: the output path `{}` is the input file", o.display());
            return ExitCode::from(1);
        }
        ("build", Some(o)) => (o.clone(), None),
        ("build", None) => (PathBuf::from(stem), None),
        _ => match ferro_driver::temp_dir("ferro-run") {
            Ok(dir) => (dir.join(stem), Some(dir)),
            Err(e) => {
                eprintln!("error: cannot create temporary directory: {e}");
                return ExitCode::from(1);
            }
        },
    };
    let code = match ferro_driver::build_executable(file, &out, &opts, timings) {
        Ok(warnings) => {
            warn(&warnings, file, color);
            if args.command == "run" {
                execute(&out)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(BuildError::Compile(diags)) => report(&diags, file, color),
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

/// Renders diagnostics for stderr, coloured if `color`.
fn render(diags: &[Diagnostic], file: &SourceFile, color: bool) -> String {
    if color {
        ferro_driver::render_diagnostics_color(diags, file)
    } else {
        ferro_driver::render_diagnostics(diags, file)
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
fn warn(warnings: &[Diagnostic], file: &SourceFile, color: bool) {
    if warnings.is_empty() {
        return;
    }
    eprint!("{}", render(warnings, file, color));
    eprintln!(
        "\nwarning: `{}` generated {} warning(s)",
        file.name,
        warnings.len()
    );
}

/// Prints a failed compile's diagnostics and summary line to stderr.
fn report(diags: &[Diagnostic], file: &SourceFile, color: bool) -> ExitCode {
    report_as("compile", diags, file, color)
}

/// The same for something else that failed: `could not <what>`.
fn report_as(what: &str, diags: &[Diagnostic], file: &SourceFile, color: bool) -> ExitCode {
    eprint!("{}", render(diags, file, color));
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
        "\n{error}: could not {what} `{}` due to {n} previous error(s)",
        file.name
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
