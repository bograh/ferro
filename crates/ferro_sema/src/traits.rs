//! Traits and impls, and the one answer to "does this type implement that
//! trait?", which is `TyCtx::find_impl`. The declarations are checked in
//! `impls`, and calls in `trait_call`.
//!
//! An impl is found by its trait and the type's outermost constructor, and
//! each such pair has at most one. So a lookup is the whole search, and
//! what is left to ask is about the type arguments, which are smaller.

use std::collections::HashSet;

use ferro_diag::Span;
use ferro_syntax::Symbol;
use ferro_syntax::ast::ReceiverKind;

use crate::{
    AdtDef, AdtId, AdtKind, ChanEnd, FnId, FnSig, Home, ParamId, TemplateId, Ty, TyCtx, TyKind,
    VariantDef,
};

/// A trait of the program: an index into `TyCtx::traits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TraitId(pub u32);

/// A trait: what a type parameter may require of its type arguments, and
/// what an impl is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bound {
    /// Only a bound: programs can't implement it.
    Copy,
    Clone,
    Eq,
    Ord,
    Hash,
    Display,
    /// Only for impls: it can't be a bound (E0270).
    Drop,
    /// A trait that the program declares.
    User(TraitId),
}

impl Bound {
    /// The built-in traits, by name. A program can't declare a trait with
    /// one of these names, but it can declare a type.
    pub const BUILTIN: [(&'static str, Bound); 7] = [
        ("Copy", Bound::Copy),
        ("Clone", Bound::Clone),
        ("Eq", Bound::Eq),
        ("Ord", Bound::Ord),
        ("Hash", Bound::Hash),
        ("Display", Bound::Display),
        ("Drop", Bound::Drop),
    ];

    pub fn builtin(name: &str) -> Option<Bound> {
        let mut all = Bound::BUILTIN.into_iter();
        all.find(|(n, _)| *n == name).map(|(_, b)| b)
    }

    /// The operation that an impl of this trait defines.
    pub fn op(self) -> Option<Op> {
        match self {
            Bound::Clone => Some(Op::Clone),
            Bound::Eq => Some(Op::Eq),
            Bound::Ord => Some(Op::Ord),
            Bound::Hash => Some(Op::Hash),
            Bound::Display => Some(Op::Display),
            Bound::Drop => Some(Op::Drop),
            Bound::Copy | Bound::User(_) => None,
        }
    }
}

/// Something that generated code does with a value, and that a type of the
/// program can define itself: with the one method of a built-in trait.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Clone,
    /// `==`, `!=` and `contains`.
    Eq,
    /// `<`, `<=`, `>` and `>=`.
    Ord,
    Hash,
    /// `{}`.
    Display,
    Drop,
}

impl Op {
    pub const ALL: [Op; 6] = [Op::Clone, Op::Eq, Op::Ord, Op::Hash, Op::Display, Op::Drop];

    pub fn bound(self) -> Bound {
        match self {
            Op::Clone => Bound::Clone,
            Op::Eq => Bound::Eq,
            Op::Ord => Bound::Ord,
            Op::Hash => Bound::Hash,
            Op::Display => Bound::Display,
            Op::Drop => Bound::Drop,
        }
    }

    /// The name of the trait's method.
    pub fn method(self) -> &'static str {
        match self {
            Op::Clone => "clone",
            Op::Eq => "eq",
            Op::Ord => "cmp",
            Op::Hash => "hash",
            Op::Display => "to_string",
            Op::Drop => "drop",
        }
    }

    pub fn receiver(self) -> ReceiverKind {
        match self {
            Op::Clone | Op::Eq | Op::Ord | Op::Hash | Op::Display => ReceiverKind::Ref,
            Op::Drop => ReceiverKind::RefMut,
        }
    }

    /// Whether an impl may leave the method out, which selects the
    /// compiler's own version, made field by field.
    pub fn has_default(self) -> bool {
        match self {
            Op::Clone | Op::Eq | Op::Ord | Op::Hash => true,
            Op::Display | Op::Drop => false,
        }
    }
}

