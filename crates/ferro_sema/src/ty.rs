//! Interned semantic types. A `Ty` is a small copyable id into a `TyCtx`;
//! two types are equal exactly when their ids are equal.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::PackageId;

use crate::endless::EndlessField;
use crate::traits::{Bound, ImplDef, ImplId, TraitDef, TyCtor};

/// An interned type. Compare with `==`; look up its structure with
/// `TyCtx::kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ty(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntTy {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
}

impl IntTy {
    pub const ALL: [IntTy; 8] = [
        IntTy::I8,
        IntTy::I16,
        IntTy::I32,
        IntTy::I64,
        IntTy::U8,
        IntTy::U16,
        IntTy::U32,
        IntTy::U64,
    ];

    pub fn name(self) -> &'static str {
        match self {
            IntTy::I8 => "i8",
            IntTy::I16 => "i16",
            IntTy::I32 => "i32",
            IntTy::I64 => "i64",
            IntTy::U8 => "u8",
            IntTy::U16 => "u16",
            IntTy::U32 => "u32",
            IntTy::U64 => "u64",
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            IntTy::I8 | IntTy::U8 => 8,
            IntTy::I16 | IntTy::U16 => 16,
            IntTy::I32 | IntTy::U32 => 32,
            IntTy::I64 | IntTy::U64 => 64,
        }
    }

    pub fn signed(self) -> bool {
        matches!(self, IntTy::I8 | IntTy::I16 | IntTy::I32 | IntTy::I64)
    }

    pub fn min(self) -> i128 {
        if self.signed() {
            -(1i128 << (self.bits() - 1))
        } else {
            0
        }
    }

    pub fn max(self) -> i128 {
        if self.signed() {
            (1i128 << (self.bits() - 1)) - 1
        } else {
            (1i128 << self.bits()) - 1
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatTy {
    F32,
    F64,
}

impl FloatTy {
    pub fn name(self) -> &'static str {
        match self {
            FloatTy::F32 => "f32",
            FloatTy::F64 => "f64",
        }
    }
}

/// Which end of a channel a handle is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChanEnd {
    Sender,
    Receiver,
}

impl ChanEnd {
    /// The name of the type: `Sender`.
    pub fn name(self) -> &'static str {
        match self {
            ChanEnd::Sender => "Sender",
            ChanEnd::Receiver => "Receiver",
        }
    }
}

/// The structure of a type. `Never` is the type of `return`, `break`,
/// `continue` and `panic(...)`; it coerces to every type. `Error` marks an
/// expression whose type could not be determined (an error was already
/// reported).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TyKind {
    Int(IntTy),
    Float(FloatTy),
    Bool,
    /// A Unicode scalar value.
    Char,
    Unit,
    /// `(A, B)`; never empty (the empty tuple is `Unit`).
    Tuple(Vec<Ty>),
    /// A struct or enum: one with no parameters, or an instance of a
    /// template (`Stack[int]`, `Option[bool]`).
    Adt(AdtId),
    /// A type parameter, `T`, inside the generic item that declares it.
    /// Nothing is known about it but its bounds, so every question about
    /// it gets the strictest answer.
    Param(ParamId),
    /// `&T` (`false`) or `&mut T` (`true`). References are values, but
    /// they may only live in parameters and pattern bindings (E0310).
    Ref(bool, Ty),
    /// `Box[T]`: a `T` on the heap, owned by the box. It is freed when the
    /// box is dropped.
    Box(Ty),
    /// `String`: owned UTF-8 text on the heap, freed when the string is
    /// dropped.
    String,
    /// `Vec[T]`: a growable list of `T`s on the heap, owned by the vector.
    /// Its elements are dropped, in order, when it is dropped.
    Vec(Ty),
    /// `fn(A) -> B`, or `mut fn(A) -> B` for one that may change what it
    /// holds: a function, owned like a box, with what it captured. `sig`
    /// is the types of the parameters, then the result.
    Fn {
        mutable: bool,
        sig: Vec<Ty>,
    },
    /// `&fn(A) -> B` or `&mut fn(A) -> B`: a function, lent for one call.
    /// It may hold references, so like a reference it can only be a
    /// parameter. It isn't a `Ref`: there is no function behind it to name,
    /// so it can't be dereferenced, assigned through or swapped.
    FnRef {
        mutable: bool,
        sig: Vec<Ty>,
    },
    /// `Rc[T]`: a handle to a `T` on the heap that other handles may
    /// share. The `T` can't change, and is dropped with the last handle.
    Rc(Ty),
    /// `Task[T]`: a handle to a goroutine that gives a `T`, made by `go`.
    /// `join` waits for the value; dropping the handle lets the goroutine
    /// go on alone. It can't be cloned, so one goroutine at most joins it.
    Task(Ty),
    /// `Mutex[T]`: a `T` on the heap that one goroutine at a time may
    /// change, inside `m.lock(f)`. It can't be cloned.
    Mutex(Ty),
    /// `Sender[T]` or `Receiver[T]`: a handle to one end of a channel of
    /// `T`s. A clone is another handle to the same channel. The channel
    /// is freed with the last handle of either kind, and drops the values
    /// still in it then.
    Chan(ChanEnd, Ty),
    /// `dyn Trait`: a value of any type with this trait. Its size isn't
    /// known, so it is only ever the direct contents of a box, an `Rc` or a
    /// reference (E0269). Each of those is a pointer with a table of what
    /// the type can do.
    Dyn(Bound),
    /// What a closure captures, in the order of `ClosureInfo::captures`: a
    /// reference for a variable that it borrows. Only lowering makes these.
    Env(Vec<Ty>),
    Never,
    Error,
}

/// What a function type says: see `TyCtx::fn_ty`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FnTy {
    /// A `mut fn` or `&mut fn`: calling it needs unshared access.
    pub mutable: bool,
    /// A `&fn` or `&mut fn`.
    pub borrowed: bool,
    pub params: Vec<Ty>,
    pub ret: Ty,
}

impl Ty {
    pub const I8: Ty = Ty(0);
    pub const I16: Ty = Ty(1);
    pub const I32: Ty = Ty(2);
    pub const I64: Ty = Ty(3);
    pub const U8: Ty = Ty(4);
    pub const U16: Ty = Ty(5);
    pub const U32: Ty = Ty(6);
    pub const U64: Ty = Ty(7);
    pub const F32: Ty = Ty(8);
    pub const F64: Ty = Ty(9);
    pub const BOOL: Ty = Ty(10);
    pub const CHAR: Ty = Ty(11);
    pub const UNIT: Ty = Ty(12);
    pub const NEVER: Ty = Ty(13);
    pub const ERROR: Ty = Ty(14);
    pub const STRING: Ty = Ty(15);

    /// How many types `TyCtx::new` makes after the ones above: the
    /// parameters of `Option` and `Result`.
    pub const BUILTIN_PARAMS: u32 = 3;
}

/// A type parameter. Ids are unique in the whole program: the `T` of two
/// functions are different types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParamId(pub u32);

#[derive(Clone, Debug)]
pub struct ParamDef {
    pub name: String,
    /// The span of the name in the declaration; empty for the parameters
    /// of `Option` and `Result`.
    pub span: Span,
    pub bounds: Vec<Bound>,
}

/// The package that a type or trait is declared in, and whether it is
/// `pub`. The built-in ones have none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Home {
    pub package: PackageId,
    pub public: bool,
}

/// A generic struct or enum, such as `Stack[T]`. Its fields mention its
/// own parameters. `TyCtx::instance` makes types from it.
#[derive(Clone, Debug)]
pub struct AdtTemplate {
    /// The name without parameters: `Stack`.
    pub name: String,
    pub span: Span,
    pub home: Option<Home>,
    pub params: Vec<ParamId>,
    pub kind: AdtKind,
    pub builtin: Option<BuiltinEnum>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TemplateId(pub u32);

impl TemplateId {
    pub const OPTION: TemplateId = TemplateId(0);
    pub const RESULT: TemplateId = TemplateId(1);
}

/// Index into `TyCtx::adts()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AdtId(pub u32);

/// A user-defined type without parameters, or an instance of a template.
#[derive(Clone, Debug)]
pub struct AdtDef {
    /// The name without type arguments: `Point`, or `Stack` for
    /// `Stack[int]`. `TyCtx::display` writes the whole type.
    pub name: String,
    /// The span of the name in the declaration; empty for a built-in enum.
    pub span: Span,
    pub home: Option<Home>,
    pub kind: AdtKind,
    /// Which built-in enum this is an instance of, if any.
    pub builtin: Option<BuiltinEnum>,
    /// The template and type arguments this is an instance of, if any.
    pub generic: Option<(TemplateId, Vec<Ty>)>,
}

/// The built-in generic enums. They are templates like the program's own,
/// with instances made by `TyCtx::option` and `TyCtx::result`. Their variants are written without the enum's name,
/// and each variant field is called `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltinEnum {
    /// `Option[T]`: `None` (variant 0) or `Some(T)` (variant 1).
    Option,
    /// `Result[T, E]`: `Ok(T)` (variant 0) or `Err(E)` (variant 1).
    Result,
}

impl BuiltinEnum {
    pub const NONE: u32 = 0;
    pub const SOME: u32 = 1;
    pub const OK: u32 = 0;
    pub const ERR: u32 = 1;

    /// The built-in enum that has a variant called `sym`: `Option` for
    /// `Some` and `None`, `Result` for `Ok` and `Err`.
    pub fn of_variant(sym: Symbol) -> Option<BuiltinEnum> {
        match sym {
            Symbol::SOME | Symbol::NONE => Some(BuiltinEnum::Option),
            Symbol::OK | Symbol::ERR => Some(BuiltinEnum::Result),
            _ => None,
        }
    }

    /// `Option` or `Result`.
    pub fn name(self) -> &'static str {
        match self {
            BuiltinEnum::Option => "Option",
            BuiltinEnum::Result => "Result",
        }
    }

    /// The variant that holds a value, which `?` and `unwrap` take out:
    /// `Some` or `Ok`.
    pub fn success(self) -> u32 {
        match self {
            BuiltinEnum::Option => BuiltinEnum::SOME,
            BuiltinEnum::Result => BuiltinEnum::OK,
        }
    }

    /// The other variant, which `?` returns early with: `None` or `Err`.
    pub fn failure(self) -> u32 {
        match self {
            BuiltinEnum::Option => BuiltinEnum::NONE,
            BuiltinEnum::Result => BuiltinEnum::ERR,
        }
    }
}

#[derive(Clone, Debug)]
pub enum AdtKind {
    Struct(Vec<FieldDef>),
    Enum(Vec<VariantDef>),
}

#[derive(Clone, Debug)]
pub struct FieldDef {
    pub name: String,
    pub sym: Symbol,
    pub ty: Ty,
    /// Whether every package that knows the type may use it.
    pub public: bool,
}

impl AdtKind {
    /// The type of every field, over all variants.
    pub fn all_field_tys(&self) -> Vec<Ty> {
        match self {
            AdtKind::Struct(fields) => fields.iter().map(|f| f.ty).collect(),
            AdtKind::Enum(variants) => variants
                .iter()
                .flat_map(|v| v.fields.iter().map(|f| f.ty))
                .collect(),
        }
    }

