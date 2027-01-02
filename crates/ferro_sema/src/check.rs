//! The type checker: items, function bodies, blocks and shared helpers.
//! Expression checking lives in `expr.rs`.

use std::collections::{HashMap, HashSet};

use ferro_diag::{Diagnostic, Diagnostics, FileId, Span};
use ferro_syntax::ast::*;
use ferro_syntax::{Interner, Symbol};

use crate::closure::ClosureCx;
use crate::endless::{EndlessField, MAX_FROM_ONE};
use crate::generics::{TypeRef, impl_type};
use crate::impls::TraitImpl;
use crate::infer::RefArg;
use crate::own::TypePos;
use crate::packages::{Imports, PathKind};
use crate::{
    AdtDef, AdtKind, AdtTemplate, ChanEnd, FieldDef, FnId, FnInfo, FnSig, FnSource, FnTy, Home,
    LocalId, LocalInfo, ParamId, Tables, TemplateId, TraitId, Ty, TyKind, VariantDef,
};

pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
    check_with(module, interner, diags, true)
}

/// Like [`check`]; `require_main` controls whether it is an error that there
/// is no `main` function: not in a package for others, or when parse errors
/// may have dropped it.
pub fn check_with(
    module: &Module,
    interner: &Interner,
    diags: &mut Diagnostics,
    require_main: bool,
) -> Tables {
    let used = module
        .origins
        .iter()
        .map(|o| o.package.0 as usize + 1)
        .max();
    let count = used.unwrap_or(1).max(module.packages.len());
    let packages = (0..count).map(|_| Names::default());
    let mut cx = Checker {
        m: module,
        interner,
        diags,
        t: Tables {
            expr_ty: vec![Ty::ERROR; module.exprs.len()],
            pat_ty: vec![Ty::ERROR; module.pats.len()],
            ..Tables::default()
        },
        packages: packages.collect(),
        package: PackageId::ROOT,
        file: FileId::default(),
        imports: Imports::default(),
        methods: HashMap::new(),
        trait_items: HashMap::new(),
        trait_impls: HashMap::new(),
        lost_methods: HashSet::new(),
        late_bounds: vec![],
        self_ty: None,
        type_params: vec![],
        fn_type_params: HashMap::new(),
        bad_params: HashSet::new(),
        has_large_type: false,
        type_exprs: HashSet::new(),
        ref_args: HashMap::new(),
        scopes: vec![],
        ret_ty: Ty::UNIT,
        ret_span: Span::default(),
        loops: vec![],
        closures: vec![],
        closure_params: HashSet::new(),
        called_once: None,
        go_closure: None,
        open_types: false,
        not_dyn: HashSet::new(),
    };
    cx.t.tcx.name_packages(&module.packages);
    cx.collect_imports();
    cx.collect_types();
    cx.collect_fns();
    cx.check_trait_impls();
    cx.check_public_signatures();
    cx.check_main(require_main);
    for i in 0..cx.t.fns.len() {
        cx.check_fn(FnId(i as u32));
    }
    if !cx.has_large_type
        && let Some(d) = cx.t.tcx.too_many_types()
    {
        cx.err(d);
    }
    cx.unused_imports();
    cx.t
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopKind {
    /// `while` and `while let`.
    While,
    Loop,
    For,
}

impl LoopKind {
    /// The keyword that starts the loop, for messages.
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            LoopKind::While => "while",
            LoopKind::Loop => "loop",
            LoopKind::For => "for",
        }
    }
}

pub(crate) struct LoopCx {
    pub(crate) kind: LoopKind,
    /// The type of the `break` values seen so far (`None`: none yet).
    pub(crate) break_ty: Option<Ty>,
    /// The type the context expects the loop to produce, if known.
    pub(crate) expected: Option<Ty>,
}

/// Where a type is declared.
#[derive(Clone, Copy)]
pub(crate) struct Declared {
    /// Of its name.
    pub(crate) span: Span,
    pub(crate) public: bool,
}

/// What the names at the top level of one package stand for.
#[derive(Default)]
pub(crate) struct Names {
    pub(crate) fns: HashMap<Symbol, FnId>,
    /// User-defined types.
    pub(crate) types: HashMap<Symbol, TypeRef>,
    /// Those that are enums, in order.
    pub(crate) enums: Vec<TypeRef>,
    /// The name of every user-defined type, with where it is declared.
    /// Complete before the first type parameter is declared.
    pub(crate) type_spans: HashMap<Symbol, Declared>,
    pub(crate) traits: HashMap<Symbol, TraitId>,
}

pub(crate) struct Checker<'a> {
    pub(crate) m: &'a Module,
    pub(crate) interner: &'a Interner,
    pub(crate) diags: &'a mut Diagnostics,
    pub(crate) t: Tables,
    /// The names of each package, by `PackageId`.
    pub(crate) packages: Vec<Names>,
    /// The package of the item that is being collected or checked. Its
    /// names are the ones in scope; see `enter`.
    pub(crate) package: PackageId,
    /// The file of the same item, whose imports are in scope.
    pub(crate) file: FileId,
    pub(crate) imports: Imports,
    /// Methods and associated functions by (`impl` type, name). See
    /// `method_of`.
    pub(crate) methods: HashMap<(TypeRef, Symbol), FnId>,
    /// The program's traits by the index of the item. Without those whose
    /// name was taken.
    pub(crate) trait_items: HashMap<usize, TraitId>,
    /// The impls of traits by the index of the item, until they are
    /// checked.
    pub(crate) trait_impls: HashMap<usize, TraitImpl>,
    /// The methods of `impl` blocks whose header has an error. See
    /// `is_lost_method`.
    pub(crate) lost_methods: HashSet<(TypeRef, Symbol)>,
    /// The generic types written while the types were declared, with their
    /// arguments. See `check_late_bounds`.
    pub(crate) late_bounds: Vec<(TemplateId, Vec<Ty>, Span)>,
    /// The type `Self` refers to: the `impl` type, while checking one.
    pub(crate) self_ty: Option<Ty>,
    /// The type parameters in scope. `Ty::ERROR` for one that an `impl`
    /// header should have declared.
    pub(crate) type_params: Vec<(Symbol, Ty)>,
    /// `type_params` for the body of each generic function.
    fn_type_params: HashMap<FnId, Vec<(Symbol, Ty)>>,
    /// Parameters that no type can name, because of an error in their
    /// declaration (E0212). Not finding their type isn't another error.
    pub(crate) bad_params: HashSet<ParamId>,
    /// Whether a type that needs too many others is reported (E0242).
    has_large_type: bool,
    /// Expressions that name a type or a function with type arguments:
    /// the `Stack[int]` of `Stack[int].new()`. They have no value, so the
    /// ownership checks skip them.
    pub(crate) type_exprs: HashSet<ExprId>,
    /// Type arguments of the current function's body that hold references,
    /// by the call, struct literal or variant. `check_ref_escapes` reports
    /// them, because an error inside the expression may cover it.
    pub(crate) ref_args: HashMap<ExprId, RefArg>,
    pub(crate) scopes: Vec<HashMap<Symbol, LocalId>>,
    /// What `return` and `?` return. In a closure whose result isn't known
    /// yet, the `ret` of its `ClosureCx` counts instead.
    pub(crate) ret_ty: Ty,
    /// The return type as written, or the function's name if it has none.
    pub(crate) ret_span: Span,
    pub(crate) loops: Vec<LoopCx>,
    /// The closures around the expression being checked, outermost first.
    pub(crate) closures: Vec<ClosureCx>,
    /// The parameters of every closure so far, for hints.
    pub(crate) closure_params: HashSet<LocalId>,
    /// The argument that is being checked, for a method that calls it at most
    /// once: a closure written there may move out what it captures.
    pub(crate) called_once: Option<ExprId>,
    /// The closure after `go` that is being checked: it owns its captures,
    /// and its body may move them out.
    pub(crate) go_closure: Option<ExprId>,
    /// Whether the callback of a method is being checked. Then `Ty::ERROR`
    /// in an expected type can be a part that isn't known yet.
    pub(crate) open_types: bool,
    /// Traits that were used with `dyn` and can't be, which is reported once
    /// for each (E0268).
    pub(crate) not_dyn: HashSet<TraitId>,
}

