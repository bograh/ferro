//! Names from other packages: the imports of a file, `package.Name`, and
//! what is private.
//!
//! A path is looked up in two steps. `check_path` reports what is wrong
//! with it: a package that isn't imported, a name that doesn't exist or is
//! private. After that, `find_type` and `find_trait` find what it names
//! like any other name.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use ferro_diag::{Diagnostic, FileId, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::{Checker, Names, is_builtin_type_name};
use crate::generics::TypeRef;
use crate::{Bound, FieldDef, FnId, Home, Ty};

/// The imports of all files, by the file and the name they give the
/// package. Without those whose name was taken.
#[derive(Default)]
pub(crate) struct Imports {
    by_name: HashMap<(FileId, Symbol), Imported>,
    /// The packages that each package imports.
    of_package: HashMap<PackageId, Vec<PackageId>>,
    /// What `is_below` has found: for a package all that it imports, also
    /// through others.
    below: RefCell<HashMap<PackageId, HashSet<PackageId>>>,
    /// A package, and one with a trait whose methods it calls without naming
    /// the trait. That needs an import too.
    pub(crate) for_methods: RefCell<HashSet<(PackageId, PackageId)>>,
}

struct Imported {
    /// Its index in `Module::imports`.
    index: usize,
    used: Cell<bool>,
}

/// What a path stands for where it is written.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathKind {
    Type,
    Trait,
    Fn,
}

impl<'a> Checker<'a> {
    // ----- imports -------------------------------------------------------

    /// Declares the imports of every file. E0504 for a name that the file
    /// or its package already has.
    pub(crate) fn collect_imports(&mut self) {
        if self.m.imports.is_empty() {
            return;
        }
        let mut declared: HashMap<(PackageId, Symbol), Span> = HashMap::new();
        for (item, origin) in self.m.items.iter().zip(&self.m.origins) {
            let name = match item {
                Item::Fn(f) => f.name,
                Item::Struct(st) => st.name,
                Item::Enum(en) => en.name,
                Item::Trait(t) => t.name,
                Item::Impl(_) => continue,
            };
            declared
                .entry((origin.package, name.sym))
                .or_insert(name.span);
        }
        for (index, import) in self.m.imports.iter().enumerate() {
            let of_package = &mut self.imports.of_package;
            let targets = of_package.entry(import.origin.package).or_default();
            targets.extend(import.target);
            let name = import.name();
            let text = self.name(name.sym);
            let key = (import.origin.file, name.sym);
            let taken = |label: &str| {
                let msg = format!("the name `{text}` of this import is taken");
                Diagnostic::error("E0504", msg).primary(name.span, label.to_string())
            };
            let d = if let Some(first) = self.imports.by_name.get(&key) {
                let first = self.m.imports[first.index].name().span;
                taken("another import has this name").secondary(first, "imported here")
            } else if let Some(&span) = declared.get(&(import.origin.package, name.sym)) {
                taken("the package declares something with this name")
                    .secondary(span, "declared here")
            } else if text == "std" || text == "Ordering" || is_builtin_type_name(text) {
                taken("this name is built in")
            } else if Bound::builtin(text).is_some() {
                taken("this name is a built-in trait")
            } else {
                let used = Cell::new(false);
                self.imports.by_name.insert(key, Imported { index, used });
                continue;
            };
            // It has an error already, perhaps in its name.
            if import.incomplete {
                continue;
            }
            let path = self.import_path(import);
            self.err(d.hint(format!(
                "give the package another name: `import {path} as other_name`"
            )));
        }
    }

    /// W0501 for each import that nothing used. Everything is checked.
    pub(crate) fn unused_imports(&mut self) {
        // After an error, some code may not have been looked at.
        if self.diags.has_errors() {
            return;
        }
        let imports = self.imports.by_name.values();
        let mut unused: Vec<usize> = imports.filter(|i| !i.used.get()).map(|i| i.index).collect();
        self.keep_for_methods(&mut unused);
        unused.sort();
        for index in unused {
            let import = &self.m.imports[index];
            let msg = format!("the import `{}` isn't used", self.import_path(import));
            self.err(
                Diagnostic::warning("W0501", msg)
                    .primary(import.span, "nothing in this file uses it")
                    .hint("remove it"),
            );
        }
    }