    /// An enum's variants; empty for a struct.
    pub fn variants(&self) -> &[VariantDef] {
        match self {
            AdtKind::Struct(_) => &[],
            AdtKind::Enum(variants) => variants,
        }
    }

    /// Calls `f` on every field, over all variants.
    fn for_each_field(&mut self, f: impl FnMut(&mut FieldDef)) {
        match self {
            AdtKind::Struct(fields) => fields.iter_mut().for_each(f),
            AdtKind::Enum(variants) => variants
                .iter_mut()
                .flat_map(|v| v.fields.iter_mut())
                .for_each(f),
        }
    }
}

/// One variant of an enum. A unit variant has no fields.
#[derive(Clone, Debug)]
pub struct VariantDef {
    pub name: String,
    pub sym: Symbol,
    pub span: Span,
    pub fields: Vec<FieldDef>,
}

impl AdtDef {
    pub fn is_enum(&self) -> bool {
        matches!(self.kind, AdtKind::Enum(_))
    }

    /// A struct's fields; empty for an enum.
    pub fn fields(&self) -> &[FieldDef] {
        match &self.kind {
            AdtKind::Struct(fields) => fields,
            AdtKind::Enum(_) => &[],
        }
    }

    /// An enum's variants; empty for a struct.
    pub fn variants(&self) -> &[VariantDef] {
        self.kind.variants()
    }

    /// The index of the struct field called `sym`.
    pub fn field_index(&self, sym: Symbol) -> Option<usize> {
        self.fields().iter().position(|f| f.sym == sym)
    }

    /// The index of the enum variant called `sym`.
    pub fn variant_index(&self, sym: Symbol) -> Option<usize> {
        self.variants().iter().position(|v| v.sym == sym)
    }

    /// The type of every value directly inside this type, over all variants.
    pub fn all_field_tys(&self) -> Vec<Ty> {
        self.kind.all_field_tys()
    }
}

/// An interned type and what is known about it.
#[derive(Clone, Debug)]
struct TyInfo {
    kind: TyKind,
    has_param: bool,
    has_error: bool,
    contains_ref: bool,
    /// The answer of `needs_drop`, once it has been asked.
    needs_drop: Cell<Option<bool>>,
}

/// How many instances of templates a program may have. Type arguments can
/// multiply: a chain of 30 types that each mention the next one with two
/// different arguments has a billion instances. Real programs have some
/// thousands. `finish_decls` has a lower limit for each declaration. (The
/// unit tests, in debug builds, make do with fewer.)
const MAX_INSTANCES: usize = if cfg!(test) { 20_000 } else { 200_000 };

/// Type names longer than this many bytes are shortened in messages.
const MAX_NAME: usize = 200;

/// Owns every type in a program. `TyCtx::new` pre-interns the primitive
/// types at the fixed ids of the `Ty::*` constants.
#[derive(Clone, Debug)]
pub struct TyCtx {
    types: Vec<TyInfo>,
    map: HashMap<TyKind, Ty>,
    adts: Vec<AdtDef>,
    params: Vec<ParamDef>,
    templates: Vec<AdtTemplate>,
    /// The instances of templates made so far.
    instances: HashMap<(TemplateId, Vec<Ty>), Ty>,
    /// Instances that have no fields yet.
    unfilled: Vec<AdtId>,
    /// While this is set, `instance` leaves new instances unfilled.
    defer: bool,
    /// Whether there were more than `MAX_INSTANCES`.
    too_many: bool,
    /// Whether some type has a cached `needs_drop`.
    drops_cached: Cell<bool>,
    /// Whether there is any function type, so that a program without one
    /// never looks for them.
    has_fn: bool,
    /// The same for `dyn` types.
    has_dyn: bool,
    /// The same for tasks.
    has_task: bool,
    /// Whether a `Sender` or `Receiver` type was made.
    has_chan: bool,
    // For `traits`.
    pub(crate) traits: Vec<TraitDef>,
    pub(crate) impls: Vec<ImplDef>,
    pub(crate) impl_by_ctor: HashMap<(Bound, TyCtor), ImplId>,
    pub(crate) ordering: Option<Ty>,
    /// What `display` calls each package, by its id.
    packages: Vec<String>,
    /// The package that `display` writes for. Names from others are written
    /// with their package.
    reader: Cell<PackageId>,
}

impl Default for TyCtx {
    fn default() -> Self {
        TyCtx::new()
    }
}

impl TyCtx {
    pub fn new() -> TyCtx {
        let mut tcx = TyCtx {
            types: vec![],
            map: HashMap::new(),
            adts: vec![],
            params: vec![],
            templates: vec![],
            instances: HashMap::new(),
            unfilled: vec![],
            defer: false,
            too_many: false,
            drops_cached: Cell::new(false),
            has_fn: false,
            has_dyn: false,
            has_task: false,
            has_chan: false,
            traits: vec![],
            impls: vec![],
            impl_by_ctor: HashMap::new(),
            ordering: None,
            packages: vec![],
            reader: Cell::new(PackageId::ROOT),
        };
        for it in IntTy::ALL {
            tcx.intern(TyKind::Int(it));
        }
        for kind in [
            TyKind::Float(FloatTy::F32),
            TyKind::Float(FloatTy::F64),
            TyKind::Bool,
            TyKind::Char,
            TyKind::Unit,
            TyKind::Never,
            TyKind::Error,
            TyKind::String,
        ] {
            tcx.intern(kind);
        }
        // `T` of `Option`, then `T` and `E` of `Result`.
        let option = tcx.add_builtin_enum(
            BuiltinEnum::Option,
            &["T"],
            &[
                ("None", Symbol::NONE, None),
                ("Some", Symbol::SOME, Some(0)),
            ],
        );
        let result = tcx.add_builtin_enum(
            BuiltinEnum::Result,
            &["T", "E"],
            &[("Ok", Symbol::OK, Some(0)), ("Err", Symbol::ERR, Some(1))],
        );
        debug_assert_eq!((option, result), (TemplateId::OPTION, TemplateId::RESULT));
        debug_assert_eq!(
            tcx.types.len(),
            (Ty::STRING.0 + 1 + Ty::BUILTIN_PARAMS) as usize
        );
        tcx
    }

    /// Declares the template of a built-in enum. Each variant has a name
    /// and, if it holds a value, the index of the parameter that is its
    /// type.
    fn add_builtin_enum(
        &mut self,
        which: BuiltinEnum,
        params: &[&str],
        variants: &[(&str, Symbol, Option<usize>)],
    ) -> TemplateId {
        let params: Vec<ParamId> = params
            .iter()
            .map(|name| {
                self.add_param(ParamDef {
                    name: name.to_string(),
                    span: Span::default(),
                    bounds: vec![],
                })
            })
            .collect();
        let variants = variants
            .iter()
            .map(|&(name, sym, field)| VariantDef {
                name: name.to_string(),
                sym,
                span: Span::default(),
                // Variant fields are matched by position, never by name.
                fields: field
                    .map(|i| FieldDef {
                        name: "0".to_string(),
                        sym,
                        ty: self.param_ty(params[i]),
                        public: true,
                    })
                    .into_iter()
                    .collect(),
            })
            .collect();
        self.add_template(AdtTemplate {
            name: which.name().to_string(),
            span: Span::default(),
            home: None,
            params,
            kind: AdtKind::Enum(variants),
            builtin: Some(which),
        })
    }

