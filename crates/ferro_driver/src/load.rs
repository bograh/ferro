//! Reading a program from disk: the module it belongs to (`ferro.mod`), its
//! packages, and the packages that those import, until there are none left.
//!
//! A package can't be found without knowing the imports, so this also makes
//! the syntax tree.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ferro_diag::{Diagnostic, Diagnostics, SourceFile, SourceTooLarge, Span};
use ferro_syntax::Interner;
use ferro_syntax::ast::{Import, Item, Module, PackageId};
use ferro_syntax::token::TokenKind;

use crate::program::{Program, is_test_file, lossy};
use crate::{on_compiler_stack, set_stage};

/// The name of the file at the root of a module.
const MOD_FILE: &str = "ferro.mod";

/// The syntax tree of a program.
#[derive(Debug)]
pub(crate) struct Parsed {
    pub(crate) module: Module,
    pub(crate) interner: Interner,
    pub(crate) diags: Diagnostics,
    /// How long parsing took, for `--timings`.
    pub(crate) time: Duration,
}

impl Program {
    /// The program that the file or directory `path` holds, with everything
    /// it imports. All `.fe` files directly in a directory are one package,
    /// apart from tests, whose names end in `_test.fe`. The error is a
    /// message for the user; what is wrong with an import is reported by
    /// `check`.
    pub fn load(path: &Path) -> Result<Program, String> {
        on_compiler_stack(|| {
            let mut loader = Loader::new(path)?;
            match path.is_dir() {
                true => loader.add_directory(path, false)?,
                false => loader.add_single_file(path)?,
            }
            loader.finish()
        })
    }

    /// The package in the directory `dir` with its tests, to run them. The
    /// packages that it imports go without theirs.
    pub fn load_tests(dir: &Path) -> Result<Program, String> {
        on_compiler_stack(|| {
            let mut loader = Loader::new(dir)?;
            loader.add_directory(dir, true)?;
            loader.program.testing = true;
            loader.finish()
        })
    }

    /// Every package of the module that `path` is in, to check them. They
    /// don't make one program, so it can't be compiled.
    pub fn load_all(path: &Path) -> Result<Program, String> {
        on_compiler_stack(|| {
            let mut loader = Loader::new(path)?;
            loader.add_module(path)?;
            loader.finish()
        })
    }
}

/// The directory and the path of each package of the module that `path` is
/// in, also of those that only have tests. `None` if it isn't in a module.
pub fn module_packages(path: &Path) -> Result<Option<Vec<(PathBuf, String)>>, String> {
    let Some(root) = Loader::new(path)?.root else {
        return Ok(None);
    };
    let mut packages = vec![];
    for dir in package_dirs(&root.dir)? {
        let (names, _) = package_files(&dir, true)?;
        if !names.is_empty() {
            let path = root.path_of(&dir);
            packages.push((dir, path));
        }
    }
    Ok(Some(packages))
}

/// What the package in the directory `dir` is called: its path, or outside of
/// a module the name of the directory.
pub fn package_name(dir: &Path) -> Result<String, String> {
    Ok(Loader::new(dir)?.package_name(dir))
}

/// The syntax tree of `program`, with its imports pointing to its packages.
pub(crate) fn parse(program: &Program) -> Parsed {
    let kept = program.parsed.lock().map(|mut parsed| parsed.take());
    if let Ok(Some(parsed)) = kept {
        return parsed;
    }
    let mut parser = Parser::default();
    for package in 0..program.packages.len() {
        parser.package(program, package);
    }
    let by_path = |(i, p): (usize, &crate::program::Package)| (p.path.clone(), PackageId(i as u32));
    let known: HashMap<String, PackageId> =
        program.packages.iter().enumerate().map(by_path).collect();
    for i in 0..parser.module.imports.len() {
        let path = import_path(&parser.module.imports[i], &parser.interner);
        let import = &mut parser.module.imports[i];
        import.target = known.get(&path).copied();
        // For a program that wasn't loaded from disk, nothing else reports
        // this, and what follows relies on an error.
        if import.target.is_none() && !import.incomplete && program.import_errors.is_empty() {
            let error = Diagnostic::error("E0502", format!("there is no package `{path}`"));
            parser.diags.push(error.primary(import.span, "not found"));
        }
    }
    parser.finish(program)
}

