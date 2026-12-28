//! A program: its source files, sorted into packages. Reading them from disk
//! is in `load`.

use std::path::Path;
use std::sync::Mutex;

use ferro_diag::{Diagnostic, FileId, SourceFile, SourceMap, SourceTooLarge};
use ferro_syntax::ast::PackageId;

use crate::load::Parsed;

/// The source of a program.
#[derive(Debug)]
pub struct Program {
    /// What messages call it: the name of its file or directory, or of its
    /// module.
    pub name: String,
    /// The name of its executable, and of its C file before the `.c`.
    pub output: String,
    pub sources: SourceMap,
    /// By `PackageId`.
    pub(crate) packages: Vec<Package>,
    /// Whether `check` reports that there is no `main`. A file is checked as
    /// a program of its own, but a directory can be a package for others.
    pub needs_main: bool,
    /// Whether it is compiled to run its tests, instead of `main`.
    pub testing: bool,
    /// What is wrong with the imports: E0502 and E0503.
    pub(crate) import_errors: Vec<Diagnostic>,
    /// The syntax tree, which loading the program made to find the imports.
    /// The first check takes it, and later ones parse again.
    pub(crate) parsed: Mutex<Option<Parsed>>,
}

/// A directory of the program, or a file on its own.
#[derive(Debug)]
pub(crate) struct Package {
    /// As in an import: `app.text`. Empty if nothing can import it.
    pub(crate) path: String,
    pub(crate) files: Vec<FileId>,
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
            import_errors: vec![],
            parsed: Mutex::new(None),
        }
    }

    /// A program for the file `name`, without the file.
    pub(crate) fn of_file(name: &str) -> Program {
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
        self.add_package_at(String::new(), files)
    }

    /// `add_package` for the one that others import as `path`.
    pub(crate) fn add_package_at(
        &mut self,
        path: String,
        files: impl IntoIterator<Item = SourceFile>,
    ) -> Result<PackageId, SourceTooLarge> {
        let ids: Result<Vec<FileId>, _> = files.into_iter().map(|f| self.sources.add(f)).collect();
        self.packages.push(Package { path, files: ids? });
        Ok(PackageId(self.packages.len() as u32 - 1))
    }
}

pub(crate) fn lossy(name: Option<&std::ffi::OsStr>) -> String {
    match name {
        Some(name) => name.to_string_lossy().into_owned(),
        None => "out".to_string(),
    }
}

/// Whether a file with this name is for `ferro test` only.
pub(crate) fn is_test_file(name: &str) -> bool {
    name.ends_with("_test.fe")
}