/// What runs when `op` is applied to a value (see `TyCtx::op_impl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpImpl {
    /// This function of the program, with these type arguments.
    User(FnId, Vec<Ty>),
    /// Code that the compiler makes. It applies `op` to the types that
    /// `TyCtx::op_parts` lists.
    Builtin,
}

/// A trait that the program declares.
#[derive(Clone, Debug)]
pub struct TraitDef {
    pub name: String,
    pub span: Span,
    pub home: Home,
    /// What `Self` is in the trait's signatures and default methods: a
    /// type parameter with this trait as its bound.
    pub self_param: ParamId,
    /// In declaration order. Empty until the functions are collected.
    pub methods: Vec<TraitMethod>,
}

/// A method or associated function of a trait.
#[derive(Clone, Copy, Debug)]
pub struct TraitMethod {
    pub name: Symbol,
    /// The function that calls name. It is generic over `Self`. What runs
    /// is found by `TyCtx::trait_fn`: the impl's version, or this function
    /// itself as the default.
    pub func: FnId,
    /// Whether it has a body.
    pub default: bool,
}

/// An index into `TyCtx::impls`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImplId(pub u32);

/// `impl[params] bound for ty { .. }`
#[derive(Clone, Debug)]
pub struct ImplDef {
    pub bound: Bound,
    pub params: Vec<ParamId>,
    /// Its type arguments are `params`, each once, in any order.
    pub ty: Ty,
    /// The span of the header, from the trait's name to the type.
    pub span: Span,
    /// The impl's function for each method of the trait. `None` where it
    /// has none: the trait's default runs, or for a built-in trait, the
    /// compiler's version.
    pub methods: Vec<Option<FnId>>,
}

/// The outermost part of a type, by which impls are found. Types without
/// one (references, functions, `dyn` types, type parameters, `!`) have no
/// impls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TyCtor {
    /// A type without parts: a number, `bool`, `char`, `()` or `String`.
    Plain(Ty),
    /// A tuple of this many elements.
    Tuple(usize),
    Box,
    Rc,
    Task,
    Mutex,
    Vec,
    Chan(ChanEnd),
    /// A struct or enum without type parameters.
    Adt(AdtId),
    /// Every instance of a generic struct or enum.
    Template(TemplateId),
}

/// How a type implements a trait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImplSource {
    /// With this impl of the program, whose parameters are these types.
    Written(ImplId, Vec<Ty>),
    /// Without one: the compiler knows how.
    Builtin,
    /// The type is a type parameter with this bound. Which impl it is
    /// depends on its type argument.
    Param,
}

/// Why a type doesn't implement a trait: `ty`, which is the type itself or
/// a part of it, doesn't implement `bound`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missing {
    pub bound: Bound,
    pub ty: Ty,
}

/// Whether a type has a trait without an impl of the program.
#[derive(Clone, Copy)]
enum Has {
    Yes,
    No,
    /// If the types that it is written with have it: the elements of a
    /// tuple or vector, the type arguments of `Option`.
    IfParts,
}

/// The bounds that are being looked for or have been found.
type Seen = HashSet<(Bound, Ty)>;

impl TyCtx {
    // ----- declarations --------------------------------------------------

    pub fn add_trait(&mut self, def: TraitDef) {
        self.traits.push(def);
    }

    /// The id that the next `add_trait` gives.
    pub fn next_trait(&self) -> TraitId {
        TraitId(self.traits.len() as u32)
    }

    pub fn trait_def(&self, id: TraitId) -> &TraitDef {
        &self.traits[id.0 as usize]
    }

    pub fn traits(&self) -> impl Iterator<Item = (TraitId, &TraitDef)> {
        let all = self.traits.iter().enumerate();
        all.map(|(i, def)| (TraitId(i as u32), def))
    }

    pub fn set_trait_methods(&mut self, id: TraitId, methods: Vec<TraitMethod>) {
        self.traits[id.0 as usize].methods = methods;
    }