// ----- parsing -----------------------------------------------------------

#[derive(Default)]
struct Parser {
    module: Module,
    interner: Interner,
    diags: Diagnostics,
    time: Duration,
}

impl Parser {
    /// Parses the files of a package.
    fn package(&mut self, program: &Program, index: usize) {
        set_stage("parse");
        let start = Instant::now();
        for &file in &program.packages[index].files {
            ferro_syntax::parse_into(
                &mut self.module,
                PackageId(index as u32),
                program.sources.file(file),
                &mut self.interner,
                &mut self.diags,
            );
        }
        self.time += start.elapsed();
    }

    fn finish(mut self, program: &Program) -> Parsed {
        let paths = program.packages.iter().map(|p| p.path.clone());
        self.module.packages = paths.collect();
        for d in &program.import_errors {
            self.diags.push(d.clone());
        }
        Parsed {
            module: self.module,
            interner: self.interner,
            diags: self.diags,
            time: self.time,
        }
    }
}

/// The path of `import`: `app.text`.
fn import_path(import: &Import, interner: &Interner) -> String {
    let parts: Vec<&str> = import.path.iter().map(|p| interner.get(p.sym)).collect();
    parts.join(".")
}

// ----- the module --------------------------------------------------------

/// The module that a program is in.
struct ModuleRoot {
    dir: PathBuf,
    name: String,
}

impl ModuleRoot {
    /// The nearest `ferro.mod` in `dir`, an absolute path, or above it.
    fn above(dir: &Path) -> Result<Option<ModuleRoot>, String> {
        for dir in dir.ancestors() {
            let file = dir.join(MOD_FILE);
            if file.is_file() {
                let text = std::fs::read_to_string(&file)
                    .map_err(|e| format!("cannot read `{}`: {e}", file.display()))?;
                let name = module_name(&text)
                    .map_err(|(line, e)| format!("{}:{line}: {e}", file.display()))?;
                let dir = dir.to_path_buf();
                return Ok(Some(ModuleRoot { dir, name }));
            }
        }
        Ok(None)
    }

    /// The names of the directories from the root down to `dir`.
    fn parts_to(&self, dir: &Path) -> Vec<String> {
        let below = dir.strip_prefix(&self.dir).unwrap_or(Path::new(""));
        below.iter().map(|part| lossy(Some(part))).collect()
    }

    /// The path of the package in `dir`.
    fn path_of(&self, dir: &Path) -> String {
        let mut path = self.name.clone();
        for part in self.parts_to(dir) {
            path.push('.');
            path.push_str(&part);
        }
        path
    }
}

/// The name in the text of a `ferro.mod`, whose one line is `module name`.
/// The error has the number of the line it is on.
fn module_name(text: &str) -> Result<String, (usize, String)> {
    let mut name = None;
    let mut last = 1;
    for (i, line) in text.lines().enumerate() {
        let line = line.split("//").next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        last = i + 1;
        let found = match line.split_whitespace().collect::<Vec<_>>()[..] {
            ["module", found] => found,
            _ => return Err((last, format!("expected `module <name>`, found `{line}`"))),
        };
        if name.is_some() {
            return Err((last, "the module has a name already".to_string()));
        }
        if found == "std" {
            return Err((last, "no module can be called `std`".to_string()));
        }
        if !is_package_name(found) {
            let hint = "it needs letters, digits and `_`, and can't start with a digit or `_`";
            return Err((
                last,
                format!("`{found}` can't be the name of a module: {hint}"),
            ));
        }
        name = Some(found.to_string());
    }
    name.ok_or_else(|| (last, "expected a line `module <name>`".to_string()))
}