    /// Takes the imports out of `unused` that nothing names, but without
    /// which a method of a trait couldn't be called.
    fn keep_for_methods(&self, unused: &mut Vec<usize>) {
        let of = |i: usize| self.m.imports[i].origin.package;
        let mut kept = HashSet::new();
        for &(package, of_trait) in self.imports.for_methods.borrow().iter() {
            let own: Vec<usize> = unused
                .iter()
                .copied()
                .filter(|&i| of(i) == package)
                .collect();
            if own.is_empty() || package == of_trait {
                continue;
            }
            let reaches = |i: usize| {
                let target = self.m.imports[i].target;
                target.is_some_and(|t| self.reached_from(t).contains(&of_trait))
            };
            let mut all = (0..self.m.imports.len()).filter(|&i| of(i) == package);
            if !all.any(|i| !own.contains(&i) && reaches(i)) {
                kept.extend(own.into_iter().filter(|&i| reaches(i)));
            }
        }
        unused.retain(|i| !kept.contains(i));
    }

    /// The path of `import` as written: `app.text`.
    fn import_path(&self, import: &Import) -> String {
        let parts: Vec<&str> = import.path.iter().map(|p| self.name(p.sym)).collect();
        parts.join(".")
    }

    fn imported(&self, sym: Symbol) -> Option<&Imported> {
        self.imports.by_name.get(&(self.file, sym))
    }