    /// The trait's name, for messages.
    pub fn bound_name(&self, b: Bound) -> String {
        let name = match b {
            Bound::Copy => "Copy",
            Bound::Clone => "Clone",
            Bound::Eq => "Eq",
            Bound::Ord => "Ord",
            Bound::Hash => "Hash",
            Bound::Display => "Display",
            Bound::Drop => "Drop",
            Bound::User(t) => {
                let def = self.trait_def(t);
                return self.qualified(Some(def.home), &def.name);
            }
        };
        name.to_string()
    }

    /// Declares an impl. `Err` with the one that is there already, if the
    /// trait has one for this type constructor.
    pub fn add_impl(&mut self, def: ImplDef) -> Result<ImplId, ImplId> {
        let ctor = self.ctor(def.ty).expect("a type that can have impls");
        let key = (def.bound, ctor);
        if let Some(&prev) = self.impl_by_ctor.get(&key) {
            return Err(prev);
        }
        let id = ImplId(self.impls.len() as u32);
        self.impls.push(def);
        self.impl_by_ctor.insert(key, id);
        Ok(id)
    }

    pub fn set_impl_methods(&mut self, id: ImplId, methods: Vec<Option<FnId>>) {
        self.impls[id.0 as usize].methods = methods;
    }

    pub fn impl_def(&self, id: ImplId) -> &ImplDef {
        &self.impls[id.0 as usize]
    }

    pub fn impls(&self) -> &[ImplDef] {
        &self.impls
    }

    /// Whether the program defines `op` for some type.
    pub fn has_user_op(&self, op: Op) -> bool {
        self.impls
            .iter()
            .any(|i| i.bound == op.bound() && i.methods.iter().any(Option::is_some))
    }

    // ----- the query -----------------------------------------------------

    pub fn ctor(&self, ty: Ty) -> Option<TyCtor> {
        match self.kind(ty) {
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::String => Some(TyCtor::Plain(ty)),
            TyKind::Tuple(elems) => Some(TyCtor::Tuple(elems.len())),
            // An impl for `Box[T]` is for every type that `T` can stand
            // for, and that is never a `dyn` type.
            TyKind::Box(inner) | TyKind::Rc(inner) if self.dyn_of(*inner).is_some() => None,
            TyKind::Box(_) => Some(TyCtor::Box),
            TyKind::Rc(_) => Some(TyCtor::Rc),
            TyKind::Task(_) => Some(TyCtor::Task),
            TyKind::Mutex(_) => Some(TyCtor::Mutex),
            TyKind::Chan(end, _) => Some(TyCtor::Chan(*end)),
            TyKind::Vec(_) => Some(TyCtor::Vec),
            TyKind::Adt(id) => Some(match &self.adt(*id).generic {
                Some((t, _)) => TyCtor::Template(*t),
                None => TyCtor::Adt(*id),
            }),
            TyKind::Param(_)
            | TyKind::Ref(..)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Dyn(_)
            | TyKind::Env(_)
            | TyKind::Never
            | TyKind::Error => None,
        }
    }

    /// The impl of `b` for the constructor of `ty`, whether or not the
    /// bounds of its parameters hold.
    pub fn impl_of(&self, b: Bound, ty: Ty) -> Option<ImplId> {
        if self.impls.is_empty() {
            return None;
        }
        self.impl_by_ctor.get(&(b, self.ctor(ty)?)).copied()
    }

    /// The impl of `b` for the types with the constructor `ctor`.
    pub fn impl_for(&self, b: Bound, ctor: TyCtor) -> Option<ImplId> {
        self.impl_by_ctor.get(&(b, ctor)).copied()
    }

    /// The parameter of the impl `id` that is type argument `n` of its type.
    pub fn impl_param(&self, id: ImplId, n: usize) -> ParamId {
        let arg = self.parts(self.kind(self.impl_def(id).ty))[n];
        match self.kind(arg) {
            TyKind::Param(p) => *p,
            _ => unreachable!("the type arguments of an impl are parameters"),
        }
    }