/// Whether an import can name a module or directory called `name`.
fn is_package_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && TokenKind::keyword(name).is_none()
}

// ----- files -------------------------------------------------------------

/// The names of the files of the package in `dir`, sorted, so that the order
/// of errors and of the generated C doesn't depend on the file system.
/// Hidden files are left out: editors put temporary ones next to the source.
/// Also tells whether tests were left out.
fn package_files(dir: &Path, tests: bool) -> Result<(Vec<String>, bool), String> {
    let cannot_read = |e: std::io::Error| format!("cannot read `{}`: {e}", dir.display());
    let mut names = vec![];
    let mut left_out = false;
    for entry in std::fs::read_dir(dir).map_err(cannot_read)? {
        let entry = entry.map_err(cannot_read)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".fe") || name.starts_with('.') || entry.path().is_dir() {
            continue;
        }
        if is_test_file(&name) && !tests {
            left_out = true;
        } else {
            names.push(name);
        }
    }
    names.sort();
    Ok((names, left_out))
}

/// The directories in `root` and below it, sorted, that can be packages of
/// the module at `root`. Links to directories aren't followed.
fn package_dirs(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = BTreeSet::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let cannot_read = |e: std::io::Error| format!("cannot read `{}`: {e}", dir.display());
        for entry in std::fs::read_dir(&dir).map_err(cannot_read)? {
            let entry = entry.map_err(cannot_read)?;
            let below = entry.path();
            let name = lossy(Some(&entry.file_name()));
            if entry.file_type().map_err(cannot_read)?.is_dir()
                && !name.starts_with(['.', '_'])
                && !below.join(MOD_FILE).is_file()
            {
                todo.push(below);
            }
        }
        found.insert(dir);
    }
    Ok(found.into_iter().collect())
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

// ----- loading -----------------------------------------------------------

struct Loader {
    program: Program,
    parser: Parser,
    root: Option<ModuleRoot>,
    /// The directory of the path that is loaded, as an absolute path.
    dir: Option<PathBuf>,
    /// The size of all files so far.
    size: u64,
    /// The packages that were asked for or imported, by their paths, or why
    /// an import of them is wrong.
    found: HashMap<String, Result<PackageId, Problem>>,
}

/// What is wrong with an import (E0503).
#[derive(Clone)]
struct Problem {
    msg: String,
    label: &'static str,
    hint: Option<String>,
}

impl Problem {
    fn new(msg: String, label: &'static str) -> Problem {
        Problem {
            msg,
            label,
            hint: None,
        }
    }

    fn hint(self, hint: impl Into<String>) -> Problem {
        Problem {
            hint: Some(hint.into()),
            ..self
        }
    }
}

impl Loader {
    /// Finds the module that `path` is in.
    fn new(path: &Path) -> Result<Loader, String> {
        let dir = match path.is_dir() {
            true => Some(path),
            false => path.parent().map(|dir| match dir.as_os_str().is_empty() {
                true => Path::new("."),
                false => dir,
            }),
        };
        // A path that can't be read is reported when its files are.
        let dir = dir.and_then(|dir| std::fs::canonicalize(dir).ok());
        let root = match &dir {
            Some(dir) => ModuleRoot::above(dir)?,
            None => None,
        };
        Ok(Loader {
            program: Program::new(""),
            parser: Parser::default(),
            root,
            dir,
            size: 0,
            found: HashMap::new(),
        })
    }

    /// What the package in the directory `path`, which this loads, is called.
    fn package_name(&self, path: &Path) -> String {
        match (&self.root, &self.dir) {
            (Some(root), Some(dir)) => root.path_of(dir),
            _ => dir_name(path),
        }
    }

    /// The program, once its own packages have been added.
    fn finish(mut self) -> Result<Program, String> {
        self.follow_imports()?;
        self.report_main();
        self.report_circles();
        let parsed = self.parser.finish(&self.program);
        self.program.parsed = Some(parsed).into();
        Ok(self.program)
    }

