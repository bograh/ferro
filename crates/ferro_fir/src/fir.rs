use ferro_diag::Span;
pub use ferro_sema::Bound;
pub use ferro_sema::{
    AdtDef, FloatTy, FmtPiece, IntTy, ParamId, RcFn, StringMethod, Ty, TyCtx, TyKind, VecMethod,
};
pub use ferro_syntax::ast::{BinOp, UnOp};

/// A local slot. `Local(0)` is the return value; `Local(1..=param_count)`
/// are the parameters; the rest are `let` bindings and temporaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Local(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);

/// One step from a value to a part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proj {
    /// The n-th field of a tuple or struct (in declaration order).
    Field(u32),
    /// The value a reference points to, or the contents of a box or an
    /// `Rc`.
    Deref,
    /// Field `field` of variant `variant` of an enum. Only valid when the
    /// enum holds that variant.
    VariantField { variant: u32, field: u32 },
    /// The element of a vector at the index held by the `int` local. The
    /// index is checked when the place is used: out of range, the program
    /// panics, at the location of the statement that uses it.
    Index(Local),
}

/// A memory location: a local, followed by projections into it
/// (`_3.1.0` is field 0 of field 1 of `_3`, `_3[_4]` an element of the
/// vector `_3`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub local: Local,
    pub proj: Vec<Proj>,
}

impl Place {
    pub fn local(local: Local) -> Place {
        Place {
            local,
            proj: vec![],
        }
    }

    /// The locals that hold the indices of the place's `Index`
    /// projections, which using the place reads.
    pub fn index_locals(&self) -> impl Iterator<Item = Local> + '_ {
        self.proj.iter().filter_map(|p| match p {
            Proj::Index(l) => Some(*l),
            _ => None,
        })
    }

    /// This place followed by one more projection.
    pub fn project(&self, p: Proj) -> Place {
        let mut proj = self.proj.clone();
        proj.push(p);
        Place {
            local: self.local,
            proj,
        }
    }
}

/// A constant value. Its type is carried by the enclosing `Operand::Const`.
#[derive(Clone, Debug, PartialEq)]
pub enum Const {
    /// Any integer type; the value is always within the type's range.
    Int(i128),
    Float(f64),
    Bool(bool),
    Char(char),
    Unit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    /// Reads the place, leaving it usable. For a value that isn't Copy
    /// this is a bitwise read that doesn't take ownership (printing, and
    /// pattern bindings before the arm consumes the scrutinee).
    Copy(Place),
    /// Reads the place and takes ownership of the value: the place is
    /// uninitialized afterwards. Always of a whole local (no projections).
    Move(Place),
    Const(Const, Ty),
}

impl Operand {
    pub fn unit() -> Operand {
        Operand::Const(Const::Unit, Ty::UNIT)
    }