impl Checker<'_> {
    pub(crate) fn name(&self, sym: Symbol) -> &str {
        self.interner.get(sym)
    }

    pub(crate) fn err(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    pub(crate) fn span(&self, e: ExprId) -> Span {
        self.m.expr(e).span
    }

    pub(crate) fn ty_name(&self, ty: Ty) -> String {
        self.t.tcx.display(ty)
    }

    /// The names of the package that is being checked.
    pub(crate) fn names(&self) -> &Names {
        &self.packages[self.package.0 as usize]
    }

    pub(crate) fn names_mut(&mut self) -> &mut Names {
        &mut self.packages[self.package.0 as usize]
    }

    /// Looks up names in the package and the file of the item with the index
    /// `item` from now on.
    pub(crate) fn enter(&mut self, item: usize) {
        let origin = self.m.origins[item];
        self.file = origin.file;
        self.package = origin.package;
        self.t.tcx.write_for(origin.package);
    }

    // ----- items ---------------------------------------------------------

    /// Resolves the result type of a function, a function type or a
    /// closure, where `!` is allowed: such a function never returns.
    pub(crate) fn resolve_result_type(&mut self, t: &TypeExpr) -> Ty {
        match t.kind {
            TypeExprKind::Never => Ty::NEVER,
            _ => self.resolve_type(t),
        }
    }

    /// Resolves a type written in the source. Unknown names report E0204.
    pub(crate) fn resolve_type(&mut self, t: &TypeExpr) -> Ty {
        match &t.kind {
            TypeExprKind::Unit => Ty::UNIT,
            TypeExprKind::Tuple(elems) => {
                let elems = elems.iter().map(|e| self.resolve_type(e)).collect();
                self.t.tcx.intern(TyKind::Tuple(elems))
            }
            TypeExprKind::Ref(mutable, inner) => {
                let is_fn = matches!(inner.kind, TypeExprKind::Fn { .. });
                let inner = self.resolve_pointee(inner);
                if inner == Ty::ERROR {
                    return Ty::ERROR;
                }
                if is_fn && let Some(f) = self.t.tcx.fn_ty(inner) {
                    return self.t.tcx.intern_fn(FnTy {
                        mutable: *mutable,
                        borrowed: true,
                        ..f
                    });
                }
                self.t.tcx.intern(TyKind::Ref(*mutable, inner))
            }
            TypeExprKind::Never => {
                self.err(
                    Diagnostic::error("E0204", "`!` is only allowed as a result type")
                        .primary(t.span, "not a result type")
                        .hint(
                            "`-> !` says that a function never returns; no value has the type `!`",
                        ),
                );
                Ty::ERROR
            }
            TypeExprKind::Fn {
                mutable,
                params,
                ret,
            } => {
                let mut sig: Vec<Ty> = params.iter().map(|p| self.resolve_type(p)).collect();
                sig.push(
                    ret.as_ref()
                        .map_or(Ty::UNIT, |t| self.resolve_result_type(t)),
                );
                if sig.contains(&Ty::ERROR) {
                    return Ty::ERROR;
                }
                let mutable = *mutable;
                self.t.tcx.intern(TyKind::Fn { mutable, sig })
            }
            TypeExprKind::Named(path) if self.name(path.name.sym) == "Self" => match self.self_ty {
                Some(ty) => ty,
                None => {
                    self.err(
                        Diagnostic::error(
                            "E0204",
                            "`Self` is only available inside `impl` blocks and traits",
                        )
                        .primary(t.span, "not inside an `impl`"),
                    );
                    Ty::ERROR
                }
            },
            TypeExprKind::Dyn(name) => self.dyn_not_here(*name, t.span),
            &TypeExprKind::Named(path) => {
                if !self.check_path(path, PathKind::Type) {
                    return Ty::ERROR;
                }
                let Some(ctor) = self.type_ctor(path) else {
                    return self.plain_type(path);
                };
                let arity = self.ctor_arity(ctor);
                let msg = format!(
                    "missing {} for `{}`",
                    plural(arity, "type argument"),
                    self.path_text(path)
                );
                let d = Diagnostic::error("E0236", msg)
                    .primary(t.span, format!("expected {}", count(arity)))
                    .hint(self.ctor_hint(ctor));
                self.err(d);
                Ty::ERROR
            }
            TypeExprKind::Generic(name, args) => {
                if !self.check_path(*name, PathKind::Type) {
                    for a in args {
                        self.resolve_type(a);
                    }
                    return Ty::ERROR;
                }
                let Some(ctor) = self.type_ctor(*name) else {
                    let ty = self.plain_type(*name);
                    for a in args {
                        self.resolve_type(a);
                    }
                    if ty != Ty::ERROR {
                        let msg = format!("type `{}` takes no type arguments", self.ty_name(ty));
                        self.err(
                            Diagnostic::error("E0236", msg)
                                .primary(t.span, "unexpected type arguments")
                                .hint(format!("write just `{}`", self.ty_name(ty))),
                        );
                    }
                    return Ty::ERROR;
                };
                let arity = self.ctor_arity(ctor);
                if args.len() != arity {
                    let msg = format!(
                        "`{}` takes {} but {} were supplied",
                        self.path_text(*name),
                        count(arity),
                        args.len()
                    );
                    let d = Diagnostic::error("E0236", msg)
                        .primary(t.span, format!("expected {}", count(arity)))
                        .hint(self.ctor_hint(ctor));
                    self.err(d);
                    return Ty::ERROR;
                }
                let owner = matches!(ctor, TypeCtor::Builtin(Generic::Box | Generic::Rc));
                let args: Vec<Ty> = args
                    .iter()
                    .map(|a| match owner {
                        true => self.resolve_pointee(a),
                        false => self.resolve_type(a),
                    })
                    .collect();
                if args.contains(&Ty::ERROR) {
                    return Ty::ERROR;
                }
                match ctor {
                    TypeCtor::Builtin(Generic::Box) => self.t.tcx.intern(TyKind::Box(args[0])),
                    TypeCtor::Builtin(Generic::Vec) => self.t.tcx.intern(TyKind::Vec(args[0])),
                    TypeCtor::Builtin(Generic::Rc) => self.t.tcx.intern(TyKind::Rc(args[0])),
                    TypeCtor::Builtin(Generic::Task) => self.t.tcx.intern(TyKind::Task(args[0])),
                    TypeCtor::Builtin(Generic::Mutex) => self.t.tcx.intern(TyKind::Mutex(args[0])),
                    TypeCtor::Builtin(Generic::Chan(end)) => {
                        self.t.tcx.intern(TyKind::Chan(end, args[0]))
                    }
                    TypeCtor::Builtin(Generic::Option) => self.t.tcx.option(args[0]),
                    TypeCtor::Builtin(Generic::Result) => self.t.tcx.result(args[0], args[1]),
                    TypeCtor::Template(template) => {
                        if !self.template_bounds_hold(template, &args, t.span) {
                            return Ty::ERROR;
                        }
                        self.t.tcx.instance(template, args)
                    }
                }
            }
        }
    }

    /// The type called `path` if it takes type arguments.
    fn type_ctor(&self, path: Path) -> Option<TypeCtor> {
        if path.package.is_none() {
            if self.type_param(path.name.sym).is_some() {
                return None;
            }
            if let Some(g) = self.generic_named(path.name.sym) {
                return Some(TypeCtor::Builtin(g));
            }
        }
        match self.find_type(path) {
            Some(TypeRef::Template(t)) => Some(TypeCtor::Template(t)),
            Some(TypeRef::Ty(_)) | None => None,
        }
    }

    fn ctor_arity(&self, ctor: TypeCtor) -> usize {
        match ctor {
            TypeCtor::Builtin(g) => g.arity(),
            TypeCtor::Template(t) => self.t.tcx.template(t).params.len(),
        }
    }

    fn ctor_hint(&self, ctor: TypeCtor) -> String {
        match ctor {
            TypeCtor::Builtin(g) => g.hint().to_string(),
            TypeCtor::Template(t) => {
                let def = self.t.tcx.template(t);
                let example = vec!["int"; def.params.len()].join(", ");
                format!(
                    "give each type parameter a type, e.g. `{}[{example}]`",
                    self.t.tcx.template_name(def)
                )
            }
        }
    }

    /// The type called `path`, which isn't one that takes type arguments:
    /// `Self`, a type parameter, or see `resolve_type_name`.
    fn plain_type(&mut self, path: Path) -> Ty {
        if path.package.is_some() {
            return self.resolve_type_name(path);
        }
        let sym = path.name.sym;
        if self.name(sym) == "Self"
            && let Some(ty) = self.self_ty
        {
            return ty;
        }
        match self.type_param(sym) {
            Some(ty) => ty,
            None => self.resolve_type_name(path),
        }
    }

    /// The type called `path`, a user-defined type, a built-in scalar type
    /// or `String` (E0204 if there is none).
    fn resolve_type_name(&mut self, path: Path) -> Ty {
        let (sym, span) = (path.name.sym, path.span());
        let user = match self.find_type(path) {
            Some(TypeRef::Ty(ty)) => Some(ty),
            Some(TypeRef::Template(_)) | None => None,
        };
        let builtin = || {
            let own = path.package.is_none();
            own.then(|| plain_builtin_type(self.name(sym))).flatten()
        };
        match user.or_else(builtin) {
            Some(ty) => ty,
            None if self.find_trait(path).is_some() => {
                let text = self.path_text(path);
                let msg = format!("`{text}` is a trait, not a type");
                let generic = format!("use a type parameter: `T: {text}`");
                let hint = match self.can_be_dyn(path) {
                    true => format!(
                        "for a value of any type with this trait, take a `&dyn {text}`, store a `Box[dyn {text}]`, or {generic}"
                    ),
                    false => format!("for any type with this trait, {generic}"),
                };
                self.err(
                    Diagnostic::error("E0260", msg)
                        .primary(span, "expected a type")
                        .hint(hint),
                );
                Ty::ERROR
            }
            None if self.import_span(sym).is_some() => {
                let text = self.name(sym);
                let msg = format!("`{text}` is a package, not a type");
                self.err(
                    Diagnostic::error("E0204", msg)
                        .primary(span, "expected a type")
                        .hint(format!("name a type in it: `{text}.Name`")),
                );
                Ty::ERROR
            }
            None => {
                let msg = format!("cannot find type `{}` in this scope", self.name(sym));
                let d = Diagnostic::error("E0204", msg).primary(span, "not found");
                self.err(self.similar_name_hint(d, sym, self.type_names()));
                Ty::ERROR
            }
        }
    }

    pub(crate) fn new_local(&mut self, name: Ident, ty: Ty, mutable: bool) -> LocalId {
        let id = LocalId(self.t.locals.len() as u32);
        self.t.locals.push(LocalInfo {
            name: name.sym,
            ty,
            mutable,
            span: name.span,
            depth: self.closures.len() as u32,
        });
        id
    }

    /// Registers every struct and enum, then resolves field types (so
    /// fields can refer to types declared later), then rejects infinitely
    /// sized types.
    fn collect_types(&mut self) {
        self.t.tcx.begin_decls();
        let mut items = vec![];
        for (i, item) in self.m.items.iter().enumerate() {
            self.enter(i);
            let (name, public) = match item {
                Item::Struct(st) => (st.name, st.public),
                Item::Enum(en) => (en.name, en.public),
                Item::Fn(_) | Item::Impl(_) | Item::Trait(_) => continue,
            };
            if is_reserved_type_name(self.name(name.sym)) {
                let msg = format!("the name `{}` is a built-in type", self.name(name.sym));
                self.err(
                    Diagnostic::error("E0212", msg)
                        .primary(name.span, "can't be used as a type name")
                        .hint("choose another name for this type"),
                );
                continue;
            }
            if let Some(prev) = self.names().type_spans.get(&name.sym) {
                let prev_span = prev.span;
                let msg = format!(
                    "the type `{}` is defined multiple times",
                    self.name(name.sym)
                );
                self.err(
                    Diagnostic::error("E0212", msg)
                        .primary(name.span, "redefined here")
                        .secondary(prev_span, "first defined here"),
                );
                continue;
            }
            let decl = Declared {
                span: name.span,
                public,
            };
            self.names_mut().type_spans.insert(name.sym, decl);
            items.push(i);
        }
        self.collect_trait_names();
        self.declare_ordering();
        let mut decls = vec![];
        for i in items {
            self.enter(i);
            let (name, generics, kind) = match &self.m.items[i] {
                Item::Struct(st) => (st.name, &st.generics, AdtKind::Struct(vec![])),
                Item::Enum(en) => (en.name, &en.generics, AdtKind::Enum(vec![])),
                Item::Fn(_) | Item::Impl(_) | Item::Trait(_) => unreachable!(),
            };
            let params = self.declare_type_params(generics);
            let text = self.name(name.sym).to_string();
            let home = Some(Home {
                package: self.package,
                public: self.names().type_spans[&name.sym].public,
            });
            let decl = if params.is_empty() {
                TypeRef::Ty(self.t.tcx.add_adt(AdtDef {
                    name: text,
                    span: name.span,
                    home,
                    kind,
                    builtin: None,
                    generic: None,
                }))
            } else {
                TypeRef::Template(self.t.tcx.add_template(AdtTemplate {
                    name: text,
                    span: name.span,
                    home,
                    params,
                    kind,
                    builtin: None,
                }))
            };
            self.names_mut().types.insert(name.sym, decl);
            if let Item::Enum(_) = &self.m.items[i] {
                self.names_mut().enums.push(decl);
            }
            decls.push((decl, i, std::mem::take(&mut self.type_params)));
        }
        self.collect_impl_headers();
        for (decl, i, type_params) in &mut decls {
            self.enter(*i);
            self.type_params = std::mem::take(type_params);
            let kind = match &self.m.items[*i] {
                Item::Struct(st) => AdtKind::Struct(self.resolve_fields(&st.fields)),
                Item::Enum(en) => AdtKind::Enum(self.resolve_variants(&en.variants)),
                Item::Fn(_) | Item::Impl(_) | Item::Trait(_) => unreachable!(),
            };
            match *decl {
                TypeRef::Ty(ty) => {
                    let (id, _) = self.t.tcx.adt_of(ty).unwrap();
                    self.t.tcx.set_adt_kind(id, kind);
                }
                TypeRef::Template(t) => self.t.tcx.set_template_kind(t, kind),
            }
        }
        self.type_params.clear();
        let bad = self.t.tcx.finish_decls();
        for f in bad.fields {
            let &(_, i, _) = decls
                .iter()
                .find(|(decl, _, _)| *decl == TypeRef::Template(f.template))
                .expect("only the program's templates can be endless");
            self.enter(i);
            self.endless_field(f, &self.m.items[i]);
        }
        for t in bad.large {
            self.write_for_template(t);
            self.large_type(t);
        }
        self.check_late_bounds();
        for (decl, i, _) in &decls {
            self.enter(*i);
            let ty = self.decl_ty(*decl);
            if self.t.tcx.contains_itself(ty) {
                let (_, def) = self.t.tcx.adt_of(ty).unwrap();
                let msg = format!("recursive type `{}` has infinite size", def.name);
                let span = def.span;
                let name = self.ty_name(ty);
                let hint = format!(
                    "a type can't contain itself directly; hold the inner value in a box, `Box[{name}]`, or in a vector, `Vec[{name}]`",
                );
                self.err(
                    Diagnostic::error("E0229", msg)
                        .primary(span, "recursive without indirection")
                        .hint(hint),
                );
            }
        }
    }

    /// Declares the built-in `Ordering` in each package that has nothing of
    /// its own with that name, if the program mentions it.
    fn declare_ordering(&mut self) {
        let Some(sym) = self.interner.find("Ordering") else {
            return;
        };
        for names in &mut self.packages {
            if !names.type_spans.contains_key(&sym) && !names.traits.contains_key(&sym) {
                let ty = self.t.tcx.ordering();
                names.types.insert(sym, TypeRef::Ty(ty));
            }
        }
    }

    /// Names types in messages as the package of the template `t` does.
    fn write_for_template(&mut self, t: TemplateId) {
        if let Some(home) = self.t.tcx.template(t).home {
            self.t.tcx.write_for(home.package);
        }
    }

    /// E0242 for the template `t`, which has an end, but needs too many
    /// other types.
    fn large_type(&mut self, t: TemplateId) {
        self.has_large_type = true;
        let ty = self.t.tcx.template_ty(t);
        let name = self.ty_name(ty);
        let msg = format!("the type `{name}` needs more than {MAX_FROM_ONE} other types");
        self.err(
            Diagnostic::error("E0242", msg)
                .primary(self.t.tcx.template(t).span, "needs too many types")
                .note("each combination of type arguments is a type of its own, and here they multiply")
                .hint("mention other generic types with fewer different type arguments"),
        );
    }

    /// E0242 for the field `f` of the template declared by `item`.
    fn endless_field(&mut self, f: EndlessField, item: &Item) {
        let def = self.t.tcx.template(f.template);
        // Fields and variants declared twice are left out of the template,
        // so its indices aren't those of the declaration.
        let field = |fields: &[FieldDef], decls: &[FieldDecl]| {
            let sym = fields[f.field as usize].sym;
            decls.iter().find(|d| d.name.sym == sym).map(|d| d.ty.span)
        };
        let span = match (&def.kind, item) {
            (AdtKind::Struct(fields), Item::Struct(st)) => field(fields, &st.fields),
            (AdtKind::Enum(variants), Item::Enum(en)) => {
                let v = &variants[f.variant.expect("a field of an enum") as usize];
                let decl = en.variants.iter().find(|d| d.name.sym == v.sym);
                decl.and_then(|d| field(&v.fields, &d.fields))
            }
            _ => None,
        };
        let ty = self.t.tcx.template_ty(f.template);
        let name = self.ty_name(ty);
        let msg = format!("the type `{name}` would need endlessly many types");
        self.err(
            Diagnostic::error("E0242", msg)
                .primary(
                    span.expect("a declared field"),
                    "the type arguments get larger each time around",
                )
                .hint(format!(
                    "a type may contain itself only with type arguments that don't grow, e.g. `Box[{name}]`"
                )),
        );
    }

    /// Resolves variant declarations, reporting duplicate variant names
    /// (E0233) and duplicate fields within a variant (E0228).
    fn resolve_variants(&mut self, decls: &[VariantDecl]) -> Vec<VariantDef> {
        let mut variants: Vec<VariantDef> = vec![];
        for (j, v) in decls.iter().enumerate() {
            if let Some(first) = decls[..j].iter().find(|w| w.name.sym == v.name.sym) {
                let msg = format!(
                    "variant `{}` is declared more than once",
                    self.name(v.name.sym)
                );
                self.err(
                    Diagnostic::error("E0233", msg)
                        .primary(v.name.span, "declared again here")
                        .secondary(first.name.span, "first declared here"),
                );
                continue;
            }
            let mut fields = self.resolve_fields(&v.fields);
            // As public as the enum: whoever has a value may take it apart.
            fields.iter_mut().for_each(|f| f.public = true);
            variants.push(VariantDef {
                name: self.name(v.name.sym).to_string(),
                sym: v.name.sym,
                span: v.name.span,
                fields,
            });
        }
        variants
    }

    /// Resolves field declarations, reporting duplicate names (E0228).
    fn resolve_fields(&mut self, decls: &[FieldDecl]) -> Vec<FieldDef> {
        let mut fields: Vec<FieldDef> = vec![];
        for (j, f) in decls.iter().enumerate() {
            if let Some(first) = decls[..j].iter().find(|g| g.name.sym == f.name.sym) {
                let msg = format!(
                    "field `{}` is declared more than once",
                    self.name(f.name.sym)
                );
                self.err(
                    Diagnostic::error("E0228", msg)
                        .primary(f.name.span, "declared again here")
                        .secondary(first.name.span, "first declared here"),
                );
                continue;
            }
            let ty = self.resolve_type_at(&f.ty, TypePos::Field);
            fields.push(FieldDef {
                name: self.name(f.name.sym).to_string(),
                sym: f.name.sym,
                ty,
                public: f.public,
            });
        }
        fields
    }

    fn collect_fns(&mut self) {
        for (i, item) in self.m.items.iter().enumerate() {
            self.enter(i);
            match item {
                Item::Fn(f) => {
                    if let Some(r) = f.receiver {
                        self.err(
                            Diagnostic::error(
                                "E0231",
                                "a `self` parameter is only allowed in an `impl` block",
                            )
                            .primary(r.span, "not a method"),
                        );
                    }
                    let id = self.collect_fn(f, FnSource::Item(i), None, &[]);
                    self.register_free_fn(f, id);
                }
                Item::Impl(imp) if imp.trait_name.is_some() => self.collect_trait_impl(i, imp),
                Item::Impl(imp) => self.collect_impl(i, imp),
                Item::Trait(t) => self.collect_trait(i, t),
                Item::Struct(_) | Item::Enum(_) => {}
            }
        }
    }

    fn collect_impl(&mut self, item: usize, imp: &ImplDecl) {
        let params = self.declare_type_params(&imp.generics);
        let owner = self.impl_owner(imp, &params);
        self.self_ty = Some(owner);
        for (index, f) in imp.fns.iter().enumerate() {
            let id = self.collect_fn(f, FnSource::Method { item, index }, Some(owner), &params);
            if owner == Ty::ERROR {
                let decl = self.names().types.get(&impl_type(imp).0.name.sym);
                if let Some(&decl) = decl {
                    self.lost_methods.insert((decl, f.name.sym));
                }
                continue;
            }
            if let Some((_, def)) = self.t.tcx.adt_of(owner)
                && let Some(vi) = def.variant_index(f.name.sym)
            {
                let prev_span = def.variants()[vi].span;
                let msg = format!(
                    "`{}` is defined multiple times for `{}`",
                    self.name(f.name.sym),
                    self.ty_name(owner)
                );
                self.err(
                    Diagnostic::error("E0212", msg)
                        .primary(f.name.span, "redefined here")
                        .secondary(prev_span, "the variant is defined here"),
                );
            } else if let Some(prev) = self.method_of(owner, f.name.sym) {
                let prev_span = self.t.fns[prev.0 as usize].span;
                let msg = format!(
                    "`{}` is defined multiple times for `{}`",
                    self.name(f.name.sym),
                    self.ty_name(owner)
                );
                self.err(
                    Diagnostic::error("E0212", msg)
                        .primary(f.name.span, "redefined here")
                        .secondary(prev_span, "first defined here"),
                );
            } else {
                if f.receiver.is_some() {
                    self.check_fn_field(owner, f.name);
                }
                let decl = self.decl_of(owner).expect("a struct or enum");
                self.methods.insert((decl, f.name.sym), id);
            }
        }
        self.self_ty = None;
        self.type_params.clear();
    }

    /// E0212 if the method `name` of `owner` has the name of a field that
    /// holds a function: `x.name()` could mean either.
    fn check_fn_field(&mut self, owner: Ty, name: Ident) {
        let tcx = &self.t.tcx;
        let (_, def) = tcx.adt_of(owner).expect("a struct or enum");
        let Some(i) = def.field_index(name.sym) else {
            return;
        };
        if tcx.fn_ty(tcx.auto_deref(def.fields()[i].ty)).is_none() {
            return;
        }
        let (text, type_span) = (self.name(name.sym).to_string(), def.span);
        let msg = format!(
            "`{}` has both a method and a function in a field called `{text}`",
            def.name
        );
        self.err(
            Diagnostic::error("E0212", msg)
                .primary(name.span, format!("`x.{text}(..)` could call either"))
                .secondary(type_span, format!("this type has the field `{text}`"))
                .hint("choose another name for the method or the field"),
        );
    }

    fn register_free_fn(&mut self, f: &FnDecl, id: FnId) {
        if let Some(&prev) = self.names().fns.get(&f.name.sym) {
            let prev_span = self.t.fns[prev.0 as usize].span;
            let msg = format!(
                "the function `{}` is defined multiple times",
                self.name(f.name.sym)
            );
            self.err(
                Diagnostic::error("E0212", msg)
                    .primary(f.name.span, "redefined here")
                    .secondary(prev_span, "first defined here"),
            );
        } else {
            self.names_mut().fns.insert(f.name.sym, id);
        }
    }

    /// Resolves a function's signature and creates its parameter locals.
    /// `owner` is the `impl` type for methods and associated functions, and
    /// `impl_params` are the type parameters of the `impl` block.
    pub(crate) fn collect_fn(
        &mut self,
        f: &FnDecl,
        source: FnSource,
        owner: Option<Ty>,
        impl_params: &[ParamId],
    ) -> FnId {
        let outer = self.type_params.len();
        let mut generics = impl_params.to_vec();
        generics.extend(self.declare_type_params(&f.generics));
        let mut params = vec![];
        let mut param_locals = vec![];
        let receiver = f.receiver.filter(|_| owner.is_some());
        if let (Some(r), Some(owner)) = (receiver, owner) {
            let ty = match r.kind {
                ReceiverKind::Value => owner,
                ReceiverKind::Ref => self.t.tcx.intern(TyKind::Ref(false, owner)),
                ReceiverKind::RefMut => self.t.tcx.intern(TyKind::Ref(true, owner)),
            };
            let sym = self
                .interner
                .find("self")
                .expect("`self` is interned by the parser");
            params.push(ty);
            param_locals.push(self.new_local(Ident { sym, span: r.span }, ty, false));
        }
        for p in &f.params {
            let ty = self.resolve_type_at(&p.ty, TypePos::Param);
            params.push(ty);
            param_locals.push(self.new_local(p.name, ty, false));
        }
        let ret = f
            .ret
            .as_ref()
            .map(|t| self.resolve_type_at(t, TypePos::Return))
            .unwrap_or(Ty::UNIT);
        for (j, p) in f.params.iter().enumerate() {
            if let Some(first) = f.params[..j].iter().find(|q| q.name.sym == p.name.sym) {
                let msg = format!(
                    "identifier `{}` is bound more than once in this parameter list",
                    self.name(p.name.sym)
                );
                self.err(
                    Diagnostic::error("E0206", msg)
                        .primary(p.name.span, "bound again here")
                        .secondary(first.name.span, "first bound here"),
                );
            }
        }
        let id = FnId(self.t.fns.len() as u32);
        self.t.fns.push(FnInfo {
            name: f.name.sym,
            sig: FnSig { params, ret },
            params: param_locals,
            owner,
            trait_item: None,
            generics,
            receiver: receiver.map(|r| r.kind),
            source,
            span: f.name.span,
        });
        if !self.type_params.is_empty() {
            self.fn_type_params.insert(id, self.type_params.clone());
            self.type_params.truncate(outer);
        }
        id
    }

    /// `main` in the root package is where the program starts. The others can
    /// have one only if they are checked along with it.
    fn check_main(&mut self, required: bool) {
        let main = self.interner.find("main");
        let of = |names: &Names| names.fns.get(&main?).copied();
        let mains: Vec<Option<FnId>> = self.packages.iter().map(of).collect();
        self.t.main_fn = mains[PackageId::ROOT.0 as usize];
        if required && self.t.main_fn.is_none() {
            self.err(
                Diagnostic::error("E0211", "no `main` function found")
                    .hint("add `fn main() { ... }`"),
            );
        }
        for (p, id) in mains.into_iter().enumerate() {
            // Without a path, no module says that it is a program too.
            let named = self.m.packages.get(p).is_some_and(|path| !path.is_empty());
            let Some(id) = id.filter(|_| p == PackageId::ROOT.0 as usize || named) else {
                continue;
            };
            let info = &self.t.fns[id.0 as usize];
            let span = info.span;
            if !info.generics.is_empty() {
                self.err(
                    Diagnostic::error("E0211", "`main` can't have type parameters")
                        .primary(span, "nothing says what they are when the program starts"),
                );
            } else if !info.sig.params.is_empty() || !matches!(info.sig.ret, Ty::UNIT | Ty::ERROR) {
                self.err(
                    Diagnostic::error("E0211", "`main` must take no parameters and return `()`")
                        .primary(span, "invalid `main` signature"),
                );
            }
        }
    }

    fn check_fn(&mut self, id: FnId) {
        let info = self.t.fns[id.0 as usize].clone();
        self.enter(info.source.item());
        let f = info.source.decl(self.m);
        // A method that a trait only declares.
        let Some(body) = &f.body else {
            return;
        };
        self.self_ty = info.owner;
        self.type_params = self.fn_type_params.remove(&id).unwrap_or_default();
        self.ret_ty = info.sig.ret;
        self.ret_span = f.ret.as_ref().map(|t| t.span).unwrap_or(info.span);
        let mut scope = HashMap::new();
        for local in &info.params {
            scope.insert(self.t.local(*local).name, *local);
        }
        self.scopes = vec![scope];
        let body_ty = self.block(body, Some(info.sig.ret));
        let span = body.tail.map(|t| self.span(t)).unwrap_or(body.span);
        self.coerce(body_ty, info.sig.ret, span);
        self.check_ref_escapes(body);
        self.check_moves(body);
        self.check_aliasing(body);
    }

    // ----- helpers -------------------------------------------------------

    /// Checks that a value of type `found` can be used where `expected` is
    /// required, reporting E0202 if not. `Never` and `Error` fit anywhere.
    pub(crate) fn coerce(&mut self, found: Ty, expected: Ty, span: Span) -> bool {
        if self.fits(found, expected) {
            return true;
        }
        self.mismatch(found, expected, span, None);
        false
    }

    /// Whether a value of type `found` can be used where `expected` is
    /// required: `Never` and `Error` fit anywhere, and a `fn` is also a
    /// `mut fn`.
    fn fits(&self, found: Ty, expected: Ty) -> bool {
        found == expected
            || matches!(found, Ty::NEVER | Ty::ERROR)
            || expected == Ty::ERROR
            || self.t.tcx.same_fn(found, expected)
    }

    /// `coerce` for the expression `e`, with a hint when there is a
    /// mechanical fix (see `mismatch_hint`).
    pub(crate) fn coerce_expr(&mut self, e: ExprId, found: Ty, expected: Ty) -> bool {
        if self.fits(found, expected) {
            return true;
        }
        let hint = self.mismatch_hint(e, found, expected);
        self.mismatch(found, expected, self.span(e), hint);
        false
    }

    pub(crate) fn mismatch(&mut self, found: Ty, expected: Ty, span: Span, hint: Option<String>) {
        // An error in a type is reported already. But in the type that a
        // method wants from its callback, it stands for a part that isn't
        // known yet.
        let reported = self.t.tcx.has_error(expected) && !self.open_types;
        if reported || self.t.tcx.has_error(found) {
            return;
        }
        let msg = format!(
            "expected `{}`, found `{}`",
            self.ty_name(expected),
            self.ty_name(found)
        );
        let d = Diagnostic::error("E0202", "mismatched types").primary(span, msg);
        let hint = hint.or_else(|| {
            (expected == Ty::NEVER).then(|| {
                "a function that returns `!` must never come back: end it with `panic(..)`, \
                 `std.process.exit(..)`, a call of another such function, or a `loop` without `break`"
                    .to_string()
            })
        });
        self.err(match hint {
            Some(hint) => d.hint(hint),
            None => d,
        });
    }

    /// Joins two branch/break types. `Never` and `Error` are absorbed by the
    /// other side; two concrete types must agree (E0202 at `span` otherwise).
    /// A `fn` and a `mut fn` make a `mut fn`.
    pub(crate) fn join(&mut self, cur: Ty, new: Ty, span: Span) -> Ty {
        if matches!(cur, Ty::NEVER | Ty::ERROR) {
            new
        } else if matches!(new, Ty::NEVER | Ty::ERROR) {
            cur
        } else if self.t.tcx.same_fn(cur, new) {
            new
        } else {
            if !self.fits(new, cur) {
                self.mismatch(new, cur, span, self.common_dyn_hint(cur, new));
            }
            cur
        }
    }

    // ----- blocks and patterns -------------------------------------------

    /// Checks a block; `expected` is the type the context wants for its value.
    pub(crate) fn block(&mut self, b: &Block, expected: Option<Ty>) -> Ty {
        self.scopes.push(HashMap::new());
        let mut diverges = false;
        for stmt in &b.stmts {
            match stmt {
                Stmt::Let {
                    pat,
                    mutable,
                    ty,
                    init,
                    ..
                } => {
                    let local_ty = match ty {
                        Some(t) => {
                            let ann = self.resolve_type_at(t, TypePos::Let);
                            let init_ty = self.expect(*init, ann);
                            if init_ty == Ty::NEVER {
                                diverges = true;
                            }
                            ann
                        }
                        None => {
                            let init_ty = self.expr(*init);
                            if init_ty == Ty::NEVER {
                                diverges = true;
                            }
                            init_ty
                        }
                    };
                    self.bind_pat(*pat, local_ty, *mutable);
                    if !self.irrefutable(*pat, local_ty) {
                        let span = self.m.pat(*pat).span;
                        self.err(
                            Diagnostic::error("E0403", "refutable pattern in `let`")
                                .primary(span, "this pattern doesn't match every value")
                                .hint("use `if let` or `match` to handle the other cases"),
                        );
                    }
                }
                Stmt::Expr(e) => {
                    if self.expr(*e) == Ty::NEVER {
                        diverges = true;
                    }
                }
            }
        }
        let ty = match b.tail {
            // `go f()` on the last line of a block of `()` starts a
            // goroutine nobody joins, as it does on any other line.
            Some(t)
                if expected == Some(Ty::UNIT) && matches!(self.m.expr(t).kind, ExprKind::Go(_)) =>
            {
                match self.expr(t) {
                    Ty::NEVER => Ty::NEVER,
                    Ty::ERROR => Ty::ERROR,
                    _ => {
                        self.t.stmt_tails.insert(t);
                        Ty::UNIT
                    }
                }
            }
            // So is a call there, such as `tx.send(v)` or `v.pop()`: its
            // value is dropped. `()` stays the hint, so a call that gives
            // `()` is checked as before.
            Some(t)
                if expected == Some(Ty::UNIT)
                    && matches!(
                        self.m.expr(t).kind,
                        ExprKind::Call(..) | ExprKind::MethodCall(..)
                    ) =>
            {
                match self.expr_with(t, expected) {
                    ty @ (Ty::NEVER | Ty::ERROR | Ty::UNIT) => ty,
                    _ => {
                        self.t.stmt_tails.insert(t);
                        Ty::UNIT
                    }
                }
            }
            Some(t) => self.expr_with(t, expected),
            None if diverges => Ty::NEVER,
            None => Ty::UNIT,
        };
        self.scopes.pop();
        ty
    }
}