    pub fn intern(&mut self, kind: TyKind) -> Ty {
        if let Some(&ty) = self.map.get(&kind) {
            return ty;
        }
        let ty = Ty(self.types.len() as u32);
        let parts = self.parts(&kind);
        let contains_ref = match kind {
            TyKind::Ref(..) | TyKind::FnRef { .. } => true,
            // A function that takes a reference doesn't hold one, and one
            // that would can't be made (E0310).
            TyKind::Fn { .. } => false,
            TyKind::Tuple(_)
            | TyKind::Env(_)
            | TyKind::Adt(_)
            | TyKind::Box(_)
            | TyKind::Vec(_)
            | TyKind::Rc(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Param(_)
            | TyKind::String
            // A type with a trait can't be a reference (E0266).
            | TyKind::Dyn(_)
            | TyKind::Never
            | TyKind::Error => parts.iter().any(|t| self.contains_ref(*t)),
        };
        let info = TyInfo {
            has_param: matches!(kind, TyKind::Param(_)) || parts.iter().any(|t| self.has_param(*t)),
            has_error: matches!(kind, TyKind::Error) || parts.iter().any(|t| self.has_error(*t)),
            contains_ref,
            needs_drop: Cell::new(None),
            kind: kind.clone(),
        };
        self.has_fn |= matches!(kind, TyKind::Fn { .. } | TyKind::FnRef { .. });
        self.has_dyn |= matches!(kind, TyKind::Dyn(_));
        self.has_task |= matches!(kind, TyKind::Task(_) | TyKind::Mutex(_));
        self.has_chan |= matches!(kind, TyKind::Chan(..));
        self.types.push(info);
        self.map.insert(kind, ty);
        ty
    }

    fn info(&self, ty: Ty) -> &TyInfo {
        &self.types[ty.0 as usize]
    }

    /// The types that a type of structure `kind` is written with: `A` and
    /// `B` for `(A, B)`, `T` for `Vec[T]`, the type arguments of an
    /// instance, the parameters and the result of a function. A value of
    /// the type holds values of its parts, except for functions.
    pub fn parts<'a>(&'a self, kind: &'a TyKind) -> &'a [Ty] {
        match kind {
            TyKind::Tuple(elems) | TyKind::Env(elems) => elems,
            TyKind::Fn { sig, .. } | TyKind::FnRef { sig, .. } => sig,
            TyKind::Ref(_, inner)
            | TyKind::Box(inner)
            | TyKind::Vec(inner)
            | TyKind::Rc(inner)
            | TyKind::Task(inner)
            | TyKind::Mutex(inner) => std::slice::from_ref(inner),
            TyKind::Chan(_, inner) => std::slice::from_ref(inner),
            TyKind::Adt(id) => match &self.adt(*id).generic {
                Some((_, args)) => args,
                None => &[],
            },
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Param(_)
            | TyKind::String
            | TyKind::Dyn(_)
            | TyKind::Never
            | TyKind::Error => &[],
        }
    }

    // ----- parameters, templates and instances ---------------------------

    /// Declares a type parameter. Its bounds can't change later.
    pub fn add_param(&mut self, def: ParamDef) -> ParamId {
        let id = ParamId(self.params.len() as u32);
        self.params.push(def);
        self.intern(TyKind::Param(id));
        id
    }

    pub fn param(&self, id: ParamId) -> &ParamDef {
        &self.params[id.0 as usize]
    }

    /// The parameter as a type: `T`.
    pub fn param_ty(&self, id: ParamId) -> Ty {
        self.map[&TyKind::Param(id)]
    }

    pub fn add_template(&mut self, def: AdtTemplate) -> TemplateId {
        let id = TemplateId(self.templates.len() as u32);
        self.templates.push(def);
        id
    }

    pub fn template(&self, id: TemplateId) -> &AdtTemplate {
        &self.templates[id.0 as usize]
    }

    pub fn templates(&self) -> &[AdtTemplate] {
        &self.templates
    }

    /// Sets the fields of a template declared without them. Allowed only
    /// between `begin_decls` and `finish_decls`, while no instance has
    /// copied them yet.
    pub fn set_template_kind(&mut self, id: TemplateId, kind: AdtKind) {
        assert!(self.defer, "the template may have instances");
        self.templates[id.0 as usize].kind = kind;
    }

    /// Starts the declaration of the program's types. Types are declared
    /// without fields first, so that fields can mention types declared
    /// later. Instances made meanwhile get their fields from
    /// `finish_decls`; until then, only their names are known.
    pub fn begin_decls(&mut self) {
        self.defer = true;
    }

    /// Whether some types may not have their fields yet.
    pub(crate) fn declaring_types(&self) -> bool {
        self.defer
    }

    /// Replaces the types of all fields of `t` by `Ty::ERROR`.
    pub(crate) fn forget_fields(&mut self, t: TemplateId) {
        let kind = &mut self.templates[t.0 as usize].kind;
        kind.for_each_field(|f| f.ty = Ty::ERROR);
    }

    /// Replaces the type of a field that would never end by `Ty::ERROR`.
    pub(crate) fn forget_field_ty(&mut self, f: &EndlessField) {
        let fields = match (&mut self.templates[f.template.0 as usize].kind, f.variant) {
            (AdtKind::Struct(fields), _) => fields,
            (AdtKind::Enum(variants), v) => {
                &mut variants[v.expect("a field of an enum") as usize].fields
            }
        };
        fields[f.field as usize].ty = Ty::ERROR;
    }

    /// Fills in the instances made since `begin_decls`. No template may
    /// need endlessly many instances (see `finish_decls`).
    pub(crate) fn fill_deferred(&mut self) {
        self.fill_instances();
        self.defer = false;
        self.forget_drops();
    }

    /// The type `t[args]`, made on first use.
    pub fn instance(&mut self, t: TemplateId, args: Vec<Ty>) -> Ty {
        let key = (t, args);
        if let Some(&ty) = self.instances.get(&key) {
            return ty;
        }
        let def = self.template(t);
        assert_eq!(
            def.params.len(),
            key.1.len(),
            "type arguments of `{}`",
            def.name
        );
        // The type is in the cache before its fields are looked at, so a
        // field may mention the type itself.
        let ty = self.add_adt(AdtDef {
            name: def.name.clone(),
            span: def.span,
            home: def.home,
            kind: match def.kind {
                AdtKind::Struct(_) => AdtKind::Struct(vec![]),
                AdtKind::Enum(_) => AdtKind::Enum(vec![]),
            },
            builtin: def.builtin,
            generic: Some(key.clone()),
        });
        self.instances.insert(key, ty);
        self.unfilled.push(AdtId(self.adts.len() as u32 - 1));
        if !self.defer {
            self.defer = true;
            self.fill_instances();
            self.defer = false;
        }
        ty
    }

    /// Gives every unfilled instance its fields. That can make more
    /// instances, which are filled in here too, not by recursion, so a
    /// long chain of types doesn't overflow the stack.
    fn fill_instances(&mut self) {
        self.fill_while(|_| true);
    }

    /// Fills in instances until none are left or there are `max` of them.
    /// Returns whether none are left.
    pub(crate) fn fill_up_to(&mut self, max: usize) -> bool {
        self.fill_while(|tcx| tcx.instances.len() < max);
        self.unfilled.is_empty()
    }

    fn fill_while(&mut self, go_on: impl Fn(&TyCtx) -> bool) {
        while go_on(self)
            && let Some(id) = self.unfilled.pop()
        {
            self.fill(id);
        }
    }

    /// Gives the instance `id` its fields, if it has none yet. Gives up on
    /// it if there are too many already.
    pub(crate) fn fill(&mut self, id: AdtId) {
        if self.instances.len() > MAX_INSTANCES {
            self.too_many = true;
            return self.give_up_on(id);
        }
        let Some((mut kind, args)) = self.missing_fields(id) else {
            return;
        };
        let (t, _) = self.adt(id).generic.as_ref().expect("an instance");
        let map = self.template(*t).params.iter().copied().zip(args).collect();
        kind.for_each_field(|f| f.ty = self.subst(f.ty, &map));
        self.adts[id.0 as usize].kind = kind;
    }

    /// Gives the instance `id`, if it has no fields yet, fields of type
    /// `Ty::ERROR`, which need no other instances and cause no errors.
    pub(crate) fn give_up_on(&mut self, id: AdtId) {
        if let Some((mut kind, _)) = self.missing_fields(id) {
            kind.for_each_field(|f| f.ty = Ty::ERROR);
            self.adts[id.0 as usize].kind = kind;
        }
    }

    /// The fields as the template declares them, and the type arguments, if
    /// `id` is an instance that isn't filled in.
    fn missing_fields(&self, id: AdtId) -> Option<(AdtKind, Vec<Ty>)> {
        let def = self.adt(id);
        let (t, args) = def.generic.as_ref()?;
        let missing = match &def.kind {
            AdtKind::Struct(fields) => fields.is_empty(),
            AdtKind::Enum(variants) => variants.is_empty(),
        };
        missing.then(|| (self.template(*t).kind.clone(), args.clone()))
    }

    /// E0242 if the program needs too many instances of its templates. The
    /// types made after that point are useless.
    pub fn too_many_types(&self) -> Option<Diagnostic> {
        if !self.too_many {
            return None;
        }
        let mut count = vec![0; self.templates.len()];
        for (t, _) in self.instances.keys() {
            count[t.0 as usize] += 1;
        }
        // The program's own type with the most instances, the first of
        // them if there are several.
        let own = self.templates.iter().zip(count);
        let (most, _) = own
            .rev()
            .filter(|(t, _)| t.builtin.is_none())
            .max_by_key(|(_, n)| *n)
            .expect("the built-in types don't multiply");
        let msg = format!("the program needs more than {MAX_INSTANCES} types");
        Some(
            Diagnostic::error("E0242", msg)
                .primary(most.span, format!("most of them are made from `{}`", self.template_name(most)))
                .note("a generic type becomes a type of its own for each combination of type arguments"),
        )
    }

    /// The template applied to its own parameters: `Stack[T]`, which is
    /// what `Self` means in `impl[T] Stack[T]`.
    pub fn template_ty(&mut self, t: TemplateId) -> Ty {
        let args = self.template(t).params.clone();
        let args = args.into_iter().map(|p| self.param_ty(p)).collect();
        self.instance(t, args)
    }

    /// `ty` with each parameter in `map` replaced by its type.
    pub fn subst(&mut self, ty: Ty, map: &HashMap<ParamId, Ty>) -> Ty {
        self.subst_inner(ty, map, &mut HashMap::new())
    }

    /// `done` holds the results so far for types with several parts, which
    /// can mention one type very often (`(P, P)`, where `P` is `(Q, Q)`).
    fn subst_inner(
        &mut self,
        ty: Ty,
        map: &HashMap<ParamId, Ty>,
        done: &mut HashMap<Ty, Ty>,
    ) -> Ty {
        if !self.has_param(ty) {
            return ty;
        }
        if let Some(&new) = done.get(&ty) {
            return new;
        }
        match self.kind(ty).clone() {
            TyKind::Param(p) => map.get(&p).copied().unwrap_or(ty),
            TyKind::Ref(mutable, inner) => {
                let inner = self.subst_inner(inner, map, done);
                self.intern(TyKind::Ref(mutable, inner))
            }
            TyKind::Box(inner) => {
                let inner = self.subst_inner(inner, map, done);
                self.intern(TyKind::Box(inner))
            }
            TyKind::Vec(inner) => {
                let inner = self.subst_inner(inner, map, done);
                self.intern(TyKind::Vec(inner))
            }
            TyKind::Rc(inner) => {
                let inner = self.subst_inner(inner, map, done);
                self.intern(TyKind::Rc(inner))
            }
            TyKind::Task(inner) => {
                let inner = self.subst_inner(inner, map, done);
                self.intern(TyKind::Task(inner))
            }
            TyKind::Mutex(inner) => {
                let inner = self.subst_inner(inner, map, done);
                self.intern(TyKind::Mutex(inner))
            }
            TyKind::Chan(end, inner) => {
                let inner = self.subst_inner(inner, map, done);
                self.intern(TyKind::Chan(end, inner))
            }
            TyKind::Tuple(elems) => {
                let elems = self.subst_all(elems, map, done);
                let new = self.intern(TyKind::Tuple(elems));
                done.insert(ty, new);
                new
            }
            TyKind::Env(captures) => {
                let captures = self.subst_all(captures, map, done);
                let new = self.intern(TyKind::Env(captures));
                done.insert(ty, new);
                new
            }
            TyKind::Adt(id) => {
                let (t, args) = self.adt(id).generic.clone().expect("an instance");
                let args = self.subst_all(args, map, done);
                let new = self.instance(t, args);
                done.insert(ty, new);
                new
            }
            TyKind::Fn { mutable, sig } => {
                let sig = self.subst_all(sig, map, done);
                let new = self.intern(TyKind::Fn { mutable, sig });
                done.insert(ty, new);
                new
            }
            TyKind::FnRef { mutable, sig } => {
                let sig = self.subst_all(sig, map, done);
                let new = self.intern(TyKind::FnRef { mutable, sig });
                done.insert(ty, new);
                new
            }
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::String
            | TyKind::Dyn(_)
            | TyKind::Never
            | TyKind::Error => unreachable!("a type without parts has no parameter"),
        }
    }

    fn subst_all(
        &mut self,
        tys: Vec<Ty>,
        map: &HashMap<ParamId, Ty>,
        done: &mut HashMap<Ty, Ty>,
    ) -> Vec<Ty> {
        tys.into_iter()
            .map(|t| self.subst_inner(t, map, done))
            .collect()
    }

    /// True if `ty` mentions a type parameter.
    pub fn has_param(&self, ty: Ty) -> bool {
        self.info(ty).has_param
    }

    /// Whether `ty` is or mentions `Ty::ERROR`. In a hint that is a part
    /// which isn't known, and no value has such a type.
    pub fn has_error(&self, ty: Ty) -> bool {
        self.info(ty).has_error
    }

    /// Every type inside `ty`, itself included, that mentions a parameter.
    /// Each is listed once.
    pub(crate) fn parts_with_params(&self, ty: Ty) -> Vec<Ty> {
        let mut found = vec![];
        let mut seen = HashSet::new();
        let mut todo = vec![ty];
        while let Some(ty) = todo.pop() {
            if self.has_param(ty) && seen.insert(ty) {
                found.push(ty);
                todo.extend(self.parts(self.kind(ty)));
            }
        }
        found
    }

    /// Whether every type but a type parameter can be cloned: the program
    /// has no impls, no functions as values, no `dyn` types and no tasks.
    pub fn all_clone(&self) -> bool {
        self.impls.is_empty() && !self.has_fn && !self.has_dyn && !self.has_task
    }

    /// The function, the `dyn` type or the task that the compiler's clone
    /// of a `ty` would have to clone, if there is one. A function may have
    /// captured things that can't be cloned, nothing says how to copy a
    /// value of a type that isn't known, and only one goroutine may join a
    /// task or lock a mutex. A clone of a reference or an `Rc` leaves alone what it points
    /// to. For messages: `find_impl` decides whether a type is `Clone`.
    pub fn never_cloned(&self, ty: Ty) -> Option<Ty> {
        if !self.has_fn && !self.has_dyn && !self.has_task {
            return None;
        }
        let mut seen = HashSet::new();
        let mut todo = vec![ty];
        while let Some(ty) = todo.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match self.kind(ty) {
                // A function's captures are cloned as little as itself.
                TyKind::Fn { .. }
                | TyKind::FnRef { .. }
                | TyKind::Env(_)
                | TyKind::Dyn(_)
                | TyKind::Task(_)
                | TyKind::Mutex(_) => {
                    return Some(ty);
                }
                TyKind::Tuple(elems) => todo.extend(elems),
                TyKind::Adt(_) if self.impl_of(Bound::Clone, ty).is_some() => {}
                TyKind::Adt(id) => todo.extend(self.adt(*id).all_field_tys()),
                TyKind::Box(inner) | TyKind::Vec(inner) => todo.push(*inner),
                TyKind::Ref(..)
                | TyKind::Rc(_)
                | TyKind::Chan(..)
                | TyKind::Param(_)
                | TyKind::Int(_)
                | TyKind::Float(_)
                | TyKind::Bool
                | TyKind::Char
                | TyKind::Unit
                | TyKind::String
                | TyKind::Never
                | TyKind::Error => {}
            }
        }
        None
    }

