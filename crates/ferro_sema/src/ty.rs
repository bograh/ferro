//! Interned semantic types. A `Ty` is a small copyable id into a `TyCtx`;
//! two types are equal exactly when their ids are equal.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use ferro_diag::Span;
use ferro_syntax::Symbol;

use crate::endless::EndlessField;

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
    Never,
    Error,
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

/// What a type parameter may require of its type arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bound {
    Copy,
    Clone,
    Eq,
    Ord,
}

#[derive(Clone, Debug)]
pub struct ParamDef {
    pub name: String,
    /// The span of the name in the declaration; empty for the parameters
    /// of `Option` and `Result`.
    pub span: Span,
    pub bounds: Vec<Bound>,
}

/// A generic struct or enum, such as `Stack[T]`. Its fields mention its
/// own parameters. `TyCtx::instance` makes types from it.
#[derive(Clone, Debug)]
pub struct AdtTemplate {
    /// The name without parameters: `Stack`.
    pub name: String,
    pub span: Span,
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
        match &self.kind {
            AdtKind::Struct(_) => &[],
            AdtKind::Enum(variants) => variants,
        }
    }

    /// The index of the struct field called `sym`.
    pub fn field_index(&self, sym: Symbol) -> Option<usize> {
        self.fields().iter().position(|f| f.sym == sym)
    }

    /// The index of the enum variant called `sym`.
    pub fn variant_index(&self, sym: Symbol) -> Option<usize> {
        self.variants().iter().position(|v| v.sym == sym)
    }

    /// How variant `vi` is written in messages: `Shape.Circle`, or just
    /// `Some` for a built-in enum.
    pub fn variant_path(&self, vi: u32) -> String {
        let v = &self.variants()[vi as usize].name;
        match self.builtin {
            Some(_) => v.clone(),
            None => format!("{}.{v}", self.name),
        }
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
    contains_ref: bool,
    /// The answer of `needs_drop`, once it has been asked.
    needs_drop: Cell<Option<bool>>,
}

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
    /// Whether some type has a cached `needs_drop`.
    drops_cached: Cell<bool>,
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
            drops_cached: Cell::new(false),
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
                    })
                    .into_iter()
                    .collect(),
            })
            .collect();
        self.add_template(AdtTemplate {
            name: which.name().to_string(),
            span: Span::default(),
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
        let info = TyInfo {
            has_param: matches!(kind, TyKind::Param(_)) || parts.iter().any(|t| self.has_param(*t)),
            contains_ref: matches!(kind, TyKind::Ref(..))
                || parts.iter().any(|t| self.contains_ref(*t)),
            needs_drop: Cell::new(None),
            kind: kind.clone(),
        };
        self.types.push(info);
        self.map.insert(kind, ty);
        ty
    }

    fn info(&self, ty: Ty) -> &TyInfo {
        &self.types[ty.0 as usize]
    }

    /// The types that a type of structure `kind` is written with: `A` and
    /// `B` for `(A, B)`, `T` for `Vec[T]`, the type arguments of an
    /// instance.
    pub(crate) fn parts<'a>(&'a self, kind: &'a TyKind) -> &'a [Ty] {
        match kind {
            TyKind::Tuple(elems) => elems,
            TyKind::Ref(_, inner) | TyKind::Box(inner) | TyKind::Vec(inner) => {
                std::slice::from_ref(inner)
            }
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
        while let Some(id) = self.unfilled.pop() {
            let (t, args) = self.adt(id).generic.clone().expect("an instance");
            let def = self.template(t);
            let mut kind = def.kind.clone();
            let map = def.params.iter().copied().zip(args).collect();
            kind.for_each_field(|f| f.ty = self.subst(f.ty, &map));
            self.adts[id.0 as usize].kind = kind;
        }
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
            TyKind::Tuple(elems) => {
                let elems = self.subst_all(elems, map, done);
                let new = self.intern(TyKind::Tuple(elems));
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
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::String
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

    /// True if `ty` has what the bound `b` asks for. This is the one place
    /// that decides it, for type arguments and for what a generic body may
    /// do with a `T`. Traits (plan 9) will replace the answers for `Clone`,
    /// `Eq` and `Ord` on the program's own types.
    pub fn satisfies(&self, ty: Ty, b: Bound) -> bool {
        match b {
            Bound::Copy => self.is_copy(ty),
            // Every type but a parameter can be cloned, for now. A copy of
            // a reference needs nothing from what it points to.
            Bound::Clone => {
                self.pointee(ty).is_some()
                    || self.parts_with_params(ty).into_iter().all(|t| {
                        !matches!(self.kind(t), TyKind::Param(_))
                            || self.declares(t, Bound::Clone)
                            || self.declares(t, Bound::Copy)
                    })
            }
            // The types that `==` compares.
            Bound::Eq => match self.kind(ty) {
                TyKind::Int(_)
                | TyKind::Float(_)
                | TyKind::Char
                | TyKind::Bool
                | TyKind::Unit
                | TyKind::String => true,
                TyKind::Param(_) => self.declares(ty, b),
                TyKind::Tuple(_)
                | TyKind::Adt(_)
                | TyKind::Ref(..)
                | TyKind::Box(_)
                | TyKind::Vec(_)
                | TyKind::Never
                | TyKind::Error => false,
            },
            // The types that `<` compares.
            Bound::Ord => match self.kind(ty) {
                TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool => true,
                TyKind::Param(_) => self.declares(ty, b),
                TyKind::Unit
                | TyKind::String
                | TyKind::Tuple(_)
                | TyKind::Adt(_)
                | TyKind::Ref(..)
                | TyKind::Box(_)
                | TyKind::Vec(_)
                | TyKind::Never
                | TyKind::Error => false,
            },
        }
    }

    /// True if `ty` is a parameter declared with the bound `b`.
    fn declares(&self, ty: Ty, b: Bound) -> bool {
        match self.kind(ty) {
            TyKind::Param(p) => self.param(*p).bounds.contains(&b),
            _ => false,
        }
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

    /// What `*v` is for a value `v` of type `ty`: the pointee of a
    /// reference or the contents of a box.
    pub fn deref_target(&self, ty: Ty) -> Option<Ty> {
        self.pointee(ty)
            .map(|(t, _)| t)
            .or_else(|| self.box_inner(ty))
    }

    /// `ty` with every level of reference and box removed: field access
    /// and method calls look through any number of both.
    pub fn auto_deref(&self, mut ty: Ty) -> Ty {
        while let Some(inner) = self.deref_target(ty) {
            ty = inner;
        }
        ty
    }

    /// `ty` with every level of reference removed, but not boxes:
    /// patterns and `.clone()` look through references only.
    pub fn strip_refs(&self, mut ty: Ty) -> Ty {
        while let Some((inner, _)) = self.pointee(ty) {
            ty = inner;
        }
        ty
    }

    /// Whether a place reached by auto-deref through `ty` may be mutated:
    /// `None` if `ty` goes through no reference (the place's root variable
    /// decides, also through boxes), otherwise true only if every
    /// reference on the way is `&mut`.
    pub fn deref_mutability(&self, mut ty: Ty) -> Option<bool> {
        let mut result = None;
        loop {
            if let Some((inner, mutable)) = self.pointee(ty) {
                result = Some(result.unwrap_or(true) && mutable);
                ty = inner;
            } else if let Some(inner) = self.box_inner(ty) {
                ty = inner;
            } else {
                return result;
            }
        }
    }

    /// True if a value of type `ty` can hold a reference anywhere. Fields
    /// can't be references (E0310), so only a type argument puts one into
    /// a struct or enum: `Some(r)` would make an `Option[&T]`. A parameter
    /// holds none, because no type argument may.
    pub fn contains_ref(&self, ty: Ty) -> bool {
        self.info(ty).contains_ref
    }

    /// True if dropping a value of type `ty` must free memory: a box, a
    /// string or a vector, or a tuple, struct or enum that holds one
    /// anywhere. A parameter counts too, unless it is `Copy`.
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
            TyKind::Box(_) | TyKind::String | TyKind::Vec(_) => true,
            TyKind::Param(_) => !self.is_copy(ty),
            // A type seen before either needs no drop (otherwise the
            // search would have stopped there) or is being looked at: a
            // type that contains itself does so through a box or a vector,
            // which answers the question on its own.
            TyKind::Tuple(elems) => {
                seen.insert(ty) && elems.iter().any(|t| self.find_drop(*t, seen))
            }
            TyKind::Adt(id) => {
                seen.insert(ty)
                    && self
                        .adt(*id)
                        .all_field_tys()
                        .into_iter()
                        .any(|t| self.find_drop(t, seen))
            }
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Ref(..)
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
    /// `()`, references, parameters bounded by `Copy`, and tuples made only
    /// of such types. Structs, enums, boxes, strings, vectors and other
    /// parameters are moved.
    pub fn is_copy(&self, ty: Ty) -> bool {
        match self.kind(ty) {
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Never
            | TyKind::Error
            | TyKind::Ref(..) => true,
            TyKind::Tuple(elems) => elems.iter().all(|t| self.is_copy(*t)),
            TyKind::Param(_) => self.declares(ty, Bound::Copy),
            TyKind::Adt(_) | TyKind::Box(_) | TyKind::String | TyKind::Vec(_) => false,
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
                out.push_str(&def.name);
                match def.generic {
                    Some(_) => ("[", "]"),
                    None => ("", ""),
                }
            }
            TyKind::Param(p) => (self.param(*p).name.as_str(), ""),
            TyKind::Ref(false, _) => ("&", ""),
            TyKind::Ref(true, _) => ("&mut ", ""),
            TyKind::Box(_) => ("Box[", "]"),
            TyKind::String => ("String", ""),
            TyKind::Vec(_) => ("Vec[", "]"),
            TyKind::Never => ("!", ""),
            TyKind::Error => ("{error}", ""),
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

    /// `T{n} { a: T{n-1}, b: T{n-1} }` has 2^n paths to `T0`; whether it
    /// needs a drop must not depend on that.
    #[test]
    fn needs_drop_is_linear_in_nesting() {
        let mut tcx = TyCtx::new();
        let field = |ty| FieldDef {
            name: "f".into(),
            sym: Symbol(0),
            ty,
        };
        let def = |fields| AdtDef {
            name: "T".into(),
            span: Span::default(),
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
        assert_eq!(def.variant_path(BuiltinEnum::SOME), "Some");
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

    #[test]
    fn integer_ranges() {
        assert_eq!(IntTy::I8.min(), -128);
        assert_eq!(IntTy::I8.max(), 127);
        assert_eq!(IntTy::U8.max(), 255);
        assert_eq!(IntTy::I64.min(), i64::MIN as i128);
        assert_eq!(IntTy::U64.max(), u64::MAX as i128);
    }
}