    /// The types that the parameters of the impl `id` are for `ty`, one of
    /// the types that it covers.
    pub fn impl_args(&self, id: ImplId, ty: Ty) -> Vec<Ty> {
        let def = self.impl_def(id);
        let declared = self.parts(self.kind(def.ty));
        let args = self.parts(self.kind(ty));
        let arg = |&p: &ParamId| {
            let at = declared.iter().position(|&t| t == self.param_ty(p));
            args[at.expect("the impl's type has every parameter")]
        };
        def.params.iter().map(arg).collect()
    }

    /// How `ty` implements `b`, or what stands in the way. Everything that
    /// depends on a type having a trait asks this.
    ///
    /// It always ends: an impl asks about the type arguments, which are
    /// smaller types, and a question that comes up while it is being
    /// answered counts as "yes", because nothing else stands in the way.
    pub fn find_impl(&self, b: Bound, ty: Ty) -> Result<ImplSource, Missing> {
        self.find_impl_in(b, ty, &mut Seen::new())
    }

    /// True if `ty` implements `b`.
    pub fn satisfies(&self, ty: Ty, b: Bound) -> bool {
        self.find_impl(b, ty).is_ok()
    }

    fn find_impl_in(&self, b: Bound, ty: Ty, seen: &mut Seen) -> Result<ImplSource, Missing> {
        if let TyKind::Param(_) = self.kind(ty) {
            return match self.declares(ty, b) {
                true => Ok(ImplSource::Param),
                false => Err(Missing { bound: b, ty }),
            };
        }
        // The value has the trait, whatever its type is, and nothing else is
        // known about it.
        if let TyKind::Dyn(its) = self.kind(ty) {
            return match *its == b {
                true => Ok(ImplSource::Builtin),
                false => Err(Missing { bound: b, ty }),
            };
        }
        if let Some(id) = self.impl_of(b, ty) {
            let args = self.impl_args(id, ty);
            if seen.insert((b, ty)) {
                for (&p, &arg) in self.impl_def(id).params.iter().zip(&args) {
                    for &need in &self.param(p).bounds {
                        self.find_impl_in(need, arg, seen)?;
                    }
                }
            }
            return Ok(ImplSource::Written(id, args));
        }
        // `{}` looks through references, boxes and `Rc`s.
        if b == Bound::Display
            && let Some(inner) = self.deref_target(ty)
        {
            self.find_impl_in(b, inner, seen)?;
            return Ok(ImplSource::Builtin);
        }
        let missing = match b {
            Bound::Copy => (!self.is_copy(ty)).then_some(ty),
            Bound::Clone => {
                self.clone_parts(ty, seen)?;
                None
            }
            Bound::Eq | Bound::Ord | Bound::Hash => {
                let has = match b {
                    Bound::Eq => self.has_eq(ty),
                    Bound::Ord => self.has_ord(ty),
                    _ => self.has_hash(ty),
                };
                match has {
                    Has::Yes => None,
                    Has::No => Some(ty),
                    Has::IfParts => {
                        // A type can mention one part very often. The parts
                        // that were seen have the trait: otherwise the
                        // search would have ended there.
                        if seen.insert((b, ty)) {
                            for &part in self.parts(self.kind(ty)) {
                                self.find_impl_in(b, part, seen)?;
                            }
                        }
                        None
                    }
                }
            }
            Bound::Display => (!self.has_display(ty)).then_some(ty),
            Bound::Drop | Bound::User(_) => Some(ty),
        };
        match missing {
            Some(ty) => Err(Missing { bound: b, ty }),
            None => Ok(ImplSource::Builtin),
        }
    }

    /// True if `ty` is a parameter declared with the bound `b`, or with
    /// `Copy`, which includes `Clone`.
    pub(crate) fn declares(&self, ty: Ty, b: Bound) -> bool {
        match self.kind(ty) {
            TyKind::Param(p) => {
                let bounds = &self.param(*p).bounds;
                bounds.contains(&b) || (b == Bound::Clone && bounds.contains(&Bound::Copy))
            }
            _ => false,
        }
    }