    pub fn bool(b: bool) -> Operand {
        Operand::Const(Const::Bool(b), Ty::BOOL)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rvalue {
    Use(Operand),
    /// Never `And`/`Or`: those are lowered to branches. Both operands have
    /// the same type, except that a shift amount may be any integer type.
    /// Operands that aren't Copy (`String`s, with `==`, `!=` and `+`, and
    /// values of a type parameter, with comparisons) are places that are
    /// read without being moved. In an instance of a generic function,
    /// operands of any type can be such places.
    Binary(BinOp, Operand, Operand),
    Unary(UnOp, Operand),
    /// A primitive conversion (`x.as_T()`) to the given type.
    Cast(Operand, Ty),
    /// Builds a value of type `ty` (a tuple or struct) from its fields, in
    /// declaration order.
    Aggregate(Ty, Vec<Operand>),
    /// Builds variant `variant` of the enum `ty` from the variant's fields,
    /// in declaration order.
    Variant(Ty, u32, Vec<Operand>),
    /// `&place` (`false`) or `&mut place` (`true`).
    Ref(bool, Place),
    /// The index of the variant an enum place holds, as a `u32`.
    Discriminant(Place),
    /// A copy of the value at the place, made by `.clone()`. The place is
    /// only read. Boxes are copied with their contents; the copy of an
    /// `Rc` is another handle to the same contents.
    Clone(Place),
    /// `Box.new(x)`: allocates a box and moves the operand into it.
    BoxNew(Operand),
    /// `Box.into_inner(b)`: the contents of the box operand. The box's
    /// memory is freed; the contents are moved out, not dropped.
    BoxInner(Operand),
    /// A new `String` holding this text: a string literal, or `""` for
    /// `String.new()`.
    Str(String),
    /// A new vector of type `ty` (a `Vec[T]`) holding the operands, in
    /// order: a `vec[...]` literal, or `Vec.new()` with none.
    Vec(Ty, Vec<Operand>),
}

#[derive(Clone, Debug)]
pub struct Statement {
    pub kind: StatementKind,
    /// Source location, used for overflow and division panics.
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StatementKind {
    Assign(Place, Rvalue),
    /// The value of a whole local is used up by a pattern whose bindings
    /// took it apart (a moving `match` arm, `if let`, `while let` or
    /// `let`). It counts as a move; it generates no code.
    Consume(Place),
    /// Drops the value at `place`: frees every box it owns. Lowering emits
    /// one for every local that needs dropping at every exit from its
    /// scope; drop elaboration (in `ferro_borrowck`) then removes those
    /// of locals that can't hold a value there, and gives a `flag` to
    /// those that may or may not: the drop runs only if the `bool` local
    /// `flag` is true.
    Drop {
        place: Place,
        flag: Option<Local>,
    },
}

#[derive(Clone, Debug)]
pub enum Callee {
    /// Index into `FirModule::fns`, and the type arguments, in the order
    /// of `FirFn::generics`.
    Fn(usize, Vec<Ty>),
    Print {
        pieces: Vec<FmtPiece>,
        newline: bool,
        stderr: bool,
    },
    Panic {
        message: String,
    },
    /// `std.mem.swap(a, b)`: exchanges the values behind the two `&mut T`
    /// arguments. Nothing is dropped.
    MemSwap,
    /// `std.mem.replace(dest, v)`: the result is the value behind the
    /// `&mut T` argument `dest`, which is then overwritten with `v`
    /// without being dropped.
    MemReplace,
    /// `std.mem.take(dest)`: the result is the value behind the `&mut T`
    /// argument `dest`, which is then overwritten with the empty value of
    /// `T` (see `TyCtx::has_empty_value`) without being dropped.
    MemTake,
    /// A method of `String`, run by the runtime. The first argument is the
    /// receiver, a `&String` or `&mut String` as the method takes it; the
    /// method's arguments follow.
    String(StringMethod),
    /// A method of `Vec`. The first argument is the receiver, a `&Vec[T]`
    /// or `&mut Vec[T]` as the method takes it; the method's arguments
    /// follow. A bad index panics at the call's location.
    Vec(VecMethod),
    /// A function of `Rc`. `new` and `try_unwrap` take their argument by
    /// value; `ptr_eq` and `count` take `&Rc[T]`s.
    Rc(RcFn),
    /// `read_line()`: the next line of standard input as an
    /// `Option[String]`, without its line ending; `None` at the end of the
    /// input.
    ReadLine,
    /// `read_file(path)`: the contents of the file at the `&String`
    /// argument, as a `Result[String, String]` whose error is a message.
    ReadFile,
}

impl Callee {
    /// The function of the program that is called and its type arguments,
    /// or `None` for a built-in one.
    pub fn function(&self) -> Option<(usize, &[Ty])> {
        match self {
            Callee::Fn(i, type_args) => Some((*i, type_args)),
            Callee::Print { .. }
            | Callee::Panic { .. }
            | Callee::MemSwap
            | Callee::MemReplace
            | Callee::MemTake
            | Callee::String(_)
            | Callee::Vec(_)
            | Callee::Rc(_)
            | Callee::ReadLine
            | Callee::ReadFile => None,
        }
    }

    /// `function`, to change it.
    pub fn function_mut(&mut self) -> Option<(&mut usize, &mut Vec<Ty>)> {
        match self {
            Callee::Fn(i, type_args) => Some((i, type_args)),
            Callee::Print { .. }
            | Callee::Panic { .. }
            | Callee::MemSwap
            | Callee::MemReplace
            | Callee::MemTake
            | Callee::String(_)
            | Callee::Vec(_)
            | Callee::Rc(_)
            | Callee::ReadLine
            | Callee::ReadFile => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Terminator {
    Goto(BlockId),
    Branch {
        cond: Operand,
        then_bb: BlockId,
        else_bb: BlockId,
    },
    /// `target` is `None` for calls that never return (`panic`).
    Call {
        callee: Callee,
        args: Vec<Operand>,
        dest: Place,
        target: Option<BlockId>,
        span: Span,
    },
    Return,
    Unreachable,
}

impl Terminator {
    /// The blocks control may go to next.
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Terminator::Goto(t) => vec![*t],
            Terminator::Branch {
                then_bb, else_bb, ..
            } => vec![*then_bb, *else_bb],
            Terminator::Call { target, .. } => target.iter().copied().collect(),
            Terminator::Return | Terminator::Unreachable => vec![],
        }
    }
}

#[derive(Clone, Debug)]
pub struct BasicBlock {
    pub stmts: Vec<Statement>,
    pub term: Terminator,
}

#[derive(Clone, Debug)]
pub struct LocalDecl {
    pub ty: Ty,
    /// Source name for user variables; `None` for temporaries.
    pub name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FirFn {
    /// The name for humans: `area`, or `Rect.area` for a method.
    pub name: String,
    /// A name for the function that is unique in the program and a valid C
    /// identifier: `f_area` for a free function, `m0_area` for a method of
    /// the first user-defined type, `g0_first` for the first instance of a
    /// generic function.
    pub symbol: String,
    /// The type parameters that the types below may mention. None are
    /// left after `mono::specialize`.
    pub generics: Vec<ParamId>,
    /// The type arguments of an instance of a generic function, made by
    /// `mono::specialize`.
    pub type_args: Vec<Ty>,
    pub param_count: usize,
    pub ret_ty: Ty,
    pub locals: Vec<LocalDecl>,
    pub blocks: Vec<BasicBlock>,
}

impl FirFn {
    pub fn local_ty(&self, l: Local) -> Ty {
        self.locals[l.0 as usize].ty
    }

    /// The type of `place`. Panics if a projection doesn't fit its type
    /// (`validate` reports that as an error instead).
    pub fn place_ty(&self, tcx: &TyCtx, place: &Place) -> Ty {
        place.proj.iter().fold(self.local_ty(place.local), |ty, p| {
            project_ty(tcx, ty, *p).expect("invalid projection")
        })
    }

    /// The name with the type arguments of an instance: `first[String]`.
    pub fn full_name(&self, tcx: &TyCtx) -> String {
        if self.type_args.is_empty() {
            return self.name.clone();
        }
        let args: Vec<String> = self.type_args.iter().map(|t| tcx.display(*t)).collect();
        format!("{}[{}]", self.name, args.join(", "))
    }

    pub fn operand_ty(&self, tcx: &TyCtx, op: &Operand) -> Ty {
        match op {
            Operand::Copy(p) | Operand::Move(p) => self.place_ty(tcx, p),
            Operand::Const(_, ty) => *ty,
        }
    }
}

/// The type reached by applying `p` to a value of type `ty`, if valid.
pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
    match (tcx.kind(ty), p) {
        // `*panic("..")`: there is never a value to take a part of.
        (TyKind::Never, _) => Some(ty),
        (TyKind::Tuple(elems), Proj::Field(i)) => elems.get(i as usize).copied(),
        (TyKind::Adt(id), Proj::Field(i)) => tcx.adt(*id).fields().get(i as usize).map(|f| f.ty),
        (TyKind::Ref(_, inner) | TyKind::Box(inner) | TyKind::Rc(inner), Proj::Deref) => {
            Some(*inner)
        }
        (TyKind::Vec(elem), Proj::Index(_)) => Some(*elem),
        (TyKind::Adt(id), Proj::VariantField { variant, field }) => {
            let v = tcx.adt(*id).variants().get(variant as usize)?;
            v.fields.get(field as usize).map(|f| f.ty)
        }
        _ => None,
    }
}

/// The field types of a tuple or struct, in declaration order.
pub fn field_tys(tcx: &TyCtx, ty: Ty) -> Option<Vec<Ty>> {
    match tcx.kind(ty) {
        TyKind::Tuple(elems) => Some(elems.clone()),
        TyKind::Adt(id) if !tcx.adt(*id).is_enum() => {
            Some(tcx.adt(*id).fields().iter().map(|f| f.ty).collect())
        }
        _ => None,
    }
}

/// The field types of variant `variant` of the enum `ty`, if it has one.
pub fn variant_field_tys(tcx: &TyCtx, ty: Ty, variant: u32) -> Option<Vec<Ty>> {
    let TyKind::Adt(id) = tcx.kind(ty) else {
        return None;
    };
    let v = tcx.adt(*id).variants().get(variant as usize)?;
    Some(v.fields.iter().map(|f| f.ty).collect())
}

#[derive(Clone, Debug)]
pub struct FirModule {
    /// Indexed by `FnId`, until `mono::specialize` replaces the generic
    /// functions by their instances.
    pub fns: Vec<FirFn>,
    /// Index of `main` in `fns`.
    pub main: usize,
    /// Every type the program uses; `Ty` ids in the FIR index into it.
    pub tcx: TyCtx,
}

impl FirModule {
    /// Whether any function has type parameters.
    pub fn has_generics(&self) -> bool {
        self.fns.iter().any(|f| !f.generics.is_empty())
    }
}