    // ----- what is asked for ---------------------------------------------

    /// The package in the directory `path`.
    fn add_directory(&mut self, path: &Path, tests: bool) -> Result<(), String> {
        let (names, left_out) = package_files(path, tests)?;
        if names.is_empty() {
            let but = match left_out {
                true => " other than tests (`_test.fe`)",
                false => "",
            };
            return Err(format!("no `.fe` files in `{}`{but}", path.display()));
        }
        let output = match (&self.root, &self.dir) {
            (Some(root), Some(dir)) if root.dir == *dir => root.name.clone(),
            _ => dir_name(path),
        };
        self.program = Program {
            output,
            needs_main: false,
            ..Program::new(self.package_name(path))
        };
        match (&self.root, &self.dir) {
            (Some(_), Some(dir)) => self.add_package(&dir.clone(), names)?,
            _ => {
                let files = names.into_iter().map(|name| (path.join(&name), name));
                self.add_files(String::new(), files.collect())?
            }
        };
        Ok(())
    }

    /// One file as a program of its own. In a module, it can import the
    /// packages of that.
    fn add_single_file(&mut self, path: &Path) -> Result<(), String> {
        let name = lossy(path.file_name());
        let shown = match (&self.root, &self.dir) {
            (Some(root), Some(dir)) => {
                let mut parts = root.parts_to(dir);
                parts.push(name.clone());
                parts.join("/")
            }
            _ => name.clone(),
        };
        self.program = Program::of_file(&name);
        self.add_files(String::new(), vec![(path.to_path_buf(), shown)])?;
        Ok(())
    }

    /// Every package of the module that `path` is in.
    fn add_module(&mut self, path: &Path) -> Result<(), String> {
        // Its module was looked up from the directory above, if it is wrong.
        std::fs::metadata(path).map_err(|e| format!("cannot read `{}`: {e}", path.display()))?;
        let Some(root) = &self.root else {
            return Err(format!(
                "`{}` isn't in a module: there is no `{MOD_FILE}` in its directory or above",
                path.display()
            ));
        };
        let root_dir = root.dir.clone();
        self.program = Program {
            needs_main: false,
            ..Program::new(root.name.clone())
        };
        for dir in package_dirs(&root_dir)? {
            let (names, _) = package_files(&dir, false)?;
            if !names.is_empty() {
                self.add_package(&dir, names)?;
            }
        }
        if self.program.packages.is_empty() {
            return Err(format!(
                "no `.fe` files in the module `{}`",
                root_dir.display()
            ));
        }
        Ok(())
    }

    /// Adds the package of the module in the directory `dir`, with the files
    /// `names`.
    fn add_package(&mut self, dir: &Path, names: Vec<String>) -> Result<PackageId, String> {
        let root = self.root.as_ref().expect("a package of a module");
        let path = root.path_of(dir);
        let above = root.parts_to(dir);
        let files = names.into_iter().map(|name| {
            let mut shown = above.clone();
            shown.push(name.clone());
            (dir.join(name), shown.join("/"))
        });
        let files = files.collect();
        let package = self.add_files(path.clone(), files)?;
        self.found.insert(path, Ok(package));
        Ok(package)
    }

