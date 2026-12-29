//! `ferro fmt`: finds the source files, and writes back those that change.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ferro_diag::SourceFile;
use ferro_driver::FormatError;

use crate::{ColorChoice, error_count, report_as};

/// The name of standard input in messages.
const STDIN: &str = "<stdin>";

struct Args {
    check: bool,
    color: ColorChoice,
    paths: Vec<PathBuf>,
}

/// What came of the files so far. The exit status tells the worst.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Fine,
    /// A file isn't in the style (`--check`), has syntax errors, or can't
    /// be read or written.
    Failed,
    /// The formatter has a bug.
    Internal,
}

/// Runs `ferro fmt` with the arguments after `fmt`. `Err` is a mistake in
/// them; then nothing has been written.
pub fn run(args: impl Iterator<Item = OsString>) -> Result<ExitCode, String> {
    let args = parse_args(args)?;
    let outcome = if args.paths == [Path::new("-")] {
        stdin(&args)
    } else {
        files(&args)?
    };
    Ok(ExitCode::from(match outcome {
        Outcome::Fine => 0,
        Outcome::Failed => 1,
        Outcome::Internal => 101,
    }))
}

fn parse_args(list: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut args = Args {
        check: false,
        color: ColorChoice::Auto,
        paths: vec![],
    };
    for arg in list {
        match arg.to_str() {
            Some("--check") => args.check = true,
            Some(a) if a.starts_with("--color=") => {
                args.color = ColorChoice::parse(&a["--color=".len()..])?;
            }
            Some(a) if a.starts_with('-') && a != "-" => {
                return Err(format!("unknown option `{a}`"));
            }
            _ => args.paths.push(arg.into()),
        }
    }
    if args.paths.is_empty() {
        args.paths.push(".".into());
    } else if args.paths.len() > 1 && args.paths.iter().any(|p| p == Path::new("-")) {
        return Err("`-` can't be used with other files".to_string());
    }
    Ok(args)
}

/// Formats standard input to standard output. After an error there is no
/// output, so an editor doesn't lose the text.
fn stdin(args: &Args) -> Outcome {
    let mut text = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut text) {
        eprintln!("error: cannot read standard input: {e}");
        return Outcome::Failed;
    }
    match format(Path::new(STDIN), &text, args) {
        Ok(new) if !args.check => print(&new),
        Ok(new) if new == text => Outcome::Fine,
        Ok(_) => print(&format!("{STDIN}\n")).max(Outcome::Failed),
        Err(outcome) => outcome,
    }
}

fn files(args: &Args) -> Result<Outcome, String> {
    let mut found = Found {
        files: vec![],
        outcome: Outcome::Fine,
    };
    for path in &args.paths {
        if path.is_dir() {
            found.directory(path);
        } else if is_source(path) {
            found.files.push(path.clone());
        } else {
            return Err(format!(
                "`{}` is not a Ferro source file (expected a `.fe` extension)",
                path.display()
            ));
        }
    }
    let mut outcome = found.outcome;
    let mut seen = std::collections::HashSet::new();
    for path in &found.files {
        // Without its links, a file is found only once, and writing it
        // doesn't replace a link.
        let result = match path.canonicalize() {
            Ok(target) if !seen.insert(target.clone()) => continue,
            Ok(target) => file(path, &target, args),
            Err(e) => cannot("read", path, &e),
        };
        outcome = outcome.max(result);
    }
    Ok(outcome)
}

/// Formats the file at `target`, which the user knows as `path`.
fn file(path: &Path, target: &Path, args: &Args) -> Outcome {
    let text = match std::fs::read_to_string(target) {
        Ok(text) => text,
        Err(e) => return cannot("read", path, &e),
    };
    match format(path, &text, args) {
        Ok(new) if new == text => Outcome::Fine,
        Ok(_) if args.check => print(&format!("{}\n", path.display())).max(Outcome::Failed),
        Ok(new) => match replace(target, &new) {
            Ok(()) => Outcome::Fine,
            Err(e) => cannot("write", path, &e),
        },
        Err(outcome) => outcome,
    }
}

/// The formatted text, or what went wrong, which is reported by then.
fn format(path: &Path, text: &str, args: &Args) -> Result<String, Outcome> {
    ferro_driver::format(text).map_err(|e| match e {
        FormatError::Syntax(diags) => {
            let name = path.to_string_lossy();
            let sources = SourceFile::new(&*name, text).into();
            let color = args.color.enabled(&std::io::stderr());
            let _ = report_as("format", &diags, error_count(&diags), &sources, &name, color);
            Outcome::Failed
        }
        FormatError::Internal(e) => {
            eprintln!(
                "internal compiler error in format: `{}`: {e}",
                path.display()
            );
            eprintln!(
                "note: this is a bug in ferro; please report it with the file, which was left as it is"
            );
            Outcome::Internal
        }
    })
}

/// Writes `text` to the file at `path` by putting a new file in its place,
/// so that there is a whole file at any time, whatever happens.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    // The rename would also replace a file that can't be written.
    OpenOptions::new().write(true).open(path)?;
    let permissions = std::fs::metadata(path)?.permissions();
    let temp = path.with_file_name(format!(".ferro-fmt-{}", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|()| file.set_permissions(permissions))
        .and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// `println!` panics if nobody reads the output any more.
fn print(text: &str) -> Outcome {
    let mut out = std::io::stdout();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Outcome::Fine,
        Err(e) => {
            eprintln!("error: cannot write to standard output: {e}");
            Outcome::Failed
        }
    }
}

fn cannot(what: &str, path: &Path, e: &std::io::Error) -> Outcome {
    eprintln!("error: cannot {what} `{}`: {e}", path.display());
    Outcome::Failed
}

fn is_source(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "fe")
}

/// The source files found so far, and whether a directory was unreadable.
struct Found {
    files: Vec<PathBuf>,
    outcome: Outcome,
}

impl Found {
    /// Adds the files in `dir` and below, in the order of their names.
    /// Directories that start with `.` or `_` are left out, and so are
    /// links to directories, which could lead back up. Hidden files are
    /// often an editor's own.
    fn directory(&mut self, dir: &Path) {
        let entries = std::fs::read_dir(dir).and_then(|d| d.collect::<Result<Vec<_>, _>>());
        let mut entries = match entries {
            Ok(entries) => entries,
            Err(e) => {
                self.outcome = cannot("read", dir, &e);
                return;
            }
        };
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name();
            let start = name.as_encoded_bytes()[0];
            // `./a.fe` is just `a.fe`.
            let path = match dir == Path::new(".") {
                true => PathBuf::from(&name),
                false => entry.path(),
            };
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if is_dir && start != b'.' && start != b'_' {
                self.directory(&path);
            } else if !is_dir && start != b'.' && is_source(&path) {
                // Reading a pipe would wait for ever. A link to nothing is
                // reported later.
                if std::fs::metadata(&path).map_or(true, |m| m.is_file()) {
                    self.files.push(path);
                }
            }
        }
    }
}
