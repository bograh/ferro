//! Which files a program consists of, and reading them.

use std::path::Path;

use ferro_diag::{FileId, SourceFile, SourceMap, SourceTooLarge};
use ferro_syntax::ast::PackageId;

/// The source of a program.
#[derive(Debug)]
pub struct Program {
    /// What messages call it: the name of its file or directory.
    pub name: String,
    /// The name of its executable, and of its C file before the `.c`.
    pub output: String,
    pub sources: SourceMap,
    /// The files of each package, by `PackageId`.
    pub(crate) packages: Vec<Vec<FileId>>,
    /// Whether `check` reports that there is no `main`. A file is checked as
    /// a program of its own, but a directory can be a package for others.
    pub needs_main: bool,
    /// Whether it is compiled to run its tests, instead of `main`.
    pub testing: bool,
}

/// A program of one file. Panics if it has more than 4 GiB.
impl From<SourceFile> for Program {
    fn from(file: SourceFile) -> Program {
        let mut program = Program::of_file(&file.name);
        let added = program.add_package([file]);
        added.expect("a file of less than 4 GiB");
        program
    }
}

impl Program {
    /// The program that the file or directory `path` holds. All `.fe` files
    /// directly in a directory are one package, apart from tests, whose names
    /// end in `_test.fe`. The error is a message for the user.
    pub fn load(path: &Path) -> Result<Program, String> {
        Program::load_files(path, false)
    }

    /// The package in the directory `dir` with its tests, to run them.
    pub fn load_tests(dir: &Path) -> Result<Program, String> {
        Program::load_files(dir, true)
    }

    fn load_files(path: &Path, testing: bool) -> Result<Program, String> {
        let (mut program, files) = if path.is_dir() {
            let name = dir_name(path);
            let program = Program {
                needs_main: false,
                testing,
                ..Program::new(name)
            };
            let names = package_files(path, testing)?.into_iter();
            let files = names.map(|name| (path.join(&name), name)).collect();
            (program, files)
        } else {
            let name = lossy(path.file_name());
            (Program::of_file(&name), vec![(path.to_path_buf(), name)])
        };
        let mut sources = vec![];
        let mut size = 0;
        for (path, name) in files {
            let cannot_read = |e: std::io::Error| format!("cannot read `{}`: {e}", path.display());
            // Files that are too large aren't read into memory first.
            size += std::fs::metadata(&path).map_err(cannot_read)?.len();
            if size > u32::MAX as u64 {
                return Err(SourceTooLarge.to_string());
            }
            let text = std::fs::read_to_string(&path).map_err(cannot_read)?;
            let mut file = SourceFile::new(name, text);
            // The generated C's `#line` directives name the absolute path, so
            // a debugger finds the source from any directory.
            let absolute = std::fs::canonicalize(&path).ok();
            file.path = absolute.map(|p| p.to_string_lossy().into_owned());
            sources.push(file);
        }
        let added = program.add_package(sources);
        added.map_err(|e| e.to_string())?;
        Ok(program)
    }

    /// A program called `name`, still without packages.
    pub fn new(name: impl Into<String>) -> Program {
        let name = name.into();
        Program {
            output: name.clone(),
            name,
            sources: SourceMap::new(),
            packages: vec![],
            needs_main: true,
            testing: false,
        }
    }

    /// A program for the file `name`, without the file.
    fn of_file(name: &str) -> Program {
        Program {
            output: lossy(Path::new(name).file_stem()),
            ..Program::new(name)
        }
    }

    /// Adds a package of these files. The first one is the program's own,
    /// where `main` is looked for.
    pub fn add_package(
        &mut self,
        files: impl IntoIterator<Item = SourceFile>,
    ) -> Result<PackageId, SourceTooLarge> {
        let ids: Result<Vec<FileId>, _> = files.into_iter().map(|f| self.sources.add(f)).collect();
        self.packages.push(ids?);
        Ok(PackageId(self.packages.len() as u32 - 1))
    }
}

fn lossy(name: Option<&std::ffi::OsStr>) -> String {
    match name {
        Some(name) => name.to_string_lossy().into_owned(),
        None => "out".to_string(),
    }
}

/// The last part of the path of the directory `dir`, which `.` and `..`
/// don't say.
fn dir_name(dir: &Path) -> String {
    match dir.file_name() {
        Some(name) => lossy(Some(name)),
        None => {
            let absolute = std::fs::canonicalize(dir).unwrap_or_default();
            lossy(absolute.file_name())
        }
    }
}

/// Whether a file with this name is for `ferro test` only.
pub(crate) fn is_test_file(name: &str) -> bool {
    name.ends_with("_test.fe")
}

/// The names of the files of the package in `dir`, sorted, so that the order
/// of errors and of the generated C doesn't depend on the file system.
/// Hidden files are left out: editors put temporary ones next to the source.
/// Test files are too, unless `testing`.
fn package_files(dir: &Path, testing: bool) -> Result<Vec<String>, String> {
    let cannot_read = |e: std::io::Error| format!("cannot read `{}`: {e}", dir.display());
    let mut names = vec![];
    let mut tests = false;
    for entry in std::fs::read_dir(dir).map_err(cannot_read)? {
        let entry = entry.map_err(cannot_read)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".fe") || name.starts_with('.') || entry.path().is_dir() {
            continue;
        }
        if is_test_file(&name) && !testing {
            tests = true;
        } else {
            names.push(name);
        }
    }
    if names.is_empty() {
        let but = match tests {
            true => " other than tests (`_test.fe`)",
            false => "",
        };
        return Err(format!("no `.fe` files in `{}`{but}", dir.display()));
    }
    names.sort();
    Ok(names)
}