    // What the compiler's own versions cover: types without an impl of the
    // program, and not type parameters.

    /// Whether the compiler can clone a `ty`, part by part: every value in
    /// it must implement `Clone`, by an impl or in this way too. A copy of
    /// a value with a `drop` of its own would run that twice, so a type
    /// with an impl of `Drop` needs one of `Clone`.
    ///
    /// While the program's types are being declared, some have no fields
    /// yet. Then the answer can be a "yes" that turns into a "no" (see
    /// `Checker::check_late_bounds`).
    fn clone_parts(&self, ty: Ty, seen: &mut Seen) -> Result<(), Missing> {
        // In generic code, a type argument has to be `Clone` even if the
        // type only holds an `Rc` of it.
        let missing = |ty| {
            let bound = Bound::Clone;
            Err(Missing { bound, ty })
        };
        let mut params = self.clone_params(ty).into_iter();
        if let Some(ty) = params.find(|t| !self.declares(*t, Bound::Clone)) {
            return missing(ty);
        }
        if self.all_clone() {
            return Ok(());
        }
        // Without recursion: types can be linked into long chains.
        let mut todo = vec![ty];
        while let Some(ty) = todo.pop() {
            if seen.contains(&(Bound::Clone, ty)) {
                continue;
            }
            if self.impl_of(Bound::Clone, ty).is_some() {
                self.find_impl_in(Bound::Clone, ty, seen)?;
                continue;
            }
            seen.insert((Bound::Clone, ty));
            match self.kind(ty) {
                TyKind::Adt(_) if self.has_drop_impl(ty) => return missing(ty),
                TyKind::Param(_) if !self.declares(ty, Bound::Clone) => return missing(ty),
                // It may have captured something that can't be cloned.
                TyKind::Fn { .. } | TyKind::FnRef { .. } | TyKind::Env(_) => return missing(ty),
                // Its table has no clone.
                TyKind::Dyn(_) => return missing(ty),
                // Only one goroutine may join it.
                TyKind::Task(_) => return missing(ty),
                // A clone would read the contents without locking them.
                TyKind::Mutex(_) => return missing(ty),
                TyKind::Tuple(_)
                | TyKind::Adt(_)
                | TyKind::Box(_)
                | TyKind::Vec(_)
                | TyKind::Rc(_)
                | TyKind::Chan(..) => {
                    // The first of them is looked at next.
                    todo.extend(self.op_parts(Op::Clone, ty).into_iter().rev());
                }
                TyKind::Int(_)
                | TyKind::Float(_)
                | TyKind::Bool
                | TyKind::Char
                | TyKind::Unit
                | TyKind::Param(_)
                | TyKind::Ref(..)
                | TyKind::String
                | TyKind::Never
                | TyKind::Error => {}
            }
        }
        Ok(())
    }

    /// Whether the program defines what happens when a `ty` is dropped.
    /// Such a value can't be taken apart, because its `drop` needs all of
    /// it. Types that only contain one don't count.
    pub fn has_drop_impl(&self, ty: Ty) -> bool {
        self.impl_of(Bound::Drop, ty).is_some()
    }

    /// The types that `==` compares. (Here and below, an error type is
    /// reported already.)
    fn has_eq(&self, ty: Ty) -> Has {
        match self.kind(ty) {
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Char
            | TyKind::Bool
            | TyKind::Unit
            | TyKind::String
            | TyKind::Error => Has::Yes,
            TyKind::Tuple(_) | TyKind::Box(_) | TyKind::Rc(_) | TyKind::Vec(_) => Has::IfParts,
            TyKind::Adt(id) => self.adt_has_ops(self.adt(*id)),
            TyKind::Param(_)
            | TyKind::Ref(..)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Dyn(_)
            | TyKind::Chan(..)
            | TyKind::Env(_)
            | TyKind::Never => Has::No,
        }
    }