/// True for the names of built-in types: the scalars, `String`, `Box`,
/// `Vec`, `Rc`, `Option` and `Result`.
pub(crate) fn is_builtin_type_name(name: &str) -> bool {
    plain_builtin_type(name).is_some() || Generic::named(name).is_some()
}

/// True for the names of built-in types that a program can't give to a
/// type or a type parameter of its own (E0212).
pub(crate) fn is_reserved_type_name(name: &str) -> bool {
    plain_builtin_type(name).is_some() || Generic::named(name).is_some_and(|g| g.is_reserved())
}

/// The built-in types that take no type arguments, by name: the scalars
/// and `String`.
pub(crate) fn plain_builtin_type(name: &str) -> Option<Ty> {
    match name {
        "String" => Some(Ty::STRING),
        _ => primitive_type(name),
    }
}

/// A name that makes a type from type arguments.
#[derive(Clone, Copy)]
enum TypeCtor {
    Builtin(Generic),
    Template(TemplateId),
}

/// The built-in types that take type arguments.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Generic {
    Box,
    Vec,
    Rc,
    Task,
    Mutex,
    Option,
    Result,
    Chan(ChanEnd),
}

impl Generic {
    /// The generic type that the built-in enum `which` is.
    pub(crate) fn of(which: crate::BuiltinEnum) -> Generic {
        match which {
            crate::BuiltinEnum::Option => Generic::Option,
            crate::BuiltinEnum::Result => Generic::Result,
        }
    }