    /// The type parameters in `ty` whose values a clone of a `ty` copies.
    /// A copy of a reference or an `Rc` leaves alone what it points to, a
    /// function can't be cloned, and an impl of `Clone` has bounds of its
    /// own.
    pub(crate) fn clone_params(&self, ty: Ty) -> Vec<Ty> {
        let mut params = vec![];
        let mut seen = HashSet::new();
        let mut todo = vec![ty];
        while let Some(ty) = todo.pop() {
            if !self.has_param(ty) || !seen.insert(ty) {
                continue;
            }
            match self.kind(ty) {
                TyKind::Param(_) => params.push(ty),
                TyKind::Ref(..)
                | TyKind::Rc(_)
                | TyKind::Task(_)
                | TyKind::Mutex(_)
                | TyKind::Chan(..)
                | TyKind::Fn { .. }
                | TyKind::FnRef { .. }
                | TyKind::Env(_) => {}
                TyKind::Adt(_) if self.impl_of(Bound::Clone, ty).is_some() => {}
                kind @ (TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Box(_) | TyKind::Vec(_)) => {
                    todo.extend(self.parts(kind))
                }
                TyKind::Int(_)
                | TyKind::Float(_)
                | TyKind::Bool
                | TyKind::Char
                | TyKind::Unit
                | TyKind::String
                | TyKind::Dyn(_)
                | TyKind::Never
                | TyKind::Error => {}
            }
        }
        params
    }

    // ----- structs and enums ---------------------------------------------

    /// Registers a user-defined type and returns its type.
    pub fn add_adt(&mut self, def: AdtDef) -> Ty {
        let id = AdtId(self.adts.len() as u32);
        self.adts.push(def);
        self.intern(TyKind::Adt(id))
    }

    /// Sets the fields of a type declared without them.
    pub fn set_adt_kind(&mut self, id: AdtId, kind: AdtKind) {
        self.adts[id.0 as usize].kind = kind;
        self.forget_drops();
    }

    /// Every user-defined type and instance, in id order.
    pub fn adts(&self) -> &[AdtDef] {
        &self.adts
    }

    /// `Option[t]`.
    pub fn option(&mut self, t: Ty) -> Ty {
        self.instance(TemplateId::OPTION, vec![t])
    }

    /// `Result[t, e]`.
    pub fn result(&mut self, t: Ty, e: Ty) -> Ty {
        self.instance(TemplateId::RESULT, vec![t, e])
    }

    /// Which built-in enum `ty` is an instance of, if any.
    pub fn builtin_enum_of(&self, ty: Ty) -> Option<BuiltinEnum> {
        self.adt_of(ty).and_then(|(_, def)| def.builtin)
    }

    /// The type that variant `vi` of the built-in enum `ty` holds: `T` for
    /// `Some` and `Ok`, `E` for `Err`. `None` for `None` or another type.
    pub fn builtin_payload(&self, ty: Ty, vi: u32) -> Option<Ty> {
        let (_, def) = self.adt_of(ty)?;
        def.builtin?;
        def.variants()[vi as usize].fields.first().map(|f| f.ty)
    }

    pub fn adt(&self, id: AdtId) -> &AdtDef {
        &self.adts[id.0 as usize]
    }

    /// The definition if `ty` is a struct or enum.
    pub fn adt_of(&self, ty: Ty) -> Option<(AdtId, &AdtDef)> {
        match self.kind(ty) {
            TyKind::Adt(id) => Some((*id, self.adt(*id))),
            _ => None,
        }
    }

    /// Every interned type, in id order.
    pub fn all(&self) -> impl Iterator<Item = Ty> + use<> {
        (0..self.types.len() as u32).map(Ty)
    }

    /// The type with structure `kind`, if it has been interned.
    pub fn lookup(&self, kind: &TyKind) -> Option<Ty> {
        self.map.get(kind).copied()
    }

    /// For `&T` / `&mut T`, the pointee and the mutability; otherwise `None`.
    pub fn pointee(&self, ty: Ty) -> Option<(Ty, bool)> {
        match self.kind(ty) {
            TyKind::Ref(mutable, inner) => Some((*inner, *mutable)),
            _ => None,
        }
    }