    /// Reads and parses `files`, each with the name that messages use, as the
    /// package `path`.
    fn add_files(
        &mut self,
        path: String,
        files: Vec<(PathBuf, String)>,
    ) -> Result<PackageId, String> {
        let mut sources = vec![];
        for (path, name) in files {
            let cannot_read = |e: std::io::Error| format!("cannot read `{}`: {e}", path.display());
            // Files that are too large aren't read into memory first.
            self.size += std::fs::metadata(&path).map_err(cannot_read)?.len();
            if self.size > u32::MAX as u64 {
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
        let added = self.program.add_package_at(path, sources);
        let package = added.map_err(|e| e.to_string())?;
        self.parser.package(&self.program, package.0 as usize);
        Ok(package)
    }

    // ----- imports -------------------------------------------------------

    /// Adds the packages that are imported, and those that they import, in
    /// the order of the imports.
    fn follow_imports(&mut self) -> Result<(), String> {
        let mut next = 0;
        while let Some(import) = self.parser.module.imports.get(next) {
            next += 1;
            if import.incomplete {
                continue;
            }
            let path = import_path(import, &self.parser.interner);
            let span = import.span;
            if !self.found.contains_key(&path) {
                let found = self.find(&path)?;
                self.found.insert(path.clone(), found);
            }
            let target = match self.found[&path].clone() {
                Ok(package) => Some(package),
                Err(problem) => {
                    self.program
                        .import_errors
                        .push(not_importable(&problem, span));
                    None
                }
            };
            self.parser.module.imports[next - 1].target = target;
        }
        Ok(())
    }

    /// E0503 for imports of packages that have a function `main`.
    fn report_main(&mut self) {
        let Some(main) = self.parser.interner.find("main") else {
            return;
        };
        let module = &self.parser.module;
        let items = module.items.iter().zip(&module.origins);
        let programs: BTreeSet<u32> = items
            .filter(|(item, _)| matches!(item, Item::Fn(f) if f.name.sym == main))
            .map(|(_, origin)| origin.package.0)
            .collect();
        for import in &module.imports {
            if import.target.is_some_and(|p| programs.contains(&p.0)) {
                let path = import_path(import, &self.parser.interner);
                let msg = format!("cannot import `{path}`, which has a `main` function");
                let problem = Problem::new(msg, "a program, not a package for others")
                    .hint("move what both need to a package without `main`");
                let error = not_importable(&problem, import.span);
                self.program.import_errors.push(error);
            }
        }
    }

    /// Finds and adds the package that is imported as `path`.
    fn find(&mut self, path: &str) -> Result<Result<PackageId, Problem>, String> {
        let mut parts = path.split('.');
        let first = parts.next().unwrap_or_default();
        if first == "std" {
            let msg = "`std` isn't imported".to_string();
            return Ok(Err(Problem::new(msg, "not a package of a module").hint(
                "call its functions by their full path, such as `std.mem.swap(..)`",
            )));
        }
        let Some(root) = &self.root else {
            let msg = format!("cannot import `{path}` without a module");
            return Ok(Err(Problem::new(msg, "there is no `ferro.mod` here or above")
                .hint(format!(
                    "put a file `{MOD_FILE}` with the line `module {first}` in the directory at the top of the program"
                ))));
        };
        if first != root.name {
            let msg = format!("cannot find the module `{first}`");
            return Ok(Err(Problem::new(
                msg,
                "only packages of the same module can be imported",
            )
            .hint(format!(
                "the path of each package here starts with `{}`",
                root.name
            ))));
        }
        let mut dir = root.dir.clone();
        for part in parts {
            dir.push(part);
            if part.starts_with('_') {
                let msg = format!("cannot import `{path}`");
                return Ok(Err(Problem::new(
                    msg,
                    "a directory that starts with `_` is never a package",
                )));
            }
            if !dir.is_dir() {
                let msg = format!("cannot find the package `{path}`");
                let shown = root.parts_to(&dir).join("/");
                return Ok(Err(Problem::new(msg, "no such package").hint(format!(
                    "there is no directory `{shown}` in the module `{first}`"
                ))));
            }
            if dir.join(MOD_FILE).is_file() {
                let msg = format!("cannot import `{path}` from another module");
                let shown = root.parts_to(&dir).join("/");
                return Ok(Err(Problem::new(msg, "not a package of this module")
                    .hint(format!("`{shown}` has a `{MOD_FILE}` of its own"))));
            }
        }
        let (names, left_out) = package_files(&dir, false)?;
        if names.is_empty() {
            let msg = format!("the package `{path}` has no `.fe` files");
            let problem = Problem::new(msg, "nothing to import");
            return Ok(Err(match left_out {
                true => problem.hint("tests (`_test.fe`) can't be imported"),
                false => problem,
            }));
        }
        self.add_package(&dir, names).map(Ok)
    }

    // ----- circles -------------------------------------------------------

    /// E0502 for the packages that import each other in a circle. Each error
    /// is about another import, and without those there is no circle left.
    fn report_circles(&mut self) {
        let mut edges: Vec<Vec<(usize, Span)>> = vec![vec![]; self.program.packages.len()];
        for import in &self.parser.module.imports {
            let Some(target) = import.target else {
                continue;
            };
            let target = target.0 as usize;
            // Several files may import the same package.
            let out = &mut edges[import.origin.package.0 as usize];
            if !out.iter().any(|(t, _)| *t == target) {
                out.push((target, import.span));
            }
        }
        let mut search = Search {
            done: vec![false; edges.len()],
            edges,
            path: vec![],
            circles: vec![],
        };
        for package in 0..search.edges.len() {
            search.visit(package);
        }
        for circle in search.circles {
            let error = self.circle(&circle);
            self.program.import_errors.push(error);
        }
    }

    /// The error for a circle: each package in it, with where it imports the
    /// next one. The last one imports the first.
    fn circle(&self, circle: &[(usize, Span)]) -> Diagnostic {
        let name = |i: usize| {
            let (package, _) = circle[i % circle.len()];
            format!("`{}`", self.program.packages[package].path)
        };
        let (_, last) = circle[circle.len() - 1];
        if circle.len() == 1 {
            let msg = format!("the package {} imports itself", name(0));
            return Diagnostic::error("E0502", msg)
                .primary(last, "this is the same package")
                .hint("its files see each other's declarations without an import");
        }
        let names: Vec<String> = (0..=circle.len()).map(name).collect();
        let msg = format!(
            "packages import each other in a circle: {}",
            names.join(" -> ")
        );
        let mut d = Diagnostic::error("E0502", msg).primary(last, "this closes the circle");
        for (i, (_, span)) in circle[..circle.len() - 1].iter().enumerate() {
            d = d.secondary(*span, format!("{} imports {} here", name(i), name(i + 1)));
        }
        d.hint("move what both need to a package that imports neither")
    }
}

/// A depth-first search for circles.
struct Search {
    /// For each package those that it imports, and where.
    edges: Vec<Vec<(usize, Span)>>,
    done: Vec<bool>,
    /// The packages that lead to the current one, each with its import of
    /// the next.
    path: Vec<(usize, Span)>,
    circles: Vec<Vec<(usize, Span)>>,
}

impl Search {
    fn visit(&mut self, package: usize) {
        if self.done[package] {
            return;
        }
        for (target, span) in self.edges[package].clone() {
            self.path.push((package, span));
            match self.path.iter().position(|(p, _)| *p == target) {
                Some(start) => self.circles.push(self.path[start..].to_vec()),
                None => self.visit(target),
            }
            self.path.pop();
        }
        self.done[package] = true;
    }
}

fn not_importable(problem: &Problem, span: Span) -> Diagnostic {
    let d = Diagnostic::error("E0503", problem.msg.clone()).primary(span, problem.label);
    match &problem.hint {
        Some(hint) => d.hint(hint.clone()),
        None => d,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_files() {
        for (text, name) in [
            ("module app", "app"),
            ("\n// a comment\r\n  module\tapp2 // here too\r\n\n", "app2"),
        ] {
            assert_eq!(module_name(text), Ok(name.to_string()), "{text:?}");
        }
        for (text, line) in [
            ("", 1),
            ("// module app", 1),
            ("module", 1),
            ("\nmodule a b", 2),
            ("module app\nmodule app", 2),
            ("module app\n\nrequire other", 3),
            ("module std", 1),
            ("module a.b", 1),
            ("module word-count", 1),
            ("module 2d", 1),
            ("module _a", 1),
            ("module type", 1),
        ] {
            assert_eq!(module_name(text).map_err(|e| e.0), Err(line), "{text:?}");
        }
    }
}