    /// Whether a program can't have a type or a type parameter of its own
    /// with this name. Programs from before `Rc` existed may have one
    /// called `Rc`, so it gives way (see `Checker::generic_named`).
    pub(crate) fn is_reserved(self) -> bool {
        match self {
            Generic::Box | Generic::Vec | Generic::Option | Generic::Result => true,
            Generic::Rc | Generic::Task | Generic::Mutex | Generic::Chan(_) => false,
        }
    }

    pub(crate) fn named(name: &str) -> Option<Generic> {
        Some(match name {
            "Box" => Generic::Box,
            "Vec" => Generic::Vec,
            "Rc" => Generic::Rc,
            "Task" => Generic::Task,
            "Mutex" => Generic::Mutex,
            "Option" => Generic::Option,
            "Result" => Generic::Result,
            "Sender" => Generic::Chan(ChanEnd::Sender),
            "Receiver" => Generic::Chan(ChanEnd::Receiver),
            _ => return None,
        })
    }

    pub(crate) fn arity(self) -> usize {
        match self {
            Generic::Box
            | Generic::Vec
            | Generic::Rc
            | Generic::Task
            | Generic::Mutex
            | Generic::Option
            | Generic::Chan(_) => 1,
            Generic::Result => 2,
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Generic::Box => "say what the box holds, e.g. `Box[int]`",
            Generic::Vec => "say what the vector holds, e.g. `Vec[int]`",
            Generic::Rc => "say what the `Rc` holds, e.g. `Rc[int]`",
            Generic::Task => "say what the goroutine gives, e.g. `Task[int]`",
            Generic::Mutex => "say what the mutex holds, e.g. `Mutex[int]`",
            Generic::Option => "say what it may hold, e.g. `Option[int]`",
            Generic::Result => "name the value type and the error type, e.g. `Result[int, bool]`",
            Generic::Chan(ChanEnd::Sender) => "say what the channel holds, e.g. `Sender[int]`",
            Generic::Chan(ChanEnd::Receiver) => "say what the channel holds, e.g. `Receiver[int]`",
        }
    }

    /// What a value of this type is called in messages: "a box", "an
    /// `Option`".
    pub(crate) fn a_value(self) -> &'static str {
        match self {
            Generic::Box => "a box",
            Generic::Vec => "a `Vec`",
            Generic::Rc => "an `Rc`",
            Generic::Task => "a `Task`",
            Generic::Mutex => "a `Mutex`",
            Generic::Option => "an `Option`",
            Generic::Result => "a `Result`",
            Generic::Chan(ChanEnd::Sender) => "a `Sender`",
            Generic::Chan(ChanEnd::Receiver) => "a `Receiver`",
        }
    }
}

/// `1 type argument`, `2 type arguments`.
pub(crate) fn count(n: usize) -> String {
    format!("{n} {}", plural(n, "type argument"))
}

/// `what`, with an `s` unless there is exactly one.
pub(crate) fn plural(n: usize, what: &str) -> String {
    if n == 1 {
        what.to_string()
    } else {
        format!("{what}s")
    }
}