    /// The types that `<` compares: those that `==` does, but for `()`,
    /// which has only one value.
    fn has_ord(&self, ty: Ty) -> Has {
        match self.kind(ty) {
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Char
            | TyKind::Bool
            | TyKind::String
            | TyKind::Error => Has::Yes,
            TyKind::Tuple(_) | TyKind::Box(_) | TyKind::Rc(_) | TyKind::Vec(_) => Has::IfParts,
            TyKind::Adt(id) => self.adt_has_ops(self.adt(*id)),
            TyKind::Unit
            | TyKind::Param(_)
            | TyKind::Ref(..)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Dyn(_)
            | TyKind::Chan(..)
            | TyKind::Env(_)
            | TyKind::Never => Has::No,
        }
    }

    /// The types with a built-in `hash`. Floats have none, so that `NaN`
    /// can't be lost in a map.
    fn has_hash(&self, ty: Ty) -> Has {
        match self.kind(ty) {
            TyKind::Int(_)
            | TyKind::Char
            | TyKind::Bool
            | TyKind::Unit
            | TyKind::String
            | TyKind::Error => Has::Yes,
            TyKind::Tuple(_) | TyKind::Box(_) | TyKind::Rc(_) | TyKind::Vec(_) => Has::IfParts,
            TyKind::Adt(id) => self.adt_has_ops(self.adt(*id)),
            TyKind::Float(_)
            | TyKind::Param(_)
            | TyKind::Ref(..)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Dyn(_)
            | TyKind::Chan(..)
            | TyKind::Env(_)
            | TyKind::Never => Has::No,
        }
    }

    /// Whether a struct or enum has `Eq`, `Ord` and `Hash` without an impl:
    /// only the built-in ones do. The fields aren't looked at: while types
    /// are declared, they aren't known yet.
    fn adt_has_ops(&self, def: &AdtDef) -> Has {
        match def.builtin.is_some() || self.is_ordering_def(def) {
            true => Has::IfParts,
            false => Has::No,
        }
    }