    /// The import that the file calls `sym`. It counts as used from now on.
    fn import(&self, sym: Symbol) -> Option<&'a Import> {
        let imported = self.imported(sym)?;
        imported.used.set(true);
        Some(&self.m.imports[imported.index])
    }

    /// Where the file imports a package with the name `sym`, if it does.
    pub(crate) fn import_span(&self, sym: Symbol) -> Option<Span> {
        let imported = self.imported(sym)?;
        Some(self.m.imports[imported.index].name().span)
    }

    // ----- paths ---------------------------------------------------------

    /// The name of a package, if `e` is one: `text` in `text.trim(x)`. A
    /// variable with that name comes first.
    pub(crate) fn package_name(&self, e: ExprId) -> Option<Ident> {
        let ExprKind::Name(sym) = self.m.expr(e).kind else {
            return None;
        };
        let known = !self.is_local(sym) && self.import(sym).is_some();
        known.then(|| Ident {
            sym,
            span: self.span(e),
        })
    }

    /// The path that `e` is, if it isn't an expression on a variable:
    /// `Name`, or `package.Name` with the name of an import.
    pub(crate) fn named_path(&self, e: ExprId) -> Option<Path> {
        match self.m.expr(e).kind {
            ExprKind::Name(sym) if !self.is_local(sym) => {
                let span = self.span(e);
                Some(Ident { sym, span }.into())
            }
            ExprKind::Field(base, name) => Some(Path {
                package: Some(self.package_name(base)?),
                name,
            }),
            _ => None,
        }
    }

    /// `path` as written.
    pub(crate) fn path_text(&self, path: Path) -> String {
        let name = self.name(path.name.sym);
        match path.package {
            Some(package) => format!("{}.{name}", self.name(package.sym)),
            None => name.to_string(),
        }
    }

    /// The names of the package that `path` looks in. `None` if there is no
    /// such package.
    fn names_at(&self, path: Path) -> Option<&Names> {
        match path.package {
            None => Some(self.names()),
            Some(package) => {
                let target = self.import(package.sym)?.target?;
                Some(&self.packages[target.0 as usize])
            }
        }
    }

    /// The type that `path` names, if it is one that the program declares,
    /// private or not.
    pub(crate) fn find_type(&self, path: Path) -> Option<TypeRef> {
        let names = self.names_at(path)?;
        let found = names.types.get(&path.name.sym).copied()?;
        // A package also knows the built-in `Ordering`, which is no name of
        // its own.
        let own = path.package.is_none() || names.type_spans.contains_key(&path.name.sym);
        own.then_some(found)
    }

    /// Whether `path` names a type that the program declares. Known as soon
    /// as the names are, before `find_type` is.
    pub(crate) fn is_declared_type(&self, path: Path) -> bool {
        let names = self.names_at(path);
        names.is_some_and(|n| n.type_spans.contains_key(&path.name.sym))
    }

    /// The trait that `path` names, private or not: one of the program, or a
    /// built-in one.
    pub(crate) fn find_trait(&self, path: Path) -> Option<Bound> {
        match self.names_at(path)?.traits.get(&path.name.sym) {
            Some(&id) => Some(Bound::User(id)),
            None if path.package.is_some() => None,
            None => Bound::builtin(self.name(path.name.sym)),
        }
    }

    /// The function that `path` names in another package, private or not.
    pub(crate) fn find_fn(&self, path: Path) -> Option<FnId> {
        self.names_at(path)?.fns.get(&path.name.sym).copied()
    }

    /// Reports what is wrong with a path into another package, which should
    /// name a `wanted`: E0204 or E0201 if it isn't there, E0501 if it is
    /// private. Returns false after an error. A path that names a type where
    /// a trait is wanted, or the other way around, is left to the caller.
    pub(crate) fn check_path(&mut self, path: Path, wanted: PathKind) -> bool {
        let Some(package) = path.package else {
            return true;
        };
        let sym = path.name.sym;
        let Some(import) = self.import(package.sym) else {
            let text = self.name(package.sym);
            let msg = format!("cannot find package `{text}` in this file");
            let d = Diagnostic::error("E0204", msg).primary(package.span, "not imported");
            let names = self.imports.by_name.keys();
            let names = names.filter(|(file, _)| *file == self.file);
            let names: Vec<&str> = names.map(|(_, sym)| self.name(*sym)).collect();
            let d = self.similar_name_hint(d, package.sym, names);
            self.err(d);
            return false;
        };
        // Not finding the package is reported already.
        let Some(target) = import.target else {
            return false;
        };
        let names = &self.packages[target.0 as usize];
        let kind = |what: &'static str, public, span| Some((what, public, span));
        let ty = match names.type_spans.get(&sym) {
            Some(decl) => kind("type", decl.public, decl.span),
            None => names.traits.get(&sym).and_then(|&t| {
                let def = self.t.tcx.trait_def(t);
                kind("trait", def.home.public, def.span)
            }),
        };
        let function = names.fns.get(&sym).and_then(|&id| {
            let info = self.t.fn_info(id);
            kind("function", self.fn_home(id).public, info.span)
        });
        let (found, other) = match wanted {
            PathKind::Type | PathKind::Trait => (ty, function),
            PathKind::Fn => (function, ty),
        };
        if let Some((what, public, span)) = found {
            if public || target == self.package {
                return true;
            }
            let what = format!("the {what} `{}`", self.name(sym));
            let d = self.private(path.name.span, &what, target, span);
            self.err(d);
            return false;
        }
        let (code, what) = match wanted {
            PathKind::Type => ("E0204", "type"),
            PathKind::Trait => ("E0204", "trait"),
            PathKind::Fn => ("E0201", "function"),
        };
        let d = if let Some((other, _, _)) = other {
            let msg = format!("`{}` is a {other}, not a {what}", self.path_text(path));
            Diagnostic::error(code, msg).primary(path.name.span, format!("expected a {what}"))
        } else {
            let msg = format!(
                "cannot find {what} `{}` in the package `{}`",
                self.name(sym),
                self.m.packages[target.0 as usize]
            );
            let d = Diagnostic::error(code, msg).primary(path.name.span, "not found");
            self.similar_name_hint(d, sym, self.public_names(target, wanted))
        };
        self.err(d);
        false
    }

    /// The names in `package` that another one can use as a `wanted`, for
    /// hints.
    fn public_names(&self, package: PackageId, wanted: PathKind) -> Vec<&str> {
        let names = &self.packages[package.0 as usize];
        match wanted {
            PathKind::Type | PathKind::Trait => {
                let types = names.type_spans.iter().filter(|(_, decl)| decl.public);
                let traits = names.traits.iter();
                let traits = traits.filter(|(_, t)| self.t.tcx.trait_def(**t).home.public);
                let syms = types.map(|(sym, _)| sym).chain(traits.map(|(sym, _)| sym));
                syms.map(|&sym| self.name(sym)).collect()
            }
            PathKind::Fn => {
                let fns = names.fns.iter().filter(|(_, id)| self.fn_home(**id).public);
                fns.map(|(&sym, _)| self.name(sym)).collect()
            }
        }
    }

    // ----- what is private -----------------------------------------------

    /// E0501 for the use at `span` of `what`, which is declared at `decl` in
    /// `package`.
    pub(crate) fn private(
        &self,
        span: Span,
        what: &str,
        package: PackageId,
        decl: Span,
    ) -> Diagnostic {
        let path = &self.m.packages[package.0 as usize];
        let msg = format!("{what} is private to the package `{path}`");
        Diagnostic::error("E0501", msg)
            .primary(span, "private")
            .secondary(decl, "declared here without `pub`")
    }

    /// The package of the function `id`, and whether it is `pub`.
    pub(crate) fn fn_home(&self, id: FnId) -> Home {
        let source = self.t.fn_info(id).source;
        Home {
            package: self.m.origins[source.item()].package,
            public: source.decl(self.m).public,
        }
    }

    /// Whether the package that is being checked may use what is declared at
    /// `home`.
    pub(crate) fn can_use(&self, home: Home) -> bool {
        home.public || home.package == self.package
    }

    /// Whether the package that is being checked imports `package`, itself or
    /// through others, or is that. What it means can't depend on the others:
    /// they are only there because of the rest of the program.
    pub(crate) fn is_below(&self, package: PackageId) -> bool {
        if package == self.package {
            return true;
        }
        let mut below = self.imports.below.borrow_mut();
        let below = below
            .entry(self.package)
            .or_insert_with(|| self.reached_from(self.package));
        below.contains(&package)
    }

    /// `package` and all that it imports, itself or through others.
    fn reached_from(&self, package: PackageId) -> HashSet<PackageId> {
        let mut found = HashSet::from([package]);
        let mut todo = vec![package];
        while let Some(package) = todo.pop() {
            let targets = self.imports.of_package.get(&package).into_iter().flatten();
            todo.extend(targets.filter(|&&t| found.insert(t)));
        }
        found
    }

    /// `method_of`, without a function that is private to another package.
    pub(crate) fn usable_method_of(&self, ty: Ty, sym: Symbol) -> Option<FnId> {
        let id = self.method_of(ty, sym)?;
        self.can_use(self.fn_home(id)).then_some(id)
    }

    /// E0501 for `name` if the type `ty` has a function with that name which
    /// is private to another package. Returns true if it does.
    pub(crate) fn is_private_method(&mut self, ty: Ty, name: Ident) -> bool {
        let Some(id) = self.method_of(ty, name.sym) else {
            return false;
        };
        let home = self.fn_home(id);
        if self.can_use(home) {
            return false;
        }
        let info = self.t.fn_info(id);
        let kind = match info.receiver {
            Some(_) => "method",
            None => "function",
        };
        let decl = self.decl_of(ty).expect("a struct or enum");
        let what = format!(
            "the {kind} `{}` of `{}`",
            self.name(name.sym),
            self.decl_name(decl)
        );
        let d = self.private(name.span, &what, home.package, info.span);
        self.err(d);
        true
    }

    /// Whether the package that is being checked may use the field `f` of
    /// the struct `ty`.
    pub(crate) fn can_use_field(&self, ty: Ty, f: &FieldDef) -> bool {
        let home = self.t.tcx.adt_of(ty).and_then(|(_, def)| def.home);
        f.public || self.t.tcx.is_near(home)
    }

    /// E0501 for the field `name` of the struct `ty`, used where it is
    /// private.
    pub(crate) fn private_field(&mut self, ty: Ty, name: Ident) {
        let decl = self.decl_of(ty).expect("a struct");
        let (_, def) = self.t.tcx.adt_of(ty).expect("a struct");
        let home = def.home.expect("a type of the program");
        let what = format!(
            "the field `{}` of `{}`",
            self.name(name.sym),
            self.decl_name(decl)
        );
        let msg = format!(
            "{what} is private to the package `{}`",
            self.m.packages[home.package.0 as usize]
        );
        let d = Diagnostic::error("E0501", msg)
            .primary(name.span, "private")
            .secondary(def.span, "the type is declared here");
        self.err(d);
    }

    /// The first field of the struct `ty` that is private to another
    /// package.
    pub(crate) fn hidden_field(&self, ty: Ty) -> Option<&FieldDef> {
        let (_, def) = self.t.tcx.adt_of(ty)?;
        def.fields().iter().find(|f| !self.can_use_field(ty, f))
    }
}