    /// For a value that is itself a borrow (a `&T` or a `&fn(..)`), whether
    /// it is a `&mut` one; otherwise `None`. Passing such a value on lends
    /// what it borrows.
    pub fn borrow_mutability(&self, ty: Ty) -> Option<bool> {
        match self.kind(ty) {
            TyKind::Ref(mutable, _) | TyKind::FnRef { mutable, .. } => Some(*mutable),
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Tuple(_)
            | TyKind::Adt(_)
            | TyKind::Param(_)
            | TyKind::Box(_)
            | TyKind::String
            | TyKind::Vec(_)
            | TyKind::Rc(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Fn { .. }
            | TyKind::Dyn(_)
            | TyKind::Env(_)
            | TyKind::Never
            | TyKind::Error => None,
        }
    }

    /// The trait `T` if `ty` is `dyn T`.
    pub fn dyn_of(&self, ty: Ty) -> Option<Bound> {
        match self.kind(ty) {
            TyKind::Dyn(b) => Some(*b),
            _ => None,
        }
    }

    /// The `dyn T` in a `Box[dyn T]`, `Rc[dyn T]`, `&dyn T` or
    /// `&mut dyn T`: the types that are a pointer with a table.
    pub fn dyn_inside(&self, ty: Ty) -> Option<Ty> {
        let inner = self.deref_target(ty)?;
        self.dyn_of(inner).map(|_| inner)
    }

    /// For `Vec[T]`, the element type `T`; otherwise `None`.
    pub fn vec_elem(&self, ty: Ty) -> Option<Ty> {
        match self.kind(ty) {
            TyKind::Vec(elem) => Some(*elem),
            _ => None,
        }
    }

    /// For `Box[T]`, the contents type `T`; otherwise `None`.
    pub fn box_inner(&self, ty: Ty) -> Option<Ty> {
        match self.kind(ty) {
            TyKind::Box(inner) => Some(*inner),
            _ => None,
        }
    }

    /// What the function type `ty`, owned or borrowed, says; `None` for
    /// any other type, a reference to a function included.
    pub fn fn_ty(&self, ty: Ty) -> Option<FnTy> {
        let (mutable, borrowed, sig) = match self.kind(ty) {
            TyKind::Fn { mutable, sig } => (*mutable, false, sig),
            TyKind::FnRef { mutable, sig } => (*mutable, true, sig),
            _ => return None,
        };
        let (ret, params) = sig.split_last().expect("a result");
        Some(FnTy {
            mutable,
            borrowed,
            params: params.to_vec(),
            ret: *ret,
        })
    }

    /// The type that `f` describes.
    pub fn intern_fn(&mut self, f: FnTy) -> Ty {
        let mut sig = f.params;
        sig.push(f.ret);
        let mutable = f.mutable;
        self.intern(if f.borrowed {
            TyKind::FnRef { mutable, sig }
        } else {
            TyKind::Fn { mutable, sig }
        })
    }

    /// True if a function of type `from` can be used as a `to` as it is: a
    /// `fn` as a `mut fn`, a `&fn` as a `&mut fn`, or the same type. Never
    /// the other way round: a `&fn` can be called while it is running, and
    /// a function that changes something must not be.
    pub fn same_fn(&self, from: Ty, to: Ty) -> bool {
        if from == to {
            return self.fn_ty(from).is_some();
        }
        match (self.fn_ty(from), self.fn_ty(to)) {
            (Some(from), Some(to)) => {
                !from.mutable
                    && to.mutable
                    && from.borrowed == to.borrowed
                    && from.params == to.params
                    && from.ret == to.ret
            }
            _ => false,
        }
    }

    /// For `Task[T]`, the result type `T`; otherwise `None`.
    pub fn task_result(&self, ty: Ty) -> Option<Ty> {
        match self.kind(ty) {
            TyKind::Task(inner) => Some(*inner),
            _ => None,
        }
    }

    /// For `Mutex[T]`, the contents type `T`; otherwise `None`.
    pub fn mutex_inner(&self, ty: Ty) -> Option<Ty> {
        match self.kind(ty) {
            TyKind::Mutex(inner) => Some(*inner),
            _ => None,
        }
    }

    /// For `Rc[T]`, the contents type `T`; otherwise `None`.
    pub fn rc_inner(&self, ty: Ty) -> Option<Ty> {
        match self.kind(ty) {
            TyKind::Rc(inner) => Some(*inner),
            _ => None,
        }
    }

    /// For `Sender[T]` or `Receiver[T]`, which end it is and `T`;
    /// otherwise `None`.
    pub fn chan_of(&self, ty: Ty) -> Option<(ChanEnd, Ty)> {
        match self.kind(ty) {
            TyKind::Chan(end, inner) => Some((*end, *inner)),
            _ => None,
        }
    }

    /// Whether the program has a channel type anywhere. Such a program
    /// needs the scheduler.
    pub fn has_chan(&self) -> bool {
        self.has_chan
    }

    /// What `*v` is for a value `v` of type `ty`: the pointee of a
    /// reference or the contents of a box or an `Rc`.
    pub fn deref_target(&self, ty: Ty) -> Option<Ty> {
        self.pointee(ty)
            .map(|(t, _)| t)
            .or_else(|| self.box_inner(ty))
            .or_else(|| self.rc_inner(ty))
    }

    /// `ty` with every level of reference, box and `Rc` removed: field
    /// access and method calls look through any number of them.
    pub fn auto_deref(&self, mut ty: Ty) -> Ty {
        while let Some(inner) = self.deref_target(ty) {
            ty = inner;
        }
        ty
    }

    /// `ty` with every level of reference removed, but not boxes or
    /// `Rc`s: patterns and `.clone()` look through references only.
    pub fn strip_refs(&self, mut ty: Ty) -> Ty {
        while let Some((inner, _)) = self.pointee(ty) {
            ty = inner;
        }
        ty
    }

    /// Whether a place reached by auto-deref through `ty` may be mutated:
    /// `None` if `ty` goes through no reference (the place's root variable
    /// decides, also through boxes), otherwise true only if every
    /// reference on the way is `&mut`. The contents of an `Rc` may have
    /// other handles, so an `Rc` counts as a `&`.
    pub fn deref_mutability(&self, ty: Ty) -> Option<bool> {
        self.mutability_down_to(ty, self.auto_deref(ty))
    }

    /// `deref_mutability` for an auto-deref that stops at the type `last`,
    /// because a method takes a box or an `Rc` itself as `self`.
    pub(crate) fn mutability_down_to(&self, mut ty: Ty, last: Ty) -> Option<bool> {
        let mut result = None;
        while ty != last {
            if let Some((inner, mutable)) = self.pointee(ty) {
                result = Some(result.unwrap_or(true) && mutable);
                ty = inner;
            } else if let Some(inner) = self.box_inner(ty) {
                ty = inner;
            } else if self.rc_inner(ty).is_some() {
                return Some(false);
            } else {
                break;
            }
        }
        result
    }

    /// True if a value of type `ty` can hold a reference anywhere. Fields
    /// can't be references (E0310), so only a type argument puts one into
    /// a struct or enum: `Some(r)` would make an `Option[&T]`. A parameter
    /// holds none, because no type argument may. A borrowed function is a
    /// reference: what it captured may be borrowed.
    pub fn contains_ref(&self, ty: Ty) -> bool {
        self.info(ty).contains_ref
    }

    /// True if something has to happen when a value of type `ty` is
    /// dropped: it is a box, a string, a vector, an `Rc` or a function, or
    /// a `dyn` type, which can be any of those, or
    /// its type has an impl of `Drop`, or it is a tuple, struct or enum that
    /// holds such a value anywhere. A parameter counts too, unless it is
    /// `Copy`.
    pub fn needs_drop(&self, ty: Ty) -> bool {
        if let Some(known) = self.info(ty).needs_drop.get() {
            return known;
        }
        let mut seen = HashSet::new();
        let result = self.find_drop(ty, &mut seen);
        self.info(ty).needs_drop.set(Some(result));
        if !result {
            // Then nothing inside needs one either.
            for t in seen {
                self.info(t).needs_drop.set(Some(false));
            }
        }
        self.drops_cached.set(true);
        result
    }

    /// `seen` holds the tuples and user types already looked at. Each is
    /// looked at once, so this is linear in the number of types, not in the
    /// number of paths through them (`T2 { a: T1, b: T1 }` looks at `T1`
    /// once).
    fn find_drop(&self, ty: Ty, seen: &mut HashSet<Ty>) -> bool {
        if let Some(known) = self.info(ty).needs_drop.get() {
            return known;
        }
        match self.kind(ty) {
            TyKind::Box(_)
            | TyKind::String
            | TyKind::Vec(_)
            | TyKind::Rc(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Dyn(_)
            | TyKind::Fn { .. } => true,
            TyKind::Param(_) => !self.is_copy(ty),
            // A type seen before either needs no drop (otherwise the
            // search would have stopped there) or is being looked at: a
            // type that contains itself does so through a box, a vector or
            // an `Rc`, which answers the question on its own.
            TyKind::Tuple(elems) | TyKind::Env(elems) => {
                seen.insert(ty) && elems.iter().any(|t| self.find_drop(*t, seen))
            }
            TyKind::Adt(id) => {
                let fields = self.adt(*id).all_field_tys();
                self.has_drop_impl(ty)
                    || (seen.insert(ty) && fields.into_iter().any(|t| self.find_drop(t, seen)))
            }
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Ref(..)
            | TyKind::FnRef { .. }
            | TyKind::Never
            | TyKind::Error => false,
        }
    }

    /// Clears the answers of `needs_drop`, because some type got fields.
    fn forget_drops(&self) {
        if self.drops_cached.replace(false) {
            for info in &self.types {
                info.needs_drop.set(None);
            }
        }
    }

    pub fn kind(&self, ty: Ty) -> &TyKind {
        &self.info(ty).kind
    }

    pub fn int_ty(&self, ty: Ty) -> Option<IntTy> {
        match self.kind(ty) {
            TyKind::Int(it) => Some(*it),
            _ => None,
        }
    }

    /// True for types whose values are copied rather than moved: scalars,
    /// `()`, references, borrowed functions, parameters bounded by `Copy`,
    /// and tuples made only of such types. Structs, enums, boxes, strings,
    /// vectors, `Rc`s, functions and other parameters are moved: copying an
    /// `Rc` has to count the new handle.
    pub fn is_copy(&self, ty: Ty) -> bool {
        match self.kind(ty) {
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Never
            | TyKind::Error
            | TyKind::Ref(..)
            | TyKind::FnRef { .. } => true,
            TyKind::Tuple(elems) => elems.iter().all(|t| self.is_copy(*t)),
            TyKind::Param(_) => self.declares(ty, Bound::Copy),
            TyKind::Adt(_)
            | TyKind::Box(_)
            | TyKind::String
            | TyKind::Vec(_)
            | TyKind::Rc(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Fn { .. }
            | TyKind::Dyn(_)
            | TyKind::Env(_) => false,
        }
    }

    /// True for the types that `std.mem.take` works on: those with an
    /// empty value to leave behind. That is `""` for a `String`, an empty
    /// vector for a `Vec` and `None` for an `Option`.
    pub fn has_empty_value(&self, ty: Ty) -> bool {
        ty == Ty::STRING
            || self.vec_elem(ty).is_some()
            || self.builtin_enum_of(ty) == Some(BuiltinEnum::Option)
    }

    pub fn is_int(&self, ty: Ty) -> bool {
        self.int_ty(ty).is_some()
    }

    /// The element types if `ty` is a tuple.
    pub fn tuple_elems(&self, ty: Ty) -> Option<&[Ty]> {
        match self.kind(ty) {
            TyKind::Tuple(elems) => Some(elems),
            _ => None,
        }
    }

    pub fn is_float(&self, ty: Ty) -> bool {
        matches!(self.kind(ty), TyKind::Float(_))
    }

    /// Tells `display` the paths of the program's packages, by their ids.
    /// It calls a package by the last part of its path, or by all of it if
    /// that isn't enough to tell which one is meant.
    pub fn name_packages(&mut self, paths: &[String]) {
        let last = |path: &String| path.rsplit('.').next().unwrap_or_default().to_string();
        let mut count: HashMap<String, usize> = HashMap::new();
        for path in paths {
            *count.entry(last(path)).or_default() += 1;
        }
        let name = |path: &String| match last(path) {
            name if count[&name] == 1 => name,
            _ => path.clone(),
        };
        self.packages = paths.iter().map(name).collect();
    }

    /// Makes `display` write for a reader in this package from now on.
    pub fn write_for(&self, reader: PackageId) {
        self.reader.set(reader);
    }

    /// Whether what is declared at `home`, and isn't `pub`, can be used
    /// by the package that `display` writes for.
    pub fn is_near(&self, home: Option<Home>) -> bool {
        home.is_none_or(|h| h.package == self.reader.get())
    }

    /// `name`, which is declared at `home`, for messages: `Map`, or
    /// `hashmap.Map` in another package.
    pub fn qualified(&self, home: Option<Home>, name: &str) -> String {
        match home {
            Some(h) if h.package != self.reader.get() => {
                // A program made without a module has no names for them.
                match self.packages.get(h.package.0 as usize) {
                    Some(package) if !package.is_empty() => format!("{package}.{name}"),
                    _ => name.to_string(),
                }
            }
            _ => name.to_string(),
        }
    }

    /// The name of `def` for messages, without type arguments.
    pub fn adt_name(&self, def: &AdtDef) -> String {
        self.qualified(def.home, &def.name)
    }

    /// The same for a template.
    pub fn template_name(&self, def: &AdtTemplate) -> String {
        self.qualified(def.home, &def.name)
    }

    /// How variant `vi` of `def` is written in messages: `Shape.Circle`, or
    /// just `Some` for a built-in enum.
    pub fn variant_path(&self, def: &AdtDef, vi: u32) -> String {
        let v = &def.variants()[vi as usize].name;
        match def.builtin {
            Some(_) => v.clone(),
            None => format!("{}.{v}", self.adt_name(def)),
        }
    }

    /// The type as written in error messages, e.g. `i64` or `Stack[f32]`.
    /// In a very long name, the innermost type arguments are left out:
    /// `Pair[Pair[..], Pair[..]]`. So two types can have the same name.
    pub fn display(&self, ty: Ty) -> String {
        let mut name = String::new();
        if self.write_name(&mut name, ty, usize::MAX, MAX_NAME) {
            return name;
        }
        name.clear();
        self.write_name(&mut name, ty, 0, usize::MAX);
        for depth in 1.. {
            let mut longer = String::new();
            if !self.write_name(&mut longer, ty, depth, MAX_NAME) {
                break;
            }
            name = longer;
        }
        name
    }

    /// Adds the name of `ty` to `out`, with type arguments and tuple
    /// elements up to `depth` levels deep. Gives up and returns false if
    /// `out` gets longer than `max` bytes: a full name can be
    /// exponentially long.
    fn write_name(&self, out: &mut String, ty: Ty, depth: usize, max: usize) -> bool {
        let kind = self.kind(ty);
        let (open, close) = match kind {
            TyKind::Int(it) => (it.name(), ""),
            TyKind::Float(ft) => (ft.name(), ""),
            TyKind::Bool => ("bool", ""),
            TyKind::Char => ("char", ""),
            TyKind::Unit => ("()", ""),
            TyKind::Tuple(elems) => ("(", if elems.len() == 1 { ",)" } else { ")" }),
            TyKind::Adt(id) => {
                let def = self.adt(*id);
                out.push_str(&self.adt_name(def));
                match def.generic {
                    Some(_) => ("[", "]"),
                    None => ("", ""),
                }
            }
            TyKind::Param(p) => (self.param(*p).name.as_str(), ""),
            TyKind::Fn { mutable, sig } => {
                out.push_str(if *mutable { "mut " } else { "" });
                return self.write_sig(out, sig, depth, max);
            }
            TyKind::FnRef { mutable, sig } => {
                out.push_str(if *mutable { "&mut " } else { "&" });
                return self.write_sig(out, sig, depth, max);
            }
            // `&(fn())`, a reference to a function, isn't a `&fn()`.
            TyKind::Ref(false, f) if self.fn_ty(*f).is_some() => ("&(", ")"),
            TyKind::Ref(true, f) if self.fn_ty(*f).is_some() => ("&mut (", ")"),
            TyKind::Ref(false, _) => ("&", ""),
            TyKind::Ref(true, _) => ("&mut ", ""),
            TyKind::Box(_) => ("Box[", "]"),
            TyKind::String => ("String", ""),
            TyKind::Vec(_) => ("Vec[", "]"),
            TyKind::Rc(_) => ("Rc[", "]"),
            TyKind::Task(_) => ("Task[", "]"),
            TyKind::Mutex(_) => ("Mutex[", "]"),
            TyKind::Chan(end, _) => {
                out.push_str(end.name());
                ("[", "]")
            }
            TyKind::Dyn(b) => {
                out.push_str("dyn ");
                out.push_str(&self.bound_name(*b));
                ("", "")
            }
            // Never in a message: no program can name it.
            TyKind::Env(_) => ("captures(", ")"),
            TyKind::Never => ("!", ""),
            // In a message, a part that nothing says: `Option[_]`.
            TyKind::Error => ("_", ""),
        };
        out.push_str(open);
        if out.len() > max {
            return false;
        }
        let parts = self.parts(kind);
        if depth == 0 && !parts.is_empty() {
            out.push_str("..");
        } else {
            for (i, &part) in parts.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if !self.write_name(out, part, depth - 1, max) {
                    return false;
                }
            }
        }
        out.push_str(close);
        out.len() <= max
    }

    /// Adds `fn(A) -> B` to `out`, for `sig` as in `TyKind::Fn`. The rest
    /// is as in `write_name`.
    fn write_sig(&self, out: &mut String, sig: &[Ty], depth: usize, max: usize) -> bool {
        if depth == 0 {
            out.push_str("fn(..)");
            return out.len() <= max;
        }
        out.push_str("fn(");
        let (ret, params) = sig.split_last().expect("a result");
        for (i, &param) in params.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            if !self.write_name(out, param, depth - 1, max) {
                return false;
            }
        }
        out.push(')');
        if *ret == Ty::UNIT {
            return out.len() <= max;
        }
        out.push_str(" -> ");
        self.write_name(out, *ret, depth - 1, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_have_fixed_ids() {
        let mut tcx = TyCtx::new();
        assert_eq!(tcx.intern(TyKind::Int(IntTy::I64)), Ty::I64);
        assert_eq!(tcx.intern(TyKind::Int(IntTy::U8)), Ty::U8);
        assert_eq!(tcx.intern(TyKind::Float(FloatTy::F64)), Ty::F64);
        assert_eq!(tcx.intern(TyKind::Bool), Ty::BOOL);
        assert_eq!(tcx.intern(TyKind::Char), Ty::CHAR);
        assert_eq!(tcx.intern(TyKind::Unit), Ty::UNIT);
        assert_eq!(tcx.intern(TyKind::Never), Ty::NEVER);
        assert_eq!(tcx.intern(TyKind::Error), Ty::ERROR);
        assert_eq!(tcx.intern(TyKind::String), Ty::STRING);
        assert_eq!(tcx.display(Ty::I64), "i64");
        assert_eq!(tcx.display(Ty::F32), "f32");
        assert_eq!(tcx.display(Ty::UNIT), "()");
    }

    #[test]
    fn tuples_are_interned_structurally() {
        let mut tcx = TyCtx::new();
        let a = tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::BOOL]));
        let b = tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::BOOL]));
        let one = tcx.intern(TyKind::Tuple(vec![Ty::CHAR]));
        let nested = tcx.intern(TyKind::Tuple(vec![a, one]));
        assert_eq!(a, b);
        assert_eq!(tcx.display(nested), "((i64, bool), (char,))");
        assert_eq!(tcx.tuple_elems(a), Some(&[Ty::I64, Ty::BOOL][..]));
    }

    #[test]
    fn boxes() {
        let mut tcx = TyCtx::new();
        let b = tcx.intern(TyKind::Box(Ty::I64));
        let r = tcx.intern(TyKind::Ref(true, b));
        let bb = tcx.intern(TyKind::Box(b));
        let t = tcx.intern(TyKind::Tuple(vec![Ty::BOOL, b]));
        assert_eq!(tcx.display(bb), "Box[Box[i64]]");
        assert_eq!(tcx.auto_deref(r), Ty::I64);
        assert_eq!(tcx.strip_refs(r), b);
        assert_eq!(tcx.deref_mutability(r), Some(true));
        assert_eq!(tcx.deref_mutability(bb), None);
        assert!(!tcx.is_copy(b) && !tcx.is_copy(t));
        assert!(tcx.needs_drop(t) && tcx.needs_drop(bb) && !tcx.needs_drop(r));
        assert!(!tcx.needs_drop(Ty::I64));
    }

    #[test]
    fn rcs_share_what_they_hold() {
        let mut tcx = TyCtx::new();
        let rc = tcx.intern(TyKind::Rc(Ty::I64));
        assert_eq!(tcx.display(rc), "Rc[i64]");
        assert_eq!((tcx.rc_inner(rc), tcx.box_inner(rc)), (Some(Ty::I64), None));
        assert!(!tcx.is_copy(rc) && tcx.needs_drop(rc) && !tcx.has_empty_value(rc));
        // `&mut` around an `Rc` or inside one doesn't open it.
        let r = tcx.intern(TyKind::Ref(true, rc));
        let boxed = tcx.intern(TyKind::Box(rc));
        let deep = tcx.intern(TyKind::Rc(boxed));
        for ty in [rc, r, boxed, deep] {
            assert_eq!(tcx.auto_deref(ty), Ty::I64);
            assert_eq!(tcx.deref_mutability(ty), Some(false));
        }
        assert_eq!(tcx.strip_refs(r), rc);
        assert!(!tcx.satisfies(rc, Bound::Copy));
        // Compared by what it holds.
        let unit = tcx.intern(TyKind::Rc(Ty::UNIT));
        assert!(tcx.satisfies(rc, Bound::Eq) && tcx.satisfies(rc, Bound::Ord));
        assert!(tcx.satisfies(unit, Bound::Eq) && !tcx.satisfies(unit, Bound::Ord));
        let to_ref = tcx.intern(TyKind::Ref(false, Ty::I64));
        let rc_ref = tcx.intern(TyKind::Rc(to_ref));
        assert!(tcx.contains_ref(rc_ref) && !tcx.contains_ref(rc));

        // `Rc[T]` can be cloned whatever `T` is, `Vec[T]` can't.
        let p = tcx.add_param(ParamDef {
            name: "T".into(),
            span: Span::default(),
            bounds: vec![],
        });
        let t = tcx.param_ty(p);
        let rc_t = tcx.intern(TyKind::Rc(t));
        let vec_t = tcx.intern(TyKind::Vec(t));
        assert!(tcx.satisfies(rc_t, Bound::Clone) && !tcx.satisfies(vec_t, Bound::Clone));
        let pair = tcx.intern(TyKind::Tuple(vec![rc_t, Ty::I64]));
        assert!(tcx.satisfies(pair, Bound::Clone));
        assert!(tcx.has_param(rc_t) && tcx.needs_drop(rc_t));
        assert_eq!(tcx.subst(rc_t, &HashMap::from([(p, Ty::I64)])), rc);
    }

    /// `T{n} { a: T{n-1}, b: T{n-1} }` has 2^n paths to `T0`; whether it
    /// needs a drop must not depend on that.
    #[test]
    fn functions() {
        let mut tcx = TyCtx::new();
        let kinds = [(false, false), (true, false), (false, true), (true, true)];
        let [f, mf, rf, rmf] = kinds.map(|(mutable, borrowed)| {
            tcx.intern_fn(FnTy {
                mutable,
                borrowed,
                params: vec![Ty::I64, Ty::STRING],
                ret: Ty::BOOL,
            })
        });
        assert_eq!(tcx.display(f), "fn(i64, String) -> bool");
        assert_eq!(tcx.display(mf), "mut fn(i64, String) -> bool");
        assert_eq!(tcx.display(rf), "&fn(i64, String) -> bool");
        assert_eq!(tcx.display(rmf), "&mut fn(i64, String) -> bool");
        let unit = tcx.intern_fn(FnTy {
            mutable: true,
            borrowed: false,
            params: vec![],
            ret: Ty::UNIT,
        });
        assert_eq!(tcx.display(unit), "mut fn()");
        // A reference to an owned function isn't a borrowed function.
        let r = tcx.intern(TyKind::Ref(true, mf));
        assert_eq!(tcx.display(r), "&mut (mut fn(i64, String) -> bool)");

        for ty in [f, mf] {
            assert!(!tcx.is_copy(ty) && tcx.needs_drop(ty) && !tcx.contains_ref(ty));
        }
        for ty in [rf, rmf] {
            assert!(tcx.is_copy(ty) && !tcx.needs_drop(ty) && tcx.contains_ref(ty));
            assert_eq!(tcx.pointee(ty), None);
        }
        for ty in [f, mf, rf, rmf] {
            let boxed = tcx.intern(TyKind::Box(ty));
            for b in [Bound::Clone, Bound::Copy, Bound::Eq, Bound::Ord] {
                assert!(!tcx.satisfies(ty, b) || (b == Bound::Copy && tcx.is_copy(ty)));
                assert!(!tcx.satisfies(boxed, b));
            }
            assert!(tcx.never_cloned(boxed).is_some());
        }
        assert!(tcx.never_cloned(Ty::STRING).is_none());
        // References inside a signature aren't held by the function.
        let str_ref = tcx.intern(TyKind::Ref(false, Ty::STRING));
        let takes_ref = tcx.intern(TyKind::Fn {
            mutable: false,
            sig: vec![str_ref, rf, Ty::UNIT],
        });
        assert!(!tcx.contains_ref(takes_ref));

        // What a function can be used as.
        let fits = |a| [f, mf, rf, rmf].map(|b| tcx.same_fn(a, b));
        assert_eq!(fits(f), [true, true, false, false]);
        assert_eq!(fits(mf), [false, true, false, false]);
        assert_eq!(fits(rf), [false, false, true, true]);
        assert_eq!(fits(rmf), [false, false, false, true]);
        assert!(!tcx.same_fn(f, unit) && !tcx.same_fn(Ty::I64, Ty::I64));
    }

    #[test]
    fn needs_drop_is_linear_in_nesting() {
        let mut tcx = TyCtx::new();
        let field = |ty| FieldDef {
            name: "f".into(),
            sym: Symbol(0),
            ty,
            public: true,
        };
        let def = |fields| AdtDef {
            name: "T".into(),
            span: Span::default(),
            home: None,
            kind: AdtKind::Struct(fields),
            builtin: None,
            generic: None,
        };
        let mut ty = tcx.add_adt(def(vec![field(Ty::I64)]));
        for _ in 0..64 {
            ty = tcx.add_adt(def(vec![field(ty), field(ty)]));
        }
        assert!(!tcx.needs_drop(ty));
        let boxed = tcx.intern(TyKind::Box(Ty::I64));
        let top = tcx.add_adt(def(vec![field(ty), field(boxed)]));
        assert!(tcx.needs_drop(top));
    }

    #[test]
    fn builtin_enums_are_cached_instances() {
        let mut tcx = TyCtx::new();
        let o = tcx.option(Ty::I64);
        assert_eq!(tcx.option(Ty::I64), o);
        assert_ne!(tcx.option(Ty::BOOL), o);
        let b = tcx.intern(TyKind::Box(Ty::I64));
        let r = tcx.result(o, b);
        assert_eq!(tcx.result(o, b), r);
        assert_ne!(tcx.result(b, o), r);
        assert_eq!(tcx.display(r), "Result[Option[i64], Box[i64]]");
        let (_, def) = tcx.adt_of(o).unwrap();
        assert_eq!(def.builtin, Some(BuiltinEnum::Option));
        assert_eq!(def.variant_index(Symbol::NONE), Some(0));
        assert_eq!(tcx.variant_path(def, BuiltinEnum::SOME), "Some");
        assert_eq!(tcx.builtin_payload(o, BuiltinEnum::SOME), Some(Ty::I64));
        assert_eq!(tcx.builtin_payload(o, BuiltinEnum::NONE), None);
        assert_eq!(tcx.builtin_payload(r, BuiltinEnum::ERR), Some(b));
        // Neither is Copy; they need a drop if what they hold does.
        assert!(!tcx.is_copy(o) && !tcx.needs_drop(o));
        assert!(tcx.needs_drop(r));
        let rf = tcx.intern(TyKind::Ref(false, Ty::I64));
        let opt_ref = tcx.option(rf);
        assert!(tcx.contains_ref(opt_ref) && !tcx.contains_ref(r));
    }

    #[test]
    fn strings_are_owned() {
        let mut tcx = TyCtx::new();
        assert_eq!(tcx.display(Ty::STRING), "String");
        assert!(!tcx.is_copy(Ty::STRING) && tcx.needs_drop(Ty::STRING));
        let pair = tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::STRING]));
        let opt = tcx.option(Ty::STRING);
        assert!(tcx.needs_drop(pair) && tcx.needs_drop(opt));
        assert!(tcx.has_empty_value(Ty::STRING) && tcx.has_empty_value(opt));
        let res = tcx.result(Ty::I64, Ty::STRING);
        assert!(!tcx.has_empty_value(res) && !tcx.has_empty_value(pair));
    }

    #[test]
    fn vectors_are_owned() {
        let mut tcx = TyCtx::new();
        let v = tcx.intern(TyKind::Vec(Ty::I64));
        let vs = tcx.intern(TyKind::Vec(Ty::STRING));
        assert_eq!(tcx.display(vs), "Vec[String]");
        assert_eq!(tcx.vec_elem(v), Some(Ty::I64));
        assert_eq!(tcx.vec_elem(Ty::STRING), None);
        // A vector needs a drop even when its elements don't: it frees
        // its buffer.
        assert!(!tcx.is_copy(v) && tcx.needs_drop(v));
        assert!(tcx.has_empty_value(v) && tcx.has_empty_value(vs));
        let r = tcx.intern(TyKind::Ref(false, Ty::I64));
        let vr = tcx.intern(TyKind::Vec(r));
        assert!(tcx.contains_ref(vr) && !tcx.contains_ref(v));
    }

    fn field(name: &str, ty: Ty) -> FieldDef {
        FieldDef {
            name: name.into(),
            sym: Symbol(0),
            ty,
            public: true,
        }
    }

    fn variant(name: &str, fields: Vec<FieldDef>) -> VariantDef {
        VariantDef {
            name: name.into(),
            sym: Symbol(0),
            span: Span::default(),
            fields,
        }
    }

    fn param(tcx: &mut TyCtx, name: &str, bounds: &[Bound]) -> ParamId {
        tcx.add_param(ParamDef {
            name: name.into(),
            span: Span::default(),
            bounds: bounds.to_vec(),
        })
    }

    fn template(tcx: &mut TyCtx, name: &str, params: &[ParamId], kind: AdtKind) -> TemplateId {
        tcx.add_template(AdtTemplate {
            name: name.into(),
            span: Span::default(),
            home: None,
            params: params.to_vec(),
            kind,
            builtin: None,
        })
    }

    /// `type Pair[A, B] struct { a: A, b: B }`
    fn pair_template(tcx: &mut TyCtx) -> TemplateId {
        let (a, b) = (param(tcx, "A", &[]), param(tcx, "B", &[]));
        let fields = vec![field("a", tcx.param_ty(a)), field("b", tcx.param_ty(b))];
        template(tcx, "Pair", &[a, b], AdtKind::Struct(fields))
    }

    fn field_tys(tcx: &TyCtx, ty: Ty) -> Vec<Ty> {
        tcx.adt_of(ty).unwrap().1.all_field_tys()
    }

    #[test]
    fn instances_are_cached() {
        let mut tcx = TyCtx::new();
        let pair = pair_template(&mut tcx);
        let p = tcx.instance(pair, vec![Ty::I64, Ty::STRING]);
        assert_eq!(tcx.instance(pair, vec![Ty::I64, Ty::STRING]), p);
        assert_ne!(tcx.instance(pair, vec![Ty::STRING, Ty::I64]), p);
        let (_, def) = tcx.adt_of(p).unwrap();
        assert_eq!(def.name, "Pair");
        assert_eq!(def.generic, Some((pair, vec![Ty::I64, Ty::STRING])));
        assert_eq!(field_tys(&tcx, p), [Ty::I64, Ty::STRING]);
        let o = tcx.option(p);
        let pp = tcx.instance(pair, vec![p, o]);
        assert_eq!(
            tcx.display(pp),
            "Pair[Pair[i64, String], Option[Pair[i64, String]]]"
        );
        assert_eq!(field_tys(&tcx, pp), [p, o]);
        assert!(tcx.needs_drop(p) && !tcx.has_param(pp));
        let ints = tcx.instance(pair, vec![Ty::I64, Ty::I64]);
        assert!(!tcx.needs_drop(ints) && !tcx.is_copy(ints));
    }

    #[test]
    fn equal_instances_from_different_ways() {
        let mut tcx = TyCtx::new();
        let pair = pair_template(&mut tcx);
        let t = param(&mut tcx, "T", &[]);
        let u = param(&mut tcx, "U", &[]);
        let (tt, ut) = (tcx.param_ty(t), tcx.param_ty(u));
        let vec_int = tcx.intern(TyKind::Vec(Ty::I64));
        let direct = tcx.instance(pair, vec![vec_int, Ty::BOOL]);
        // Pair[T, U] with T = Vec[int], U = bool.
        let open = tcx.instance(pair, vec![tt, ut]);
        let map = HashMap::from([(t, vec_int), (u, Ty::BOOL)]);
        assert_eq!(tcx.subst(open, &map), direct);
        // Pair[Vec[T], bool] with T = int.
        let vec_t = tcx.intern(TyKind::Vec(tt));
        let half = tcx.instance(pair, vec![vec_t, Ty::BOOL]);
        assert_eq!(tcx.subst(half, &HashMap::from([(t, Ty::I64)])), direct);
        // The template's own type, through its parameters.
        let own = tcx.template_ty(pair);
        assert_eq!(tcx.template_ty(pair), own);
        let params = tcx.template(pair).params.clone();
        let map = params.into_iter().zip([vec_int, Ty::BOOL]).collect();
        assert_eq!(tcx.subst(own, &map), direct);
        // And the fields of an instance made from an open one.
        assert_eq!(field_tys(&tcx, half), [vec_t, Ty::BOOL]);
        assert_eq!(field_tys(&tcx, direct), [vec_int, Ty::BOOL]);
    }

    #[test]
    fn substitution() {
        let mut tcx = TyCtx::new();
        let t = param(&mut tcx, "T", &[]);
        let u = param(&mut tcx, "U", &[]);
        let (tt, ut) = (tcx.param_ty(t), tcx.param_ty(u));
        let r = tcx.intern(TyKind::Ref(true, tt));
        let b = tcx.intern(TyKind::Box(ut));
        let v = tcx.intern(TyKind::Vec(b));
        let res = tcx.result(v, tt);
        let tuple = tcx.intern(TyKind::Tuple(vec![r, v, res, Ty::BOOL]));
        assert_eq!(
            tcx.display(tuple),
            "(&mut T, Vec[Box[U]], Result[Vec[Box[U]], T], bool)"
        );
        let map = HashMap::from([(t, Ty::STRING), (u, Ty::I32)]);
        let new = tcx.subst(tuple, &map);
        assert_eq!(
            tcx.display(new),
            "(&mut String, Vec[Box[i32]], Result[Vec[Box[i32]], String], bool)"
        );
        assert!(tcx.has_param(tuple) && !tcx.has_param(new));
        assert_eq!(tcx.subst(new, &map), new);
        // A parameter that isn't in the map stays, and parameters are
        // replaced all at once: swapping T and U works.
        assert_eq!(tcx.subst(tt, &HashMap::from([(u, Ty::I64)])), tt);
        let tu = tcx.intern(TyKind::Tuple(vec![tt, ut]));
        let swapped = tcx.subst(tu, &HashMap::from([(t, ut), (u, tt)]));
        assert_eq!(tcx.display(swapped), "(U, T)");
        // No type is made for a type without parameters.
        let count = tcx.all().count();
        assert_eq!(tcx.subst(Ty::I64, &map), Ty::I64);
        assert_eq!(tcx.all().count(), count);
    }

    #[test]
    fn recursive_templates() {
        // type Tree[T] enum { Leaf, Node(l: Box[Tree[T]], x: T) }
        let mut tcx = TyCtx::new();
        let t = param(&mut tcx, "T", &[]);
        let tt = tcx.param_ty(t);
        tcx.begin_decls();
        let tree = template(&mut tcx, "Tree", &[t], AdtKind::Enum(vec![]));
        // Made before the fields are known, as by another type's field.
        let ints = tcx.instance(tree, vec![Ty::I64]);
        let own = tcx.template_ty(tree);
        let boxed = tcx.intern(TyKind::Box(own));
        let node = vec![field("l", boxed), field("x", tt)];
        let kind = AdtKind::Enum(vec![variant("Leaf", vec![]), variant("Node", node)]);
        // An answer from before the fields are known is forgotten.
        assert!(!tcx.needs_drop(ints));
        tcx.set_template_kind(tree, kind);
        assert!(tcx.finish_decls().fields.is_empty());
        assert!(tcx.needs_drop(ints));
        assert_eq!(field_tys(&tcx, own), [boxed, tt]);
        let box_ints = tcx.intern(TyKind::Box(ints));
        assert_eq!(field_tys(&tcx, ints), [box_ints, Ty::I64]);
        let (_, def) = tcx.adt_of(ints).unwrap();
        assert_eq!(tcx.variant_path(def, 1), "Tree.Node");
        // Made after the declarations.
        let strings = tcx.instance(tree, vec![Ty::STRING]);
        let box_strings = tcx.intern(TyKind::Box(strings));
        assert_eq!(field_tys(&tcx, strings), [box_strings, Ty::STRING]);
        assert!(!tcx.contains_itself(own));
    }

    #[test]
    fn mutually_recursive_templates() {
        // type A[T] struct { x: T, b: Vec[B[T, int]] }
        // type B[X, Y] struct { a: Option[Box[A[X]]], y: Y }
        let mut tcx = TyCtx::new();
        let (t, x, y) = (
            param(&mut tcx, "T", &[]),
            param(&mut tcx, "X", &[]),
            param(&mut tcx, "Y", &[]),
        );
        let (tt, xt, yt) = (tcx.param_ty(t), tcx.param_ty(x), tcx.param_ty(y));
        tcx.begin_decls();
        let a = template(&mut tcx, "A", &[t], AdtKind::Struct(vec![]));
        let b = template(&mut tcx, "B", &[x, y], AdtKind::Struct(vec![]));
        let bti = tcx.instance(b, vec![tt, Ty::I64]);
        let bs = tcx.intern(TyKind::Vec(bti));
        tcx.set_template_kind(a, AdtKind::Struct(vec![field("x", tt), field("b", bs)]));
        let ax = tcx.instance(a, vec![xt]);
        let bax = tcx.intern(TyKind::Box(ax));
        let oax = tcx.option(bax);
        tcx.set_template_kind(b, AdtKind::Struct(vec![field("a", oax), field("y", yt)]));
        assert!(tcx.finish_decls().fields.is_empty());

        let a_str = tcx.instance(a, vec![Ty::STRING]);
        let vec_b = field_tys(&tcx, a_str)[1];
        assert_eq!(tcx.display(vec_b), "Vec[B[String, i64]]");
        let b_str = tcx.vec_elem(vec_b).unwrap();
        assert_eq!(tcx.instance(b, vec![Ty::STRING, Ty::I64]), b_str);
        let back = tcx
            .builtin_payload(field_tys(&tcx, b_str)[0], BuiltinEnum::SOME)
            .unwrap();
        assert_eq!(tcx.box_inner(back), Some(a_str));
        assert_eq!(field_tys(&tcx, b_str)[1], Ty::I64);
    }

    /// Many templates, each holding a box of the one before.
    #[test]
    fn long_chains_of_templates() {
        let mut tcx = TyCtx::new();
        tcx.begin_decls();
        let mut last = None;
        for i in 0..100 {
            let t = param(&mut tcx, "T", &[]);
            let tt = tcx.param_ty(t);
            let inner = last.map_or(tt, |l| tcx.instance(l, vec![tt]));
            let boxed = tcx.intern(TyKind::Box(inner));
            let kind = AdtKind::Struct(vec![field("x", boxed)]);
            last = Some(template(&mut tcx, &format!("T{i}"), &[t], kind));
        }
        assert!(tcx.finish_decls().fields.is_empty());
        let ty = tcx.instance(last.unwrap(), vec![Ty::I64]);
        assert!(tcx.needs_drop(ty) && !tcx.contains_itself(ty));
    }

    #[test]
    fn parameters_get_the_strictest_answers() {
        let mut tcx = TyCtx::new();
        let t = param(&mut tcx, "T", &[]);
        let c = param(&mut tcx, "C", &[Bound::Copy]);
        let (tt, ct) = (tcx.param_ty(t), tcx.param_ty(c));
        assert!(!tcx.is_copy(tt) && tcx.needs_drop(tt));
        assert!(tcx.is_copy(ct) && !tcx.needs_drop(ct));
        for p in [tt, ct] {
            assert!(tcx.has_param(p) && !tcx.contains_ref(p));
            assert!(!tcx.has_empty_value(p));
            assert_eq!(tcx.deref_target(p), None);
            assert_eq!((tcx.auto_deref(p), tcx.strip_refs(p)), (p, p));
            assert_eq!(tcx.deref_mutability(p), None);
            assert!(!tcx.is_int(p) && !tcx.is_float(p));
            assert!(tcx.adt_of(p).is_none() && tcx.vec_elem(p).is_none());
            assert!(tcx.builtin_enum_of(p).is_none() && tcx.tuple_elems(p).is_none());
        }
        // Inside other types.
        let tuple = |tcx: &mut TyCtx, a, b| tcx.intern(TyKind::Tuple(vec![a, b]));
        let (tc, cc) = (tuple(&mut tcx, tt, ct), tuple(&mut tcx, ct, Ty::I64));
        assert!(!tcx.is_copy(tc) && tcx.needs_drop(tc));
        assert!(tcx.is_copy(cc) && !tcx.needs_drop(cc));
        let r = tcx.intern(TyKind::Ref(false, tt));
        assert!(tcx.is_copy(r) && !tcx.needs_drop(r) && tcx.contains_ref(r));
        assert_eq!(tcx.auto_deref(r), tt);
        let (ot, oc) = (tcx.option(tt), tcx.option(ct));
        assert!(tcx.needs_drop(ot) && !tcx.needs_drop(oc));
        assert!(tcx.has_empty_value(ot));
    }

    #[test]
    fn references_in_type_arguments_are_found() {
        let mut tcx = TyCtx::new();
        let r = tcx.intern(TyKind::Ref(false, Ty::STRING));
        let opt = tcx.option(r);
        let pair = pair_template(&mut tcx);
        let p = tcx.instance(pair, vec![Ty::I64, opt]);
        let v = tcx.intern(TyKind::Vec(p));
        assert!(tcx.contains_ref(p) && tcx.contains_ref(v));
        // Also when no field uses the argument.
        let t = param(&mut tcx, "T", &[]);
        let id = template(&mut tcx, "Id", &[t], AdtKind::Struct(vec![]));
        let hidden = tcx.instance(id, vec![r]);
        assert!(tcx.contains_ref(hidden) && !tcx.needs_drop(hidden));
        let plain = tcx.instance(pair, vec![Ty::I64, Ty::STRING]);
        assert!(!tcx.contains_ref(plain));
    }

    #[test]
    fn bounds() {
        use Bound::*;
        let mut tcx = TyCtx::new();
        let holds = |tcx: &TyCtx, ty| -> Vec<Bound> {
            let all = [Copy, Clone, Eq, Ord, Hash].into_iter();
            all.filter(|&b| tcx.satisfies(ty, b)).collect()
        };
        for ty in [Ty::I64, Ty::U8, Ty::BOOL, Ty::CHAR] {
            assert_eq!(holds(&tcx, ty), [Copy, Clone, Eq, Ord, Hash]);
        }
        assert_eq!(holds(&tcx, Ty::F64), [Copy, Clone, Eq, Ord]);
        assert_eq!(holds(&tcx, Ty::UNIT), [Copy, Clone, Eq, Hash]);
        assert_eq!(holds(&tcx, Ty::STRING), [Clone, Eq, Ord, Hash]);
        let ints = tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::I64]));
        let int_ref = tcx.intern(TyKind::Ref(false, Ty::I64));
        assert_eq!(holds(&tcx, ints), [Copy, Clone, Eq, Ord, Hash]);
        assert_eq!(holds(&tcx, int_ref), [Copy, Clone]);
        let (b, v) = (
            tcx.intern(TyKind::Box(Ty::I64)),
            tcx.intern(TyKind::Vec(Ty::I64)),
        );
        let o = tcx.option(Ty::I64);
        for ty in [b, v, o] {
            assert_eq!(holds(&tcx, ty), [Clone, Eq, Ord, Hash]);
        }
        // The part that is to blame, however deep it is. Types of the
        // program have nothing without an impl.
        let lone = tcx.add_adt(AdtDef {
            name: "Lone".into(),
            span: Span::default(),
            home: None,
            kind: AdtKind::Struct(vec![]),
            builtin: None,
            generic: None,
        });
        let nested = tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::F64, lone]));
        let nested = tcx.option(nested);
        let nested = tcx.intern(TyKind::Vec(nested));
        assert_eq!(holds(&tcx, nested), [Clone]);
        for (bound, ty) in [(Eq, lone), (Ord, lone), (Hash, Ty::F64)] {
            assert_eq!(
                tcx.find_impl(bound, nested),
                Err(crate::Missing { bound, ty })
            );
        }
        let ordering = tcx.ordering();
        assert_eq!(holds(&tcx, ordering), [Clone, Eq, Ord, Hash]);

        // A parameter has the bounds it declares, and Copy implies Clone.
        let cases: [(&[Bound], &[Bound]); 6] = [
            (&[], &[]),
            (&[Copy], &[Copy, Clone]),
            (&[Clone], &[Clone]),
            (&[Eq], &[Eq]),
            (&[Ord], &[Ord]),
            (&[Ord, Clone], &[Clone, Ord]),
        ];
        for (declared, expected) in cases {
            let p = param(&mut tcx, "T", declared);
            let ty = tcx.param_ty(p);
            assert_eq!(holds(&tcx, ty), expected);
            // Cloning a type clones the parameters in it, but not what a
            // reference points to.
            let vec = tcx.intern(TyKind::Vec(ty));
            let deep = tcx.result(Ty::I64, vec);
            let r = tcx.intern(TyKind::Ref(false, ty));
            assert_eq!(tcx.satisfies(deep, Clone), expected.contains(&Clone));
            assert!(tcx.satisfies(r, Clone));
        }
    }

    /// `Pair[P, P]`, nested 64 times, has a name of 2^64 parts.
    #[test]
    fn deeply_nested_instances() {
        let mut tcx = TyCtx::new();
        let pair = pair_template(&mut tcx);
        let t = param(&mut tcx, "T", &[]);
        let mut open = tcx.param_ty(t);
        let mut closed = Ty::STRING;
        for _ in 0..64 {
            open = tcx.instance(pair, vec![open, open]);
            open = tcx.intern(TyKind::Tuple(vec![open, open]));
            closed = tcx.instance(pair, vec![closed, closed]);
            closed = tcx.intern(TyKind::Tuple(vec![closed, closed]));
        }
        let map = HashMap::from([(t, Ty::STRING)]);
        assert_eq!(tcx.subst(open, &map), closed);
        assert!(tcx.needs_drop(closed) && !tcx.contains_ref(closed));
        assert!(!tcx.satisfies(open, Bound::Clone));
        let ints = tcx.subst(open, &HashMap::from([(t, Ty::I64)]));
        assert!(!tcx.needs_drop(ints));
        assert_eq!(
            tcx.display(closed),
            "(Pair[(Pair[(..), (..)], Pair[(..), (..)]), (Pair[(..), (..)], Pair[(..), (..)])], \
             Pair[(Pair[(..), (..)], Pair[(..), (..)]), (Pair[(..), (..)], Pair[(..), (..)])])"
        );
    }

    #[test]
    fn long_names_are_shortened() {
        let mut tcx = TyCtx::new();
        let mut ty = Ty::I64;
        for _ in 0..40 {
            ty = tcx.intern(TyKind::Box(ty));
        }
        let full = format!("{}i64{}", "Box[".repeat(40), "]".repeat(40));
        assert_eq!(full.len(), MAX_NAME + 3);
        let short = format!("{}..{}", "Box[".repeat(39), "]".repeat(39));
        assert_eq!(tcx.display(ty), short);
        // One level less fits.
        let inner = tcx.box_inner(ty).unwrap();
        assert_eq!(tcx.display(inner), full[4..full.len() - 1]);
        // The program's own names are never cut.
        let long = "N".repeat(1000);
        let t = param(&mut tcx, "T", &[]);
        let named = template(&mut tcx, &long, &[t], AdtKind::Struct(vec![]));
        let ty = tcx.instance(named, vec![Ty::I64]);
        assert_eq!(tcx.display(ty), format!("{long}[..]"));
    }

    #[test]
    fn integer_ranges() {
        assert_eq!(IntTy::I8.min(), -128);
        assert_eq!(IntTy::I8.max(), 127);
        assert_eq!(IntTy::U8.max(), 255);
        assert_eq!(IntTy::I64.min(), i64::MIN as i128);
        assert_eq!(IntTy::U64.max(), u64::MAX as i128);
    }
}