    /// The types that `{}` prints without an impl, and without looking at
    /// what they point to.
    fn has_display(&self, ty: Ty) -> bool {
        match self.kind(ty) {
            TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool | TyKind::String => {
                true
            }
            TyKind::Unit
            | TyKind::Param(_)
            | TyKind::Tuple(_)
            | TyKind::Adt(_)
            | TyKind::Ref(..)
            | TyKind::Box(_)
            | TyKind::Rc(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Vec(_)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Dyn(_)
            | TyKind::Env(_)
            | TyKind::Never
            | TyKind::Error => false,
        }
    }

    // ----- what runs -----------------------------------------------------

    /// The function that a call of method `n` of the trait `t` runs when
    /// `Self` is `ty`, which implements the trait and isn't a type
    /// parameter, and its type arguments.
    pub fn trait_fn(&self, t: TraitId, n: usize, ty: Ty) -> (FnId, Vec<Ty>) {
        let id = self
            .impl_of(Bound::User(t), ty)
            .unwrap_or_else(|| panic!("`{}` has no impl for this call", self.display(ty)));
        match self.impl_def(id).methods[n] {
            Some(f) => (f, self.impl_args(id, ty)),
            None => (self.trait_def(t).methods[n].func, vec![ty]),
        }
    }

    /// What `op` on a value of type `ty` runs. Whether `ty` has the
    /// operation at all was checked before.
    pub fn op_impl(&self, op: Op, ty: Ty) -> OpImpl {
        if let Some(id) = self.impl_of(op.bound(), ty)
            && let Some(&Some(f)) = self.impl_def(id).methods.first()
        {
            return OpImpl::User(f, self.impl_args(id, ty));
        }
        OpImpl::Builtin
    }

    /// The types to which the compiler's version of `op` for `ty` applies
    /// `op` in turn. The program's own `drop` is followed by the
    /// compiler's, so this counts for it too.
    pub fn op_parts(&self, op: Op, ty: Ty) -> Vec<Ty> {
        if op == Op::Display {
            // `{}` never looks at the fields or elements of a value.
            return self.deref_target(ty).into_iter().collect();
        }
        match self.kind(ty) {
            TyKind::Tuple(elems) | TyKind::Env(elems) => elems.clone(),
            TyKind::Box(inner) | TyKind::Vec(inner) => vec![*inner],
            TyKind::Adt(id) => self.adt(*id).all_field_tys(),
            // The other operations work on the reference, and leave what
            // it points to alone.
            TyKind::Ref(..) => vec![],
            // What a function captured is dropped by code that is made
            // where the closure is, for its environment.
            TyKind::Fn { .. } | TyKind::FnRef { .. } => vec![],
            // The table has a function for each operation, which is made
            // for the type of the value where it becomes a `dyn`.
            TyKind::Dyn(_) => vec![],
            // A clone is another handle to the same value.
            TyKind::Rc(inner) => match op {
                Op::Clone => vec![],
                Op::Eq | Op::Ord | Op::Hash | Op::Display | Op::Drop => vec![*inner],
            },
            // A result that nobody joins is dropped where the goroutine
            // ends. A clone of a channel end is another handle. The values
            // still in a channel are dropped with it; it can't be compared,
            // hashed or printed with `{}`.
            // A mutex is dropped with its contents, and nothing else
            // looks inside: no clone, no comparison, and `{:?}` prints
            // only the type.
            TyKind::Task(inner) | TyKind::Chan(_, inner) | TyKind::Mutex(inner) => match op {
                Op::Drop => vec![*inner],
                Op::Clone | Op::Eq | Op::Ord | Op::Hash | Op::Display => vec![],
            },
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Param(_)
            | TyKind::String
            | TyKind::Never
            | TyKind::Error => vec![],
        }
    }

    // ----- built-in traits -----------------------------------------------

    /// The signature that the method of `op` has for the type `ty`. The
    /// receiver comes first, as in `FnInfo::sig`.
    pub fn op_sig(&mut self, op: Op, ty: Ty) -> FnSig {
        let this = self.intern(TyKind::Ref(op.receiver() == ReceiverKind::RefMut, ty));
        let (params, ret) = match op {
            Op::Clone => (vec![this], ty),
            Op::Eq => (vec![this, this], Ty::BOOL),
            Op::Ord => (vec![this, this], self.ordering()),
            Op::Hash => (vec![this], Ty::U64),
            Op::Display => (vec![this], Ty::STRING),
            Op::Drop => (vec![this], Ty::UNIT),
        };
        FnSig { params, ret }
    }

    /// `Ordering`, an enum with the variants `Less`, `Equal` and
    /// `Greater`. It is made on first use, and a type of the program can
    /// have the same name.
    pub fn ordering(&mut self) -> Ty {
        if let Some(ty) = self.ordering {
            return ty;
        }
        let variant = |(name, sym): (&str, Symbol)| VariantDef {
            name: name.to_string(),
            sym,
            span: Span::default(),
            fields: vec![],
        };
        let variants = [
            ("Less", Symbol::LESS),
            ("Equal", Symbol::EQUAL),
            ("Greater", Symbol::GREATER),
        ];
        let ty = self.add_adt(AdtDef {
            name: "Ordering".to_string(),
            span: Span::default(),
            home: None,
            kind: AdtKind::Enum(variants.into_iter().map(variant).collect()),
            builtin: None,
            generic: None,
        });
        self.ordering = Some(ty);
        ty
    }

    /// The built-in `Ordering`, if something in the program made it.
    pub fn known_ordering(&self) -> Option<Ty> {
        self.ordering
    }

    /// True if `ty` is the built-in `Ordering`.
    pub fn is_ordering(&self, ty: Ty) -> bool {
        self.ordering == Some(ty)
    }

    pub(crate) fn is_ordering_def(&self, def: &AdtDef) -> bool {
        let ordering = self.ordering.and_then(|ty| self.adt_of(ty));
        ordering.is_some_and(|(_, d)| std::ptr::eq(d, def))
    }

    /// True if the parameter `p` stands for `Self` in a trait.
    pub fn is_self_param(&self, p: ParamId) -> bool {
        self.traits.iter().any(|t| t.self_param == p)
    }
}