/// The built-in scalar types by name. `int` and `uint` are other names for
/// `i64` and `u64`.
pub(crate) fn primitive_type(name: &str) -> Option<Ty> {
    Some(match name {
        "i8" => Ty::I8,
        "i16" => Ty::I16,
        "i32" => Ty::I32,
        "i64" | "int" => Ty::I64,
        "u8" => Ty::U8,
        "u16" => Ty::U16,
        "u32" => Ty::U32,
        "u64" | "uint" => Ty::U64,
        "f32" => Ty::F32,
        "f64" => Ty::F64,
        "bool" => Ty::BOOL,
        "char" => Ty::CHAR,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use ferro_diag::SourceFile;
    use ferro_syntax::parse;

    use super::*;
    use crate::CallRes;

    /// Type-checks `src` and returns the error codes reported (in order).
    fn codes(src: &str) -> Vec<&'static str> {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        assert!(!diags.has_errors(), "parse errors in test source");
        check(&m, &interner, &mut diags);
        diags.iter().map(|d| d.code).collect()
    }

    /// Type-checks `src` and returns every message, label, note and hint
    /// of its diagnostics, for checks on wording.
    fn texts(src: &str) -> String {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        check(&m, &interner, &mut diags);
        let mut out = String::new();
        for d in diags.iter() {
            out.push_str(&d.message);
            for l in &d.labels {
                out.push_str(&format!("\n{}", l.message));
            }
            for n in d.notes.iter().chain(&d.hints) {
                out.push_str(&format!("\n{n}"));
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn callees() {
        let src = "type E enum { V(n: int) }\nfn f(n: int) {}\nfn main() { f(1)\n println(\"\")\n Some(2)\n let e: E = V(3)\n nope(4)\n let x = 5\n x(6)\n { f }(7)\n V(8) }";
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        assert!(!diags.has_errors(), "parse errors in test source");
        let t = check(&m, &interner, &mut diags);
        let found: Vec<&str> = (0..m.exprs.len() as u32)
            .filter_map(|i| match m.expr(ExprId(i)).kind {
                ExprKind::Call(callee, _) => Some((ExprId(i), callee)),
                _ => None,
            })
            .map(|(call, callee)| match t.call_res(&m, call, callee) {
                CallRes::Variant(..) => "variant",
                CallRes::Fn(_) => "fn",
                CallRes::Builtin(_) => "builtin",
                CallRes::Unresolved => "unresolved",
                CallRes::Expr(e) => {
                    assert_eq!(e, callee);
                    "expr"
                }
            })
            .collect();
        assert_eq!(
            found,
            [
                "fn",
                "builtin",
                "variant",
                "variant",
                "unresolved",
                "expr",
                "expr",
                "unresolved"
            ]
        );
    }

    #[test]
    fn callees_that_are_not_names_report_once() {
        // A callee with an error of its own isn't reported again.
        for (call, expected) in [
            ("{ let r = &p; r }(1)", vec!["E0214"]),
            ("(&p)(1)", vec!["E0214"]),
            ("nope()(1)", vec!["E0201"]),
            ("p.name(1)(2)", vec!["E0225"]),
            ("p.x(v[0])", vec!["E0225", "E0306"]),
            ("{ take }(v[0])", vec!["E0306"]),
            ("{ take }(&p)", vec!["E0202"]),
        ] {
            let src = format!(
                "type P struct {{ x: int }}\nfn take(p: P) {{}}\nfn main() {{ let p = P {{ x: 1 }}\n let v = vec[P {{ x: 2 }}]\n {call} }}"
            );
            assert_eq!(codes(&src), expected, "{call}");
        }
    }

    #[test]
    fn moves_out_of_temporary_boxes() {
        let t = texts(
            "type P struct { v: int }\nimpl P { fn eat(self) -> int { self.v } }\nfn take(p: P) -> int { p.v }\nfn main() { let a = take(*Box.new(P { v: 1 }))\n let b = Box.new(P { v: 2 }).eat() }",
        );
        assert!(!t.contains("field"), "{t}");
        assert!(!t.contains("this value"), "{t}");
        assert!(
            t.contains("cannot move a value out of a temporary box"),
            "{t}"
        );
        assert!(t.contains("Box.into_inner"), "{t}");
    }

    fn ok(src: &str) {
        assert_eq!(codes(src), Vec::<&str>::new(), "in:\n{src}");
    }

    /// Checks `fn main() { <body> }` and returns the error codes.
    fn body_codes(body: &str) -> Vec<&'static str> {
        codes(&format!("fn main() {{\n{body}\n}}"))
    }

    #[test]
    fn well_typed_programs() {
        ok("fn main() {}");
        ok(
            "fn add(a: int, b: i64) -> int { a + b }\nfn main() { let x = add(1, 2)\n println(\"{}\", x) }",
        );
        ok("fn f(b: bool) -> int { if b { 1 } else { 2 } }\nfn main() {}");
        ok("fn f() -> int { return 1 }\nfn main() {}");
        ok("fn f() -> int { loop { break 3 } }\nfn main() {}");
        ok("fn f() -> int { panic(\"no\") }\nfn main() {}");
        ok("fn main() { var i = 0\n while i < 3 { i += 1 } }");
        ok(
            "fn main() { let x = 1\n { let x = true\n println(\"{}\", x) }\n println(\"{}\", x + 1) }",
        );
        ok("fn main() { println(\"{{}} {} {:?}\", 1 == 2, !5) }");
        ok("fn f(x: int) -> int { if x < 0 { return 0 }\n x }\nfn main() {}");
        ok("fn main() { let _ = 1\n let _ = 2 }");
    }

    #[test]
    fn fn_ids_follow_declaration_order() {
        let file = SourceFile::new("t.fe", "fn a() {}\nfn main() { a() }\nfn b() {}");
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = check(&m, &interner, &mut diags);
        let names: Vec<&str> = t.fns.iter().map(|f| interner.get(f.name)).collect();
        assert_eq!(names, ["a", "main", "b"]);
        assert_eq!(t.main_fn, Some(FnId(1)));
        assert_eq!(t.fns[2].source, FnSource::Item(2));
    }

    #[test]
    fn diverging_break_does_not_poison_loop_type() {
        // diverging break first, concrete second
        ok("fn f(c: bool) -> int { loop { if c { break return 0 }\n break 1 } }\nfn main() {}");
        // concrete first, diverging second
        ok("fn f(c: bool) -> int { loop { if c { break 1 }\n break return 0 } }\nfn main() {}");
        // genuine mismatch still reported
        assert_eq!(
            codes("fn f() -> int { loop { break 1\n break true } }\nfn main() {}"),
            ["E0202"]
        );
    }

    #[test]
    fn duplicate_param_names() {
        assert_eq!(
            codes("fn f(a: int, a: int) -> int { a }\nfn main() {}"),
            ["E0206"]
        );
        ok("fn f(a: int, b: int) -> int { a + b }\nfn main() {}");
    }

    #[test]
    fn name_errors() {
        assert_eq!(codes("fn main() { x }"), ["E0201"]);
        assert_eq!(codes("fn main() { foo() }"), ["E0201"]);
        assert_eq!(codes("fn f(x: Foo) {}\nfn main() {}"), ["E0204"]);
        assert_eq!(codes("fn main() { let g = println }"), ["E0207"]);
        assert_eq!(codes("fn main() { let x = 1\n x() }"), ["E0214"]);
    }

    #[test]
    fn type_errors() {
        assert_eq!(codes("fn main() { let x: int = true }"), ["E0202"]);
        assert_eq!(codes("fn main() { if 1 {} }"), ["E0202"]);
        assert_eq!(codes("fn f() -> int { true }\nfn main() {}"), ["E0202"]);
        assert_eq!(codes("fn f() -> int {}\nfn main() {}"), ["E0202"]);
        assert_eq!(
            codes("fn main() { let x = if true { 1 } else { false } }"),
            ["E0202"]
        );
        assert_eq!(codes("fn main() { let _x = 1 + true }"), ["E0202"]);
        assert_eq!(codes("fn main() { let _x = 1 == true }"), ["E0202"]);
        assert_eq!(codes("fn f(a: int) {}\nfn main() { f(1, 2) }"), ["E0203"]);
        assert_eq!(codes("fn f(a: int) {}\nfn main() { f(true) }"), ["E0202"]);
    }

    #[test]
    fn mutability_and_control_flow_errors() {
        assert_eq!(codes("fn main() { let x = 1\n x = 2 }"), ["E0208"]);
        assert_eq!(codes("fn main() { 1 = 2 }"), ["E0213"]);
        assert_eq!(codes("fn main() { break }"), ["E0209"]);
        assert_eq!(codes("fn main() { continue }"), ["E0209"]);
        assert_eq!(codes("fn main() { while true { break 1 } }"), ["E0210"]);
        assert_eq!(
            codes("fn f() -> int { loop { break true } }\nfn main() {}"),
            ["E0202"]
        );
    }

    #[test]
    fn item_errors() {
        assert_eq!(codes("fn f() {}"), ["E0211"]);
        assert_eq!(codes("fn main(x: int) {}"), ["E0211"]);
        assert_eq!(codes("fn main() {}\nfn main() {}"), ["E0212"]);
    }

    #[test]
    fn builtin_errors() {
        assert_eq!(codes("fn main() { println(1) }"), ["E0215"]);
        assert_eq!(codes("fn main() { println(\"{}\") }"), ["E0217"]);
        assert_eq!(codes("fn main() { println(\"{\") }"), ["E0216"]);
        assert_eq!(codes("fn main() { println(\"{}\", ()) }"), ["E0218"]);
        assert_eq!(
            codes("fn main() { let s = \"hi\"\n println(s) }"),
            ["E0215"]
        );
        ok("fn main() { println(\"{:?}\", ()) }");
    }

    #[test]
    fn literals_take_their_type_from_context() {
        ok("fn main() { let a: u8 = 255\n let b: i8 = -128\n let c: f32 = 1.5 }");
        ok("fn f(x: u16) -> u16 { x }\nfn main() { let _ = f(7) }");
        ok("fn main() { let a: u8 = 1\n let b = a + 2\n let c = 2 + a\n let _: u8 = b * c }");
        ok("fn main() { let a: i32 = 5\n let _ = a < 7 }");
        ok("fn main() { let x: f64 = 1.0 + 2.5 * 3.0\n let _ = x / 2.0 }");
        ok("fn main() { let x = -9223372036854775808\n let _: i64 = x }");
        ok("fn main() { let x: u64 = 18446744073709551615\n let _ = x }");
        ok("fn main() { let c = 'x'\n let _ = c == 'y' }");
        assert_eq!(body_codes("let _: u8 = 256"), ["E0205"]);
        assert_eq!(body_codes("let _: i8 = -129"), ["E0205"]);
        assert_eq!(body_codes("let _ = 9223372036854775808"), ["E0205"]);
        assert_eq!(body_codes("let _: f64 = 1"), ["E0202"]);
        assert_eq!(body_codes("let _: i32 = 1.5"), ["E0202"]);
    }

    #[test]
    fn mixed_numeric_types_are_errors() {
        assert_eq!(
            body_codes("let a: u8 = 1\n let b: i32 = 2\n let _ = a + b"),
            ["E0202"]
        );
        assert_eq!(
            body_codes("let a: f32 = 1.0\n let b: f64 = 2.0\n let _ = a + b"),
            ["E0202"]
        );
        assert_eq!(
            body_codes("let a: i64 = 1\n let b: f64 = 2.0\n let _ = a < b"),
            ["E0202"]
        );
    }

    #[test]
    fn operator_applicability() {
        assert_eq!(body_codes("let _ = true + true"), ["E0219"]);
        assert_eq!(body_codes("let a: u8 = 1\n let _ = -a"), ["E0219"]);
        assert_eq!(body_codes("let _: u32 = -1"), ["E0219"]);
        assert_eq!(body_codes("let _ = -true"), ["E0219"]);
        assert_eq!(body_codes("let _ = !1.5"), ["E0219"]);
        assert_eq!(body_codes("let _ = 1.5 << 2"), ["E0219"]);
        assert_eq!(body_codes("let _ = 'a' + 'b'"), ["E0219"]);
        assert_eq!(body_codes("let _ = () < ()"), ["E0219"]);
        ok("fn main() { let _ = 1.5 % 2.0\n let _ = true & false\n let _ = 'a' < 'b' }");
        ok("fn main() { let a: u8 = 1\n let _ = a << 3\n let _ = 1 << a }");
        ok("fn main() { var f = 1.5\n f *= 2.0\n var b: u16 = 1\n b %= 2 }");
        assert_eq!(body_codes("var b = true\n b += true"), ["E0219"]);
    }

    #[test]
    fn conversions() {
        ok("fn main() { let a: u8 = 200\n let _: i64 = a.as_i64()\n let _: f32 = a.as_f32() }");
        ok(
            "fn main() { let _: i32 = 2.7.as_i32()\n let _: u32 = 'a'.as_u32()\n let _: char = 65.as_u8().as_char() }",
        );
        ok("fn main() { let _: int = true.as_int()\n let _: uint = 1.as_uint() }");
        assert_eq!(body_codes("let _ = 1.as_char()"), ["E0226"]);
        assert_eq!(body_codes("let _ = true.as_f64()"), ["E0226"]);
        assert_eq!(body_codes("let _ = 1.5.as_char()"), ["E0226"]);
        assert_eq!(body_codes("let _ = 'a'.as_f64()"), ["E0226"]);
        assert_eq!(body_codes("let _ = 1.as_bool()"), ["E0226"]);
        assert_eq!(body_codes("let _ = 1.as_foo()"), ["E0225"]);
        assert_eq!(body_codes("let _ = 1.abs()"), ["E0225"]);
        assert_eq!(body_codes("let _ = 1.as_i8(2)"), ["E0203"]);
        assert_eq!(body_codes("let x = 1\n let _ = x.y"), ["E0224"]);
    }

    #[test]
    fn tuples() {
        ok(
            "fn swap(p: (int, bool)) -> (bool, int) { (p.1, p.0) }\nfn main() { let _ = swap((1, true)) }",
        );
        ok("fn main() { let t: (u8, (f32, char)) = (1, (2.5, 'x'))\n let _: f32 = t.1.0 }");
        ok("fn main() { var t = (1, 2)\n t.0 = 5\n t.1 += t.0 }");
        ok("fn main() { let (a, (b, _)) = (1, (true, 'c'))\n let _: bool = b\n let _ = a + 1 }");
        ok("fn main() { var (x, y) = (1, 2)\n x += y }");
        ok("fn main() { let one = (5,)\n println(\"{:?} {:?}\", one, (1, (true, 'x'), ())) }");
        assert_eq!(body_codes("let t = (1, 2)\n let _ = t.2"), ["E0224"]);
        assert_eq!(body_codes("let t = (1, 2)\n t.0 = 3"), ["E0208"]);
        assert_eq!(body_codes("let (a, b) = (1, 2, 3)"), ["E0202"]);
        assert_eq!(body_codes("let (a, b) = 5"), ["E0202"]);
        assert_eq!(body_codes("let _: (int, bool) = (1, 2)"), ["E0202"]);
        assert_eq!(body_codes("println(\"{}\", (1, 2))"), ["E0218"]);
        ok("fn main() { let _ = (1, 'a') == (1, 'b')\n let _ = (1, \"a\") < (2, \"b\") }");
        assert_eq!(body_codes("let _ = (1, 2) == (1, 'a')"), ["E0202"]);
        assert_eq!(body_codes("let _ = (1, ()) < (2, ())"), ["E0219"]);
        assert_eq!(body_codes("(1, 2).0 = 5"), ["E0213"]);
    }

    #[test]
    fn structs() {
        let point = "type Point struct {\n x: int\n y: int\n}\n";
        ok(&format!(
            "{point}fn main() {{ let p = Point {{ x: 1, y: 2 }}\n let _: int = p.x + p.y }}"
        ));
        ok(&format!(
            "{point}fn main() {{ let x = 1\n let y = 2\n var p = Point {{ y, x }}\n p.x = 5\n p.y += p.x }}"
        ));
        ok(&format!(
            "{point}type Line struct {{ a: Point, b: Point }}\nfn len(l: Line) -> int {{ l.b.x - l.a.x }}\nfn main() {{ let _ = len(Line {{ a: Point {{ x: 0, y: 0 }}, b: Point {{ x: 3, y: 4 }} }}) }}"
        ));
        // Field types can refer to types declared later.
        ok(
            "type A struct { b: B }\ntype B struct { x: u8 }\nfn main() { let a = A { b: B { x: 1 } }\n let _: u8 = a.b.x }",
        );
        ok("type Unit struct {}\nfn main() { let _ = Unit {} }");
        let with = |body: &str| codes(&format!("{point}fn main() {{\n{body}\n}}"));
        assert_eq!(with("let _ = Point { x: 1 }"), ["E0221"]);
        assert_eq!(with("let _ = Point { x: 1, y: 2, z: 3 }"), ["E0224"]);
        assert_eq!(with("let _ = Point { x: 1, x: 2, y: 3 }"), ["E0223"]);
        assert_eq!(with("let _ = Point { x: true, y: 2 }"), ["E0202"]);
        assert_eq!(with("let _ = Nope { x: 1 }"), ["E0204"]);
        assert_eq!(
            with("let p = Point { x: 1, y: 2 }\n let _ = p.z"),
            ["E0224"]
        );
        assert_eq!(with("let p = Point { x: 1, y: 2 }\n p.x = 3"), ["E0208"]);
        assert_eq!(
            with("let p = Point { x: 1, y: 2 }\n println(\"{}\", p)"),
            ["E0218"]
        );
        assert_eq!(
            with("let p = Point { x: 1, y: 2 }\n let _ = p == p"),
            ["E0219"]
        );
        assert_eq!(
            codes("type P struct { x: int }\ntype P struct {}\nfn main() {}"),
            ["E0212"]
        );
        assert_eq!(
            codes("type P struct { x: int, x: bool }\nfn main() {}"),
            ["E0228"]
        );
        assert_eq!(codes("type P struct { x: Nope }\nfn main() {}"), ["E0204"]);
        assert_eq!(codes("type N struct { next: N }\nfn main() {}"), ["E0229"]);
        assert_eq!(
            codes("type A struct { b: (int, B) }\ntype B struct { a: A }\nfn main() {}"),
            ["E0229", "E0229"]
        );
    }

    const COUNTER: &str = "type Counter struct { n: int }
impl Counter {
    fn new() -> Self { Self { n: 0 } }
    fn get(&self) -> int { self.n }
    fn bump(&mut self) { self.n += 1 }
    fn add(&mut self, k: int) -> int { self.bump()
 self.n += k
 self.get() }
    fn into_n(self) -> int { self.n }
}
";

    fn with_counter(body: &str) -> Vec<&'static str> {
        codes(&format!("{COUNTER}fn main() {{\n{body}\n}}"))
    }

    #[test]
    fn methods() {
        assert_eq!(
            with_counter(
                "var c = Counter.new()\n c.bump()\n let _: int = c.add(2) + c.get()\n let _ = c.into_n()"
            ),
            Vec::<&str>::new()
        );
        assert_eq!(
            with_counter("let _ = Counter.new().get()"),
            Vec::<&str>::new()
        );
        assert_eq!(with_counter("let c = Counter.new()\n c.bump()"), ["E0302"]);
        assert_eq!(
            with_counter("let c = Counter.new()\n let _ = c.get()"),
            Vec::<&str>::new()
        );
        assert_eq!(with_counter("var c = Counter.new()\n c.nope()"), ["E0225"]);
        assert_eq!(
            with_counter("var c = Counter.new()\n let _ = c.new()"),
            ["E0232"]
        );
        assert_eq!(with_counter("let _ = Counter.get()"), ["E0232"]);
        assert_eq!(with_counter("let _ = Counter.missing()"), ["E0225"]);
        assert_eq!(
            with_counter("var c = Counter.new()\n let _ = c.add()"),
            ["E0203"]
        );
        assert_eq!(
            with_counter("var c = Counter.new()\n let _ = c.add(true)"),
            ["E0202"]
        );
        // Through `&self`, fields are read-only and `&mut self` methods can't be called.
        assert_eq!(
            codes(
                "type P struct { x: int }\nimpl P {\n fn f(&self) { self.x = 1 }\n}\nfn main() {}"
            ),
            ["E0302"]
        );
        assert_eq!(
            codes(
                "type P struct { x: int }\nimpl P {\n fn g(&mut self) {}\n fn f(&self) { self.g() }\n}\nfn main() {}"
            ),
            ["E0302"]
        );
        // `self` can be printed and passed on.
        ok(
            "type P struct { x: int }\nimpl P {\n fn show(&self) { println(\"{:?} {}\", self, self.x) }\n fn twice(&mut self) { self.show()\n self.show() }\n}\nfn main() { var p = P { x: 1 }\n p.twice() }",
        );
    }

    const POINT: &str = "type P struct { x: int, y: int }
impl P {
    fn sum(&self) -> int { self.x + self.y }
    fn shift(&mut self) { self.x += 1 }
}
type L struct { a: P, b: P }
";

    fn with_point(src: &str) -> Vec<&'static str> {
        codes(&format!("{POINT}{src}\nfn main() {{}}"))
    }

    #[test]
    fn references() {
        ok(&format!(
            "{POINT}fn swap(a: &mut int, b: &mut int) {{ let t = *a\n *a = *b\n *b = t }}\nfn main() {{ var x = 1\n var y = 2\n swap(&mut x, &mut y) }}"
        ));
        // Auto-deref through any number of references, for fields and methods.
        assert_eq!(
            with_point(
                "fn f(l: &mut L) -> int { l.a.x += 1\n l.b.shift()\n match &l { m => m.a.sum() + m.b.x } }"
            ),
            Vec::<&str>::new()
        );
        // `&mut self` methods reborrow through `&mut`.
        assert_eq!(
            with_point("fn f(p: &mut P) { p.shift()\n let _ = p.sum() }"),
            Vec::<&str>::new()
        );
        // The expected pointee type flows into the operand of `&`.
        assert_eq!(
            codes("fn f(x: &u8) {}\nfn main() { f(&200) }"),
            Vec::<&str>::new()
        );
        // References are printed as what they point to.
        assert_eq!(
            with_point("fn f(p: &P, n: &mut int) { println(\"{:?} {}\", p, n) }"),
            Vec::<&str>::new()
        );
        assert_eq!(body_codes("let x = 1\n let _ = *x"), ["E0219"]);
        assert_eq!(
            codes("fn f(a: &int, b: &int) -> bool { a == b }\nfn main() {}"),
            ["E0219"]
        );
        assert_eq!(codes("fn f(a: &int) -> int { a }\nfn main() {}"), ["E0202"]);
    }

    #[test]
    fn references_must_not_escape() {
        assert_eq!(
            codes("fn f() -> &int { panic(\"\") }\nfn main() {}"),
            ["E0310"]
        );
        assert_eq!(codes("type S struct { r: &int }\nfn main() {}"), ["E0310"]);
        assert_eq!(
            codes("type E enum { V(r: &mut int) }\nfn main() {}"),
            ["E0310"]
        );
        assert_eq!(codes("fn f(r: &&int) {}\nfn main() {}"), ["E0310"]);
        assert_eq!(codes("fn f(r: (int, &int)) {}\nfn main() {}"), ["E0310"]);
        assert_eq!(codes("fn f(r: &(int, &int)) {}\nfn main() {}"), ["E0310"]);
        assert_eq!(
            codes("fn f(r: &int) { let _: &int = r }\nfn main() {}"),
            ["E0310"]
        );
        assert_eq!(body_codes("var x = 1\n let _ = &x"), ["E0310"]);
        assert_eq!(body_codes("var x = 1\n let _ = (&mut x, 1)"), ["E0310"]);
        assert_eq!(
            codes("fn f(r: &int) { let _ = (r, 1) }\nfn main() {}"),
            ["E0310"]
        );
        assert_eq!(
            codes("fn f(r: &int) { let s = r }\nfn main() {}"),
            ["E0310"]
        );
        assert_eq!(
            with_point("fn f(l: &L) { let L { a, b: _ } = l }"),
            ["E0310"]
        );
        assert_eq!(with_point("fn f(p: P) -> int { (&p).sum() }"), ["E0310"]);
        // Call arguments, scrutinees and match bindings may hold references.
        assert_eq!(
            with_point(
                "fn g(p: &P) {}\nfn f(l: &L) { g(&l.a)\n match &l.a { q => g(q) }\n match l { L { a, .. } => g(a) }\n println(\"{}\", &l.a.x) }"
            ),
            Vec::<&str>::new()
        );
        // Copy fields bind by value through a reference, so `let` may
        // destructure one.
        assert_eq!(
            with_point("fn f(p: &P) -> int { let P { x, y } = p\n x + y }"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn mutation_through_references() {
        assert_eq!(codes("fn f(r: &int) { *r = 1 }\nfn main() {}"), ["E0302"]);
        assert_eq!(codes("fn f(r: &int) { *r += 1 }\nfn main() {}"), ["E0302"]);
        assert_eq!(with_point("fn f(p: &P) { p.x = 1 }"), ["E0302"]);
        assert_eq!(with_point("fn f(l: &L) { l.a.shift() }"), ["E0302"]);
        assert_eq!(
            with_point("fn g(r: &mut int) {}\nfn f(p: &P) { g(&mut p.x) }"),
            ["E0302"]
        );
        assert_eq!(
            codes("fn g(r: &mut int) {}\nfn main() { let x = 1\n g(&mut x) }"),
            ["E0302"]
        );
        // The parameter itself isn't `var`, but what it points to is mutable.
        assert_eq!(
            codes(
                "fn g(r: &mut int) {}\nfn f(r: &mut int) { *r = 2\n g(r)\n g(&mut *r) }\nfn main() {}"
            ),
            Vec::<&str>::new()
        );
        // A `&` anywhere on the way makes the place read-only.
        assert_eq!(
            with_point("fn f(l: &mut L) { match &l { m => m.a.x = 1 } }"),
            ["E0302"]
        );
        // A temporary may always be borrowed mutably.
        assert_eq!(
            codes("fn g(r: &mut int) {}\nfn main() { g(&mut 5) }"),
            Vec::<&str>::new()
        );
        // Plain assignment to a `let` is still E0208.
        assert_eq!(body_codes("let x = 1\n x = 2"), ["E0208"]);
    }

    #[test]
    fn moves_of_whole_variables_only() {
        // Whole variables move anywhere; scalars and references copy.
        assert_eq!(
            with_point(
                "fn take(l: L) {}\nfn f(p: P, l: L, r: &P) -> P { let (a, b) = (l, 1)\n take(a)\n let q = r.x\n match p { m => m } }"
            ),
            Vec::<&str>::new()
        );
        // E0305: out of a reference.
        assert_eq!(with_point("fn f(r: &P) -> P { *r }"), ["E0305"]);
        assert_eq!(with_point("fn f(l: &mut L) -> P { l.a }"), ["E0305"]);
        assert_eq!(
            with_point("fn f(r: &P) { match *r { q => {} } }"),
            ["E0305"]
        );
        assert_eq!(
            codes(
                "type C struct {}\nimpl C {\n fn eat(self) {}\n fn f(&self) { self.eat() }\n}\nfn main() {}"
            ),
            ["E0305"]
        );
        // E0306: out of a field.
        assert_eq!(with_point("fn f(l: L) -> P { l.b }"), ["E0306"]);
        assert_eq!(
            with_point("fn g() -> (P, int) { (P { x: 1, y: 2 }, 3) }\nfn f() -> P { g().0 }"),
            ["E0306"]
        );
        assert_eq!(
            with_point("fn f(t: (L, int)) { let L { a, b } = t.0 }"),
            ["E0306"]
        );
        assert_eq!(
            with_point("fn f(l: L) -> int { let P { x, y } = l.a\n x + y }"),
            Vec::<&str>::new(),
            "binding only Copy fields doesn't move"
        );
        assert_eq!(
            with_point("fn f(t: (P, int)) { match t.0 { q => {} } }"),
            ["E0306"]
        );
        // Not moves: borrows, printing, field reads, `.clone()`.
        assert_eq!(
            with_point(
                "fn g(p: &P) {}\nfn f(l: L) -> P { g(&l.a)\n println(\"{:?}\", l.b)\n let _ = l.a.x\n l.a.clone() }"
            ),
            Vec::<&str>::new()
        );
        // E0307: a guard moves a binding of its arm.
        assert_eq!(
            with_point(
                "fn take(p: P) -> bool { true }\nfn f(o: (P, int)) { match o { (p, _) if take(p) => {}\n _ => {} } }"
            ),
            ["E0307"]
        );
        assert_eq!(
            with_point("fn f(o: (P, int)) { match o { (p, _) if p.x > 0 => {}\n _ => {} } }"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn conflicting_borrows_in_a_call() {
        let fns = "fn two(a: &mut int, b: &mut int) {}\nfn mr(a: &mut P, k: int) {}\nfn sm(a: &P, b: &mut int) {}\nfn ss(a: &P, b: &P) {}\nfn mv(a: &P, p: P) {}\nfn get(a: &mut int) -> int { 1 }\nfn sk(k: int, a: &mut int) {}\n";
        let alias = |body: &str| {
            with_point(&format!(
                "{fns}fn f(r: &mut int) {{ var p = P {{ x: 1, y: 2 }}\n var n = 1\n {body} }}"
            ))
        };
        // Disjoint places, shared borrows, and borrows that end in a
        // nested call are fine.
        for body in [
            "two(&mut p.x, &mut p.y)",
            "ss(&p, &p)",
            "sm(&p, &mut n)",
            "mr(&mut p, n)",
            "sk(p.x, &mut p.x)",
            "sk(get(&mut n), &mut n)",
            "n = p.sum()",
            "two(r, &mut n)",
            "println(\"{:?} {}\", p, p.x)",
        ] {
            assert_eq!(alias(body), Vec::<&str>::new(), "in {body}");
        }
        assert_eq!(alias("two(&mut n, &mut n)"), ["E0303"]);
        assert_eq!(alias("two(r, r)"), ["E0303"]);
        assert_eq!(alias("two(&mut p.x, &mut p.x)"), ["E0303"]);
        assert_eq!(alias("mr(&mut p, p.x)"), ["E0303"]);
        assert_eq!(alias("mr(&mut p, p.sum())"), ["E0303"]);
        assert_eq!(alias("sm(&p, &mut p.x)"), ["E0303"]);
        assert_eq!(alias("mv(&p, p)"), ["E0303"]);
        assert_eq!(alias("two(&mut n, &mut { n = 2; n })"), ["E0303"]);
        assert_eq!(alias("println(\"{} {}\", n, { n = 2; 1 })"), ["E0303"]);
        // Receivers: `&mut self` conflicts with borrows passed alongside,
        // but is only reserved while its arguments are evaluated, so they
        // may read it (a two-phase borrow).
        let recv = |body: &str| {
            codes(&format!(
                "type C struct {{ n: int }}\nimpl C {{\n fn take(&mut self, o: &C) {{}}\n fn put(&mut self, k: int) {{}}\n fn eat(&mut self, o: C) {{}}\n}}\nfn main() {{ var c = C {{ n: 1 }}\n {body} }}"
            ))
        };
        assert_eq!(recv("c.put(c.n + 1)"), Vec::<&str>::new());
        assert_eq!(recv("c.take(&c)"), ["E0303"]);
        assert_eq!(recv("c.eat(c)"), ["E0303"]);
        assert_eq!(recv("c.put({ c.n = 2; 1 })"), ["E0303"]);
    }

    #[test]
    fn match_bindings_keep_their_place_borrowed() {
        let src = |body: &str| {
            with_point(&format!(
                "type T enum {{ Two(a: P, b: P), Zero }}\nfn take(t: T) {{}}\nfn touch(t: &mut T) {{}}\nfn look(t: &T) {{}}\nfn bad(t: &mut T) -> bool {{ true }}\nfn f(r: &mut T) {{ var t = T.Zero\n {body} }}"
            ))
        };
        // Through the bindings, and after the arm, anything goes.
        assert_eq!(
            src(
                "match &mut t { T.Two(a, b) => { a.shift()\n b.x = a.x }\n T.Zero => {} }\n touch(&mut t)\n t = T.Zero"
            ),
            Vec::<&str>::new()
        );
        // Shared bindings allow reads and shared borrows of the place.
        assert_eq!(
            src("if let T.Two(a, _) = &t { look(&t)\n println(\"{:?} {}\", t, a.x) }"),
            Vec::<&str>::new()
        );
        // Bindings that are copies borrow nothing.
        assert_eq!(
            src("match &mut t { T.Two(P { x, .. }, _) => { t = T.Zero }\n T.Zero => {} }"),
            Vec::<&str>::new()
        );
        assert_eq!(
            src("match &t { T.Two(a, _) => { t = T.Zero }\n T.Zero => {} }"),
            ["E0304"]
        );
        assert_eq!(
            src("match &t { T.Two(a, _) => take(t)\n T.Zero => {} }"),
            ["E0304"]
        );
        assert_eq!(src("if let T.Two(a, _) = &t { touch(&mut t) }"), ["E0304"]);
        assert_eq!(src("if let T.Two(a, _) = r { look(&*r) }"), ["E0304"]);
        assert_eq!(src("while let T.Two(a, _) = r { touch(r) }"), ["E0304"]);
        assert_eq!(src("if let T.Two(a, _) = &mut t { look(&t) }"), ["E0304"]);
        // Guards are part of the arm; changing the matched place in one is
        // E0308 instead.
        assert_eq!(
            src("match &mut t { T.Two(a, _) if bad(&mut t) => {}\n _ => {} }"),
            ["E0308"]
        );
        assert_eq!(
            src("match &mut t { T.Two(a, _) if { look(&t)\n true } => {}\n _ => {} }"),
            ["E0304"]
        );
        // A `&mut self` method call on an overlapping place.
        assert_eq!(
            src("if let T.Two(a, _) = &t { if let T.Two(c, d) = &mut t { c.shift() } }"),
            ["E0304"]
        );
    }

    #[test]
    fn clone_works_on_every_type() {
        ok(
            "type P struct { x: int }\nfn f(p: &P, t: (P, bool)) -> (P, int, (P, bool)) { (p.clone(), 1.clone(), t.clone()) }\nfn main() {}",
        );
        assert_eq!(body_codes("let _ = 1.clone(2)"), ["E0203"]);
        // A type's own `clone` method wins.
        ok(
            "type P struct { x: int }\nimpl P {\n fn clone(&self) -> int { self.x }\n}\nfn main() { let n: int = P { x: 1 }.clone() }",
        );
    }

    #[test]
    fn boxes() {
        // Recursive types through a box, auto-deref, `*b`, the expected
        // type flowing into `Box.new`, and deep `.clone()`.
        ok("type L enum { Cons(v: int, next: Box[L]), Nil }
type P struct { x: int }
impl P {
 fn get(&self) -> int { self.x }
 fn bump(&mut self) { self.x += 1 }
}
fn f(r: &mut Box[P], l: L) -> Box[L] {
 var b: Box[u8] = Box.new(1)
 *b += 1
 r.x = r.get() + 1
 r.bump()
 let c: Box[P] = r.clone()
 let n: u8 = Box.into_inner(b)
 Box.new(L.Cons(c.x + n.as_int(), Box.new(l)))
}
fn main() {}");
        assert_eq!(body_codes("let b: Box = Box.new(1)"), ["E0236"]);
        assert_eq!(body_codes("let b: Box[int, int] = Box.new(1)"), ["E0236"]);
        assert_eq!(body_codes("let b: bool[int] = true"), ["E0236"]);
        assert_eq!(body_codes("let b: Nope[int] = true"), ["E0204"]);
        assert_eq!(body_codes("let b: Box[&int] = Box.new(1)"), ["E0310"]);
        assert_eq!(body_codes("let b = Box.new(&1)"), ["E0310"]);
        assert_eq!(body_codes("let b = Box.new(1)\n*b = 2"), ["E0208"]);
        assert_eq!(body_codes("let n = Box.into_inner(1)"), ["E0202"]);
        assert_eq!(body_codes("let n = Box.new()"), ["E0203"]);
        assert_eq!(body_codes("let n = Box.open(1)"), ["E0225"]);
        assert_eq!(codes("type Box struct {}\nfn main() {}"), ["E0212"]);
        assert_eq!(codes("impl Box {}\nfn main() {}"), ["E0230"]);
        // Patterns don't look into boxes.
        assert_eq!(
            codes("type E enum { A, B }\nfn f(b: Box[E]) { match b { E.A => {} } }\nfn main() {}"),
            ["E0202"]
        );
        // Copy contents are copied out; anything else would be moved out
        // of the box.
        let with_p = |body: &str| {
            codes(&format!(
                "type P struct {{ x: int, b: Box[int] }}\nfn f(p: Box[P]) {{\n{body}\n}}\nfn main() {{}}"
            ))
        };
        assert_eq!(
            with_p("let x = p.x + *p.b\nlet y = (*p).x"),
            Vec::<&str>::new()
        );
        assert_eq!(with_p("let q = *p"), ["E0306"]);
        assert_eq!(with_p("let b = p.b"), ["E0306"]);
        assert_eq!(with_p("let b = Box.into_inner(p)"), Vec::<&str>::new());
    }

    #[test]
    fn option_and_result() {
        // Expected types flow into the variants and their fields; `Some`
        // infers its type; `?` and the methods give the payload types.
        ok("type P struct { x: int }
fn half(n: int) -> Option[u8] { if n % 2 == 0 { Some(1) } else { None } }
fn get(r: Result[P, bool]) -> Result[int, bool] {
 let p = r?
 Ok(p.x)
}
fn first(o: Option[Option[int]]) -> Option[int] { o? }
fn main() {
 let a = Some(P { x: 1 })
 let b: Result[Option[u8], (bool, char)] = Err((true, 'x'))
 let c: u8 = half(2).unwrap() + half(3).unwrap_or(5)
 let d: bool = a.is_some() && b.is_err()
 let e: Option[Option[u8]] = b.ok()
 match first(Some(None)) { Some(n) => {}, None => {} }
}");
        assert_eq!(body_codes("let o: Option = None"), ["E0236"]);
        assert_eq!(body_codes("let o: Result[int] = Ok(1)"), ["E0236"]);
        assert_eq!(body_codes("let o: Option[int, int] = None"), ["E0236"]);
        assert_eq!(body_codes("let o: Option[&int] = None"), ["E0310"]);
        assert_eq!(
            codes("fn f(r: &int) { let o = Some(r) }\nfn main() {}"),
            ["E0310"]
        );
        assert_eq!(body_codes("let o = None"), ["E0237"]);
        assert_eq!(body_codes("let o = Ok(1)"), ["E0237"]);
        assert_eq!(body_codes("let o = Err(1)"), ["E0237"]);
        assert_eq!(body_codes("let o: int = None"), ["E0202"]);
        assert_eq!(body_codes("let o = Some(1)\nlet x = o?"), ["E0238"]);
        assert_eq!(
            codes("fn f(o: Option[int]) -> Result[int, int] { Ok(o?) }\nfn main() {}"),
            ["E0238"]
        );
        assert_eq!(
            codes("fn f(r: Result[int, bool]) -> Result[int, int] { Ok(r?) }\nfn main() {}"),
            ["E0238"]
        );
        assert_eq!(
            codes("fn f(n: int) -> Option[int] { Some(n?) }\nfn main() {}"),
            ["E0238"]
        );
        assert_eq!(body_codes("let o = Some(1)\nlet _ = o.ok()"), ["E0225"]);
        assert_eq!(
            body_codes("let o = Some(1)\nlet _ = o.unwrap(1)"),
            ["E0203"]
        );
        // Built-in names can't be redefined.
        assert_eq!(codes("type Option struct {}\nfn main() {}"), ["E0212"]);
        assert_eq!(codes("impl Result {}\nfn main() {}"), ["E0230"]);
        // A pattern of the wrong enum, and the prelude names as bindings.
        assert_eq!(
            body_codes("match Some(1) { Ok(x) => {}, _ => {} }"),
            ["E0202"]
        );
        assert_eq!(body_codes("match 1 { None => {}, _ => {} }"), ["E0202"]);
    }

    #[test]
    fn user_variants_win_over_the_prelude() {
        let e = "type E enum { None, Some(v: bool) }\n";
        ok(&format!(
            "{e}fn f(x: E) -> int {{ match x {{ None => 0, Some(true) => 1, Some(_) => 2 }} }}\nfn main() {{ let a: E = None\n let b: E = Some(true)\n let c: Option[E] = Some(None)\n let d = Some(1) }}"
        ));
        // Without an expected `E`, `Some(true)` is an `Option[bool]`.
        assert_eq!(
            codes(&format!(
                "{e}fn main() {{ let a: E = Some(true)\n let b = Some(true)\n let c: E = b }}"
            )),
            ["E0202"]
        );
    }

    #[test]
    fn option_messages() {
        let t = texts("fn f(o: Option[int]) -> int { match o { Some(_) => 1 } }\nfn main() {}");
        assert!(t.contains("`None` not covered"), "{t}");
        let t = texts(
            "fn f(o: Option[Result[int, bool]]) -> int { match o { Some(Ok(_)) => 1, None => 0 } }\nfn main() {}",
        );
        assert!(t.contains("`Some(Err(_))` not covered"), "{t}");
        let t = texts("fn main() { let o = None }");
        assert!(t.contains("`let x: Option[int] = None`"), "{t}");
        let t = texts("fn f(r: Result[int, bool]) -> Result[int, char] { Ok(r?) }\nfn main() {}");
        assert!(t.contains("error types are never converted"), "{t}");
        assert!(
            t.contains("this function returns `Result[i64, char]`"),
            "{t}"
        );
        let t = texts("fn main() { let o = Some(1)\n let x = o? }");
        assert!(
            t.contains("can only be used in a function that returns an `Option`"),
            "{t}"
        );
        let t = texts("fn main() { let a = Some(Some(1))\n let b: Option[Option[bool]] = a }");
        assert!(
            t.contains("expected `Option[Option[bool]]`, found `Option[Option[i64]]`"),
            "{t}"
        );
    }

    #[test]
    fn reference_coercions() {
        // `&mut T` to `&T`, and references to boxes to references to their
        // contents, for functions, methods and associated functions.
        ok("type P struct { x: int }
impl P {
 fn new() -> P { P { x: 0 } }
 fn add(&mut self, o: &P) { self.x += o.x }
 fn both(a: &P, b: &mut P) -> int { a.x + b.x }
}
fn read(n: &int) -> int { *n }
fn bump(n: &mut int) { *n += 1 }
fn f(r: &mut int, b: &Box[int], mb: &mut Box[Box[int]], p: &mut Box[P]) {
 let _ = read(r) + read(b) + read(mb)
 bump(mb)
 var q = P.new()
 q.add(p)
 let _ = P.both(p, &mut q)
}
fn main() {}");
        let with = |body: &str| {
            codes(&format!(
                "fn read(n: &int) -> int {{ *n }}
fn bump(n: &mut int) {{ *n += 1 }}
fn two(a: &int, b: &int) {{}}
fn mix(a: &mut int, b: &int) {{}}
fn f(r: &int, m: &mut int, b: Box[int]) {{
{body}
}}
fn main() {{}}"
            ))
        };
        assert_eq!(with("bump(r)"), ["E0202"]);
        assert_eq!(with("let _ = read(b)"), ["E0202"]);
        assert_eq!(with("let _ = read(1)"), ["E0202"]);
        // A `&mut` passed as `&` lends shared; an explicit `&mut x` stays
        // a mutable borrow.
        assert_eq!(with("two(m, m)"), Vec::<&str>::new());
        assert_eq!(with("mix(m, m)"), ["E0303"]);
        assert_eq!(with("var x = 1\ntwo(&mut x, &x)"), ["E0303"]);
    }

    #[test]
    fn std_mem() {
        ok("type P struct { x: int }
fn f(r: &mut P) -> P {
 var a = 1
 var b = 2
 std.mem.swap(&mut a, &mut b)
 let n: u8 = std.mem.replace(&mut 5, 6)
 std.mem.replace(r, P { x: n.as_int() })
}
fn main() {}");
        assert_eq!(
            body_codes("var a = 1\nlet b = 2\nstd.mem.swap(&mut a, &b)"),
            ["E0202"]
        );
        assert_eq!(
            body_codes("var a = 1\nstd.mem.swap(&mut a, &mut a)"),
            ["E0303"]
        );
        assert_eq!(
            body_codes("let a = 1\nlet _ = std.mem.replace(&mut a, 2)"),
            ["E0302"]
        );
        assert_eq!(body_codes("var a = 1\nstd.mem.replace(&mut a)"), ["E0203"]);
        assert_eq!(
            body_codes("var a = 1\nlet _ = std.mem.take(&mut a)"),
            ["E0240"]
        );
        assert_eq!(body_codes("var a = 1\nstd.mem.forget(&mut a)"), ["E0225"]);
        assert_eq!(body_codes("std.fs.read(1)"), ["E0201"]);
        assert_eq!(body_codes("let s = std"), ["E0201"]);
        // A variable called `std` is an ordinary value.
        assert_eq!(
            codes(
                "type M struct { mem: int }\nfn main() { let std = M { mem: 1 }\n let _ = std.mem }"
            ),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn strings() {
        ok("type P struct { name: String }
fn f(p: &P, r: &mut String, c: Box[String]) -> Result[int, String] {
 var b = c
 var s = \"a\" + p.name + *b
 s += p.name
 s.push('x')
 r.push_str(&s)
 b.push_str(r)
 let _: bool = s == p.name && *r != \"b\" && s.is_empty()
 let n: int = s.len() + s.trim().to_upper().to_lower().len()
 let _: f64 = s.parse_float()?
 println(\"{} {:?} {}\", s, p.name, b)
 Ok(s.parse_int()? + n)
}
fn main() { var s = String.new()\n let _ = std.mem.take(&mut s)\n var o = Some(s.clone())\n let _ = std.mem.take(&mut o) }");
        // Of the arithmetic operators, only `+` and `+=` apply to strings.
        ok("fn main() { let _ = \"a\" < \"b\" }");
        assert_eq!(body_codes("var s = \"a\"\n s -= \"b\""), ["E0219"]);
        assert_eq!(body_codes("let _ = \"a\" + 'b'"), ["E0202"]);
        // `push` and `push_str` change the string.
        assert_eq!(body_codes("let s = \"a\"\n s.push('b')"), ["E0302"]);
        assert_eq!(
            codes("fn f(s: &String) { s.push_str(&\"b\") }\nfn main() {}"),
            ["E0302"]
        );
        assert_eq!(body_codes("var s = \"a\"\n s.push_str(&s)"), ["E0303"]);
        assert_eq!(body_codes("var s = \"a\"\n s.push_str('c')"), ["E0202"]);
        assert_eq!(
            body_codes("var s = \"a\"\n let _ = s + { s = \"c\"\n s }"),
            ["E0303"]
        );
        assert_eq!(body_codes("let s = \"a\"\n let _ = s.lines()"), ["E0225"]);
        assert_eq!(body_codes("let _ = String.from(\"a\")"), ["E0225"]);
        assert_eq!(body_codes("let _ = String.new(1)"), ["E0203"]);
        // Strings are moved, but the operands of `+` and `==` are only read.
        assert_eq!(
            codes("type P struct { name: String }\nfn f(p: P) -> String { p.name }\nfn main() {}"),
            ["E0306"]
        );
        assert_eq!(
            codes(
                "type P struct { name: String }\nfn f(p: P) -> bool { p.name + p.name == p.name }\nfn main() {}"
            ),
            Vec::<&str>::new()
        );
        assert_eq!(
            body_codes("var s = \"a\"\n match &mut s { t => { let _ = s + \"b\" } }"),
            ["E0304"]
        );
        // `String` is a built-in type name.
        assert_eq!(codes("type String struct {}\nfn main() {}"), ["E0212"]);
        assert_eq!(codes("impl String {}\nfn main() {}"), ["E0230"]);
        assert_eq!(codes("fn f(s: String[int]) {}\nfn main() {}"), ["E0236"]);
        let t = texts("fn main() { let s = \"a\"\n println(s)\n panic(s) }");
        assert!(t.contains("println(\"{}\", s)"), "{t}");
        assert!(t.contains("panic(\"{}\", s)"), "{t}");
    }

    #[test]
    fn vectors() {
        ok("type Tree struct { kids: Vec[Tree], name: String }
fn f(t: &mut Tree, v: &Vec[int]) -> Option[Tree] {
 let n: int = v[0] + v.len()
 t.kids.push(Tree { kids: Vec.new(), name: \"a\" })
 t.kids[n].name.push('x')
 let _: bool = t.kids[0].kids.is_empty() && v.contains(&n)
 let w: Vec[Vec[int]] = vec[vec[1], vec[]]
 let _: int = w[0][0]
 let _: Vec[char] = t.name.chars()
 let _: Vec[String] = t.name.split_whitespace()
 println(\"{:?} {:?}\", w, v)
 t.kids.pop()
}
fn main() { var v = vec[\"a\"]\n let _ = std.mem.take(&mut v)\n let _ = std.mem.replace(&mut v[0], \"b\") }");
        // An empty vector needs its element type from the context.
        assert_eq!(body_codes("let _ = vec[]"), ["E0237"]);
        assert_eq!(body_codes("let _ = Vec.new()"), ["E0237"]);
        assert_eq!(body_codes("let _: Vec[int] = vec[]"), Vec::<&str>::new());
        assert_eq!(body_codes("let _: int = vec[]"), ["E0202"]);
        assert_eq!(body_codes("let _ = vec[1, true]"), ["E0202"]);
        // Indices are `int`s, and only vectors are indexed.
        assert_eq!(
            body_codes("let v = vec[1]\n let i: u8 = 0\n let _ = v[i]"),
            ["E0202"]
        );
        assert_eq!(body_codes("let s = \"a\"\n let _ = s[0]"), ["E0219"]);
        // Methods that change the vector need a `var`.
        assert_eq!(body_codes("let v = vec[1]\n v.push(2)"), ["E0302"]);
        assert_eq!(body_codes("let v = vec[1]\n v[0] = 2"), ["E0208"]);
        assert_eq!(body_codes("var v = vec[1]\n v.push(true)"), ["E0202"]);
        assert_eq!(body_codes("var v = vec[1]\n v.sort()"), ["E0225"]);
        assert_eq!(body_codes("let _ = Vec.with_capacity(1)"), ["E0225"]);
        assert_eq!(
            codes("type P struct {}\nfn main() { let v = vec[P {}]\n let _ = v.contains(&P {}) }"),
            ["E0219"]
        );
        // Elements can't be moved out, and two indices may name one element.
        assert_eq!(body_codes("let v = vec[\"a\"]\n let _s = v[0]"), ["E0306"]);
        assert_eq!(
            body_codes("let v = vec[1]\n let _ = v[0]"),
            Vec::<&str>::new()
        );
        assert_eq!(
            codes(
                "fn f(a: &mut int, b: &int) {}\nfn main() { var v = vec[1, 2]\n f(&mut v[0], &v[1]) }"
            ),
            ["E0303"]
        );
        assert_eq!(
            codes("fn f(a: &int, b: &int) {}\nfn main() { let v = vec[1, 2]\n f(&v[0], &v[1]) }"),
            Vec::<&str>::new()
        );
        assert_eq!(
            body_codes("var v = vec[1]\n match &v[0] { x => v.push(*x) }"),
            ["E0304"]
        );
        // Vectors own their elements, so they can't hold references.
        assert_eq!(codes("fn f(v: Vec[&int]) {}\nfn main() {}"), ["E0310"]);
        assert_eq!(body_codes("let n = 1\n let _ = vec[&n]"), ["E0310"]);
        assert_eq!(body_codes("let v = vec[1]\n println(\"{}\", v)"), ["E0218"]);
        // `Vec` is a built-in type name.
        assert_eq!(codes("type Vec struct {}\nfn main() {}"), ["E0212"]);
        assert_eq!(codes("fn f(v: Vec) {}\nfn main() {}"), ["E0236"]);
        assert_eq!(
            codes("type T struct { t: Option[T] }\nfn main() {}"),
            ["E0229"]
        );
    }

    #[test]
    fn for_loops() {
        ok("type P struct { v: Vec[String] }
fn f(p: &mut P, r: &Vec[(int, String)], b: Box[Vec[int]]) -> int {
 var n: u8 = 0
 for i in 0..n { n += i }
 for i in 1..3 { let _: int = i }
 for s in &mut p.v { s.push('x')\n let _: int = s.len() }
 for (k, s) in r { let _: int = k + s.len() }
 for x in &b { let _: int = *x }
 for c in &p.v[0].chars() { let _: char = *c }
 var m = 0
 for x in &mut vec[1, 2] { *x += 1\n m += *x\n if m > 2 { break }\n continue }
 m
}
fn main() {}");
        // A literal bound takes the other bound's type; both must agree.
        assert_eq!(
            body_codes("let n: u8 = 1\n for i in 0..n { let _: u8 = i }"),
            Vec::<&str>::new()
        );
        assert_eq!(
            body_codes("let n: u8 = 1\n let m: i16 = 2\n for _ in n..m {}"),
            ["E0202"]
        );
        // The loop variable is a reference to the element, and only a
        // `&mut` target lets it change the element.
        assert_eq!(
            body_codes("let v = vec[1]\n for x in &v { let _: int = x }"),
            ["E0202"]
        );
        assert_eq!(
            body_codes("var v = vec[1]\n for x in &v { *x = 2 }"),
            ["E0302"]
        );
        assert_eq!(
            codes(
                "fn f(v: &&mut Vec[int]) {}\nfn g(v: &mut Vec[int]) { for x in &v { *x = 2 } }\nfn main() {}"
            ),
            ["E0310", "E0302"]
        );
        // Ranges, vectors and receivers are iterable, by value or through
        // a reference; a vector in a box only through a reference.
        assert_eq!(
            body_codes("let v = vec[1]\n for x in v {}"),
            [] as [&str; 0]
        );
        assert_eq!(body_codes("for x in 0..=3 {}"), [] as [&str; 0]);
        assert_eq!(
            body_codes(
                "let (tx, rx) = chan[int](1)\n for x in &rx { let _: int = x }\n for x in rx {}"
            ),
            [] as [&str; 0]
        );
        assert_eq!(
            body_codes("let (tx, rx) = chan[int](1)\n for x in tx {}"),
            ["E0239"]
        );
        assert_eq!(body_codes("for x in 3 {}"), ["E0239"]);
        assert_eq!(body_codes("for x in &\"ab\" {}"), ["E0239"]);
        assert_eq!(body_codes("for x in 'a'..'c' {}"), ["E0239"]);
        assert_eq!(body_codes("for x in Box.new(vec[1]) {}"), ["E0239"]);
        let t = texts("fn main() { let names = Box.new(vec[\"a\"])\n for n in names {} }");
        assert!(t.contains("iterate over `&names` or `&mut names`"), "{t}");
        // `break` in a `for` has no value; the pattern can't fail.
        assert_eq!(body_codes("for i in 0..2 { break i }"), ["E0210"]);
        assert_eq!(body_codes("for 1 in 0..2 {}"), ["E0403"]);
        // The loop variable borrows the vector for the whole body.
        assert_eq!(
            body_codes("var v = vec[1]\n for x in &v { v.push(*x) }"),
            ["E0304"]
        );
        assert_eq!(
            body_codes("var v = vec[1]\n for x in &mut v { *x = v.len() }"),
            ["E0304"]
        );
        assert_eq!(
            body_codes("var v = vec[1]\n for x in &v { let _ = v.len() + v[0] + *x }"),
            Vec::<&str>::new()
        );
        assert_eq!(
            body_codes("var v = vec[1]\n for _ in &mut v { for _ in &v {} }"),
            ["E0304"]
        );
        // A temporary target is no variable's.
        assert_eq!(
            body_codes("var v = vec[1]\n for x in &v.clone() { v.push(*x) }"),
            Vec::<&str>::new()
        );
        let t = texts("fn main() { var v = vec[1]\n for x in &v { v.clear() } }");
        assert!(
            t.contains("cannot borrow `v` as mutable while the loop variable `x` borrows it"),
            "{t}"
        );
        assert!(
            t.contains("the loop variable `x` borrows from `v` until the end of the loop"),
            "{t}"
        );
    }

    #[test]
    fn std_mem_take() {
        assert_eq!(
            body_codes("var s = \"a\"\n let t: String = std.mem.take(&mut s)"),
            Vec::<&str>::new()
        );
        assert_eq!(
            body_codes("var s = \"a\"\n let _ = std.mem.take(&s)"),
            ["E0202"]
        );
        assert_eq!(
            body_codes("let s = \"a\"\n let _ = std.mem.take(&mut s)"),
            ["E0302"]
        );
        assert_eq!(
            body_codes("var s = \"a\"\n let _ = std.mem.take(&mut s, 1)"),
            ["E0203"]
        );
        assert_eq!(
            body_codes("var r: Result[int, int] = Ok(1)\n let _ = std.mem.take(&mut r)"),
            ["E0240"]
        );
        let t = texts("fn main() { var b = Box.new(1)\n let _ = std.mem.take(&mut b) }");
        assert!(t.contains("can't be used on a `Box[i64]`"), "{t}");
        assert!(t.contains("std.mem.replace"), "{t}");
    }

    #[test]
    fn input_and_files() {
        ok(
            "fn first(path: &mut String, b: Box[String]) -> Result[String, String] {
 let text: String = read_file(path)?
 let _ = read_file(&b)
 let _ = read_file(&(text + \"x\"))
 let line: Option[String] = read_line()
 while let Some(l) = read_line() { println(\"{}\", l) }
 Ok(line.unwrap_or(text))
}
fn main() {}",
        );
        assert_eq!(body_codes("let _ = read_line(1)"), ["E0203"]);
        assert_eq!(body_codes("let _ = read_file()"), ["E0203"]);
        assert_eq!(body_codes("let _ = read_file(\"a\")"), ["E0202"]);
        assert_eq!(body_codes("let _: Option[int] = read_line()"), ["E0202"]);
        assert_eq!(body_codes("let f = read_file"), ["E0207"]);
        // The path is borrowed, not moved.
        assert_eq!(
            body_codes("let p = \"a\"\n let _ = read_file(&p)\n let _ = p"),
            Vec::<&str>::new()
        );
        // A function of the program with the same name wins.
        ok("fn read_line() -> int { 1 }\nfn main() { let _: int = read_line() }");
    }

    #[test]
    fn impl_errors() {
        assert_eq!(codes("impl Nope {}\nfn main() {}"), ["E0204"]);
        assert_eq!(codes("impl int {}\nfn main() {}"), ["E0230"]);
        assert_eq!(
            codes("type P struct {}\nimpl P {\n fn a(&self) {}\n fn a(&self) {}\n}\nfn main() {}"),
            ["E0212"]
        );
        assert_eq!(codes("fn f(&self) {}\nfn main() {}"), ["E0231"]);
        assert_eq!(codes("fn f() -> Self { 1 }\nfn main() {}"), ["E0204"]);
        assert_eq!(codes("fn main() { let _ = self }"), ["E0201"]);
        // Methods are not free functions, and free functions are not methods.
        assert_eq!(
            codes(
                "type P struct {}\nimpl P {\n fn new() -> P { P {} }\n}\nfn main() { let _ = new() }"
            ),
            ["E0201"]
        );
        // Different types may have methods with the same name.
        ok(
            "type A struct {}\ntype B struct {}\nimpl A { fn f(&self) {} }\nimpl B { fn f(&self) {} }\nfn main() { A {}.f()\n B {}.f() }",
        );
    }

    /// The hints of every diagnostic reported for `src`.
    fn hints(src: &str) -> Vec<String> {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        check(&m, &interner, &mut diags);
        diags.iter().flat_map(|d| d.hints.clone()).collect()
    }

    #[test]
    fn immutable_hints_fit_the_binding() {
        let var_hint = "declare it with `var` to make it mutable";
        assert_eq!(hints("fn main() { let x = 1\n x = 2 }"), [var_hint]);
        let h = hints("fn f(x: int) { x = 2 }\nfn main() {}");
        assert_eq!(
            h,
            ["a parameter can't be declared with `var`; copy it into one first: `var x = x`"]
        );
        let h = hints(
            "type P struct { x: int }\nimpl P {\n fn f(self) { self.x = 5 }\n}\nfn main() {}",
        );
        assert_eq!(
            h,
            ["`self` can't be declared with `var`; copy it into one first: `var s = self`"]
        );
        let h = hints(
            "type P struct { x: int }\nimpl P {\n fn g(&mut self) {}\n fn f(self) { self.g() }\n}\nfn main() {}",
        );
        assert_eq!(
            h,
            ["`self` can't be declared with `var`; copy it into one first: `var s = self`"]
        );
        // `&mut` of a `&mut` parameter: the parameter itself is the
        // reference that's wanted.
        let h = hints("fn f(v: &mut Vec[int]) { for x in &mut v { *x += 1 } }\nfn main() {}");
        assert_eq!(
            h,
            ["`v` is already a `&mut` reference; use `v` itself instead of `&mut v`"]
        );
    }

    #[test]
    fn mismatch_hints() {
        let with = |body: &str| {
            hints(&format!(
                "type P struct {{ x: int }}\nfn look(p: &P) {{}}\nfn grow(p: &mut P) {{}}\nfn wide(n: i64) {{}}\nfn mk() -> P {{ P {{ x: 1 }} }}\nfn main() {{\n{body}\n}}"
            ))
        };
        // A value where a reference is expected: borrow it.
        assert_eq!(with("let p = P { x: 1 }\nlook(p)"), ["borrow it: `&p`"]);
        assert_eq!(with("var p = P { x: 1 }\ngrow(p)"), ["borrow it: `&mut p`"]);
        assert_eq!(with("look(mk())"), ["borrow it with `&`"]);
        // `&mut p` needs a `p` that may be changed.
        assert_eq!(
            with("let p = P { x: 1 }\ngrow(p)"),
            ["declare `p` with `var`, then borrow it: `&mut p`"]
        );
        assert_eq!(
            hints("fn grow(n: &mut int) {}\nfn f(n: int) { grow(n) }\nfn main() {}"),
            [
                "a parameter can't be declared with `var`; copy it into one first: `var n = n`, then borrow it: `&mut n`"
            ]
        );
        assert_eq!(
            hints("fn grow(n: &mut int) {}\nfn f(r: &(int, int)) { grow(r.0) }\nfn main() {}"),
            ["give `r` a `&mut` type to modify what it points to"]
        );
        // Between numeric types: convert.
        assert_eq!(
            with("let a: i32 = 1\nlet b: i64 = a"),
            ["convert it: `a.as_i64()`"]
        );
        assert_eq!(
            with("let p = (1.5, 2)\nwide(p.0)"),
            ["convert it: `p.0.as_i64()`"]
        );
        assert_eq!(
            with("let a: u8 = 1\nwide(a + 1)"),
            ["convert it with `.as_i64()`"]
        );
        assert_eq!(
            with("let a: f32 = 1.0\nlet b: f64 = 2.0\nlet c = b + a"),
            ["convert it: `a.as_f64()`"]
        );
        // An integer literal where a float is expected.
        assert_eq!(
            with("let y: f64 = 1"),
            ["write it as a float literal: `1.0`"]
        );
        assert_eq!(
            with("let y: f32 = -20"),
            ["write it as a float literal: `-20.0`"]
        );
        assert_eq!(
            with("let y = 2.5\nlet z = y * 2"),
            ["write it as a float literal: `2.0`"]
        );
        // No mechanical fix: no hint.
        assert!(with("let y: i32 = 1.5").is_empty());
        assert!(with("let y: bool = 1").is_empty());
        assert!(with("let y: String = 1").is_empty());
    }

    #[test]
    fn similar_name_hints() {
        let src = |body: &str| {
            format!(
                "type Point struct {{ alpha: int }}\ntype Shape enum {{ Circle, Square }}\nimpl Point {{\n fn length(&self) -> int {{ self.alpha }}\n fn origin() -> Point {{ Point {{ alpha: 0 }} }}\n}}\nfn main() {{\nlet count = 1\nlet p = Point {{ alpha: 1 }}\nlet v = vec[1]\nlet s = \"s\"\nlet o = Some(1)\n{body}\n}}"
            )
        };
        let similar = |body: &str| hints(&src(body)).into_iter().next().unwrap_or_default();
        let exists = |name: &str| format!("a similar name exists: `{name}`");
        // Variables, functions, types, fields, methods and variants.
        assert_eq!(similar("let _ = cont + 1"), exists("count"));
        assert_eq!(similar("printn(\"x\")"), exists("print"));
        assert_eq!(similar("let _: Pointt = p"), exists("Point"));
        assert_eq!(similar("let _: Strin = s"), exists("String"));
        assert_eq!(similar("let _ = Pont { alpha: 1 }"), exists("Point"));
        assert_eq!(similar("let _ = p.alpah"), exists("alpha"));
        assert_eq!(similar("let _ = Point { alpah: 1 }"), exists("alpha"));
        assert_eq!(similar("let Point { alpah } = p"), exists("alpha"));
        assert_eq!(similar("let _ = p.lenght()"), exists("length"));
        assert_eq!(similar("let _ = Point.orgin()"), exists("origin"));
        assert_eq!(similar("let _ = Shape.Circel"), exists("Circle"));
        assert_eq!(
            similar("match Shape.Circle { Shape.Circel => {}\n _ => {} }"),
            exists("Circle")
        );
        assert_eq!(similar("v.pusj(2)"), exists("push"));
        assert_eq!(similar("let _ = s.trm()"), exists("trim"));
        assert_eq!(similar("let _ = o.unwrp()"), exists("unwrap"));
        // Too different, or too short to tell.
        assert_eq!(similar("let _ = total + 1"), "");
        assert_eq!(similar("let _ = cn + 1"), "");
    }

    #[test]
    fn method_named_as_a_field_hints() {
        let h = hints(
            "type P struct { x: int }\nimpl P {\n fn area(&self) -> int { 1 }\n fn scale(&mut self, k: int) {}\n}\nfn main() {\nlet p = P { x: 1 }\nlet v = vec[1]\nlet s = \"s\"\nlet a = p.area\nlet b = p.scale\nlet c = v.len\nlet d = s.push_str\nlet e = Some(1).unwrap\nlet o = Some(1)\nlet q = o.unwrap\nlet f = p.clone\nlet n = 1\nlet g = n.as_f64\nlet h = p.as_f64\n}",
        );
        assert_eq!(
            h,
            [
                "`area` is a method; call it: `p.area()`",
                "`scale` is a method; call it: `p.scale(..)`",
                "`len` is a method; call it: `v.len()`",
                "`push_str` is a method; call it: `s.push_str(..)`",
                "`unwrap` is a method; call it with parentheses: `.unwrap()`",
                "`unwrap` is a method; call it: `o.unwrap()`",
                "`clone` is a method; call it: `p.clone()`",
                "`as_f64` is a method; call it: `n.as_f64()`",
            ]
        );
    }

    #[test]
    fn primary_labels_are_not_empty() {
        let src = "type S enum { C(r: f64), E }\ntype P struct { x: int, y: int }\nfn main() {\n let _ = S { r: 1.0 }\n let _ = S.C\n let _ = S.E()\n let _ = P { x: 1 }\n let P { x } = P { x: 1, y: 2 }\n let _ = match S.E { C(a, b) => 1, _ => 2 }\n}";
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        check(&m, &interner, &mut diags);
        let got: Vec<(&str, String)> = diags
            .iter()
            .map(|d| {
                let label = d.labels.iter().find(|l| l.primary).unwrap();
                (d.code, label.message.clone())
            })
            .collect();
        assert_eq!(
            got.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
            ["E0235", "E0235", "E0235", "E0221", "E0221", "E0405"]
        );
        for (code, label) in got {
            assert!(!label.is_empty(), "{code} has an empty primary label");
        }
    }
}
