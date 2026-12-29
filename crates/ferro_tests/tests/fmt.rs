//! The examples, the run tests and the programs on the website are in the
//! style of `ferro fmt`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ferro_diag::SourceFile;
use ferro_driver::Timings;

/// The files that stay as they were written. `tests/fail` isn't formatted at
/// all: each error there is expected on a certain line.
const EXCEPTIONS: &[(&str, &str)] = &[
    ("tests/run/assert_places.fe", MOVES),
    ("tests/run/closure_exits.fe", MOVES),
    ("tests/run/fn_recursive_types.fe", MOVES),
    ("tests/run/generic_mix.fe", MOVES),
    ("tests/run/generic_never.fe", MOVES),
    ("tests/run/trait_never.fe", MOVES),
];

const MOVES: &str = "formatting moves the panic whose position it expects";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The files that this is about, by their path in the repository.
fn files() -> Vec<String> {
    let mut files = vec![];
    let mut dirs: Vec<String> = ["examples", "tests/run", "web/src/snippets"]
        .map(String::from)
        .into();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(root().join(&dir)).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let path = format!("{dir}/{name}");
            if entry.file_type().unwrap().is_dir() {
                dirs.push(path);
            } else if name.ends_with(".fe") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn read(file: &str) -> String {
    std::fs::read_to_string(root().join(file)).unwrap()
}

fn format(file: &str, text: &str) -> String {
    ferro_driver::format(text).unwrap_or_else(|e| panic!("{file}: {e:?}"))
}

#[test]
fn everything_is_formatted() {
    let files = files();
    let mut wrong = vec![];
    for (file, reason) in EXCEPTIONS {
        if !files.iter().any(|f| f == file) {
            wrong.push(format!(
                "{file} is an exception ({reason}), but isn't there"
            ));
        }
    }
    for file in &files {
        let text = read(file);
        let formatted = format(file, &text) == text;
        let exception = EXCEPTIONS.iter().any(|(f, _)| f == file);
        if formatted && exception {
            wrong.push(format!("{file} is formatted, so it needs no exception"));
        } else if !formatted && !exception {
            wrong.push(format!("{file} isn't formatted: run `ferro fmt {file}`"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The code in the guide is formatted too: whole files, and statements that
/// could stand in a function. What the parser doesn't accept, such as `{ ... }`,
/// can't be. The chapter on formatting shows code before and after it.
#[test]
fn the_guide_is_formatted() {
    let mut blocks = 0;
    let mut wrong = vec![];
    let dir = "web/src/content/docs/docs";
    for entry in std::fs::read_dir(root().join(dir)).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.starts_with("22-") {
            continue;
        }
        let text = read(&format!("{dir}/{name}"));
        for block in text.split("\n```ferro\n").skip(1) {
            let code = &block[..block.find("```").unwrap()];
            let formatted = ferro_driver::format(code).or_else(|_| {
                let body = ferro_driver::format(&format!("fn f() {{\n{code}}}\n"))?;
                let lines = body.lines().skip(1);
                let lines = lines.map(|l| l.strip_prefix("    ").unwrap_or(l));
                let body = lines.collect::<Vec<_>>().join("\n");
                Ok::<_, ferro_driver::FormatError>(body.trim_end_matches('}').to_string())
            });
            let Ok(formatted) = formatted else { continue };
            blocks += 1;
            if formatted != code {
                wrong.push(format!("{name}, a block that should be:\n{formatted}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(blocks > 150, "only {blocks} blocks");
}

/// The C for a program, without the positions of the source in it. `None`
/// if it has errors.
fn c_without_positions(file: &str, text: &str) -> Option<String> {
    let name = Path::new(file).file_name().unwrap().to_str().unwrap();
    let source = SourceFile::new(name, text);
    let c = ferro_driver::compile_to_c(&source.into(), false, &mut Timings::default()).ok()?;
    let mut lines = vec![];
    for line in c.c.lines().filter(|l| !l.starts_with("#line")) {
        // `a.fe:3:14` becomes `a.fe`.
        let mut parts = line.split(name);
        let mut kept = parts.next().unwrap().to_string();
        for part in parts {
            kept.push_str(name);
            kept.push_str(part.trim_start_matches(|c: char| c == ':' || c.is_ascii_digit()));
        }
        lines.push(kept);
    }
    Some(lines.join("\n"))
}

/// Formatting changes nothing but positions in the generated C. The files
/// are formatted already, so their lines are first put in disorder.
#[test]
fn formatting_keeps_the_generated_c() {
    let files = files();
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut programs = 0;
        while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            programs += usize::from(keeps_the_generated_c(file));
        }
        programs
    };
    let programs: usize = std::thread::scope(|scope| {
        let workers = [(); 4].map(|()| scope.spawn(worker));
        workers.into_iter().map(|w| w.join().unwrap()).sum()
    });
    assert!(programs > 150, "only {programs} programs");
}

/// `false`: the file has errors, or imports packages, so it isn't a program
/// on its own.
fn keeps_the_generated_c(file: &str) -> bool {
    let text = read(file);
    let Some(c) = c_without_positions(file, &text) else {
        return false;
    };
    // A string can have line breaks in it, but not in these files.
    let untidy: Vec<&str> = text.lines().map(|l| l.trim()).collect();
    let untidy = format!("\n\n{}", untidy.join(" \n"));
    for text in [&text, &untidy] {
        let new = c_without_positions(file, &format(file, text));
        assert!(new.as_ref() == Some(&c), "{file}: the C is different");
    }
    true
}
