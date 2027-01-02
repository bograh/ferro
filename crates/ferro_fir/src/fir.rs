use std::collections::HashMap;

use ferro_diag::Span;
pub use ferro_sema::{
    AdtDef, ChanEnd, ChanMethod, EnumFn, FloatTy, FmtPiece, IntTy, MutexFn, ParamId, ProcessFn,
    RcFn, StringMethod, TimeFn, TraitId, Ty, TyCtx, TyKind, VecFn, VecMethod,
};
pub use ferro_sema::{Bound, Op};
pub use ferro_syntax::ast::PackageId;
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
    /// The n-th field of a tuple or struct (in declaration order), or the
    /// n-th capture of an environment.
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
    /// Builds a value of type `ty` (a tuple, a struct or an environment)
    /// from its fields, in
    /// declaration order.
    Aggregate(Ty, Vec<Operand>),
    /// Builds variant `variant` of the enum `ty` from the variant's fields,
    /// in declaration order.
    Variant(Ty, u32, Vec<Operand>),
    /// `&place` (`false`) or `&mut place` (`true`).
    Ref(bool, Place),
    /// The function at the place, a `fn(..)` or `mut fn(..)`, borrowed as
    /// a `&fn(..)` (`false`) or `&mut fn(..)` (`true`). A `mut fn` is only
    /// ever borrowed as a `&mut fn`.
    FnRef(bool, Place),
    /// A function of the program as a value of type `ty`, an owned or a
    /// borrowed function: `func` and `args` are as in `Callee::Fn`.
    FnValue {
        func: usize,
        args: Vec<Ty>,
        ty: Ty,
    },
    /// A closure as a value of type `ty`: `func` is the function with its
    /// body, and `args` its type arguments. `env` is what it captured, an
    /// `Env`: a reference to it for a borrowed function, and the
    /// environment itself, which moves to the heap, for an owned one. It is
    /// the first argument of `func`, by reference. A closure that captures
    /// nothing is a `FnValue`.
    Closure {
        func: usize,
        args: Vec<Ty>,
        env: Operand,
        ty: Ty,
    },
    /// The operand, a `Box[C]`, `Rc[C]`, `&C` or `&mut C`, as this type: the
    /// same with a `dyn T` for `C`. That is the same pointer, with the table
    /// that says what a `C` does for `T`.
    Dyn(Operand, Ty),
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

impl Rvalue {
    /// The function of the program or the closure that becomes a value, and
    /// its type arguments. It is asked for like one that is called.
    pub fn function(&self) -> Option<(usize, &[Ty])> {
        match self {
            Rvalue::FnValue { func, args, .. } | Rvalue::Closure { func, args, .. } => {
                Some((*func, args))
            }
            Rvalue::Use(_)
            | Rvalue::Binary(..)
            | Rvalue::Unary(..)
            | Rvalue::Cast(..)
            | Rvalue::Aggregate(..)
            | Rvalue::Variant(..)
            | Rvalue::Ref(..)
            | Rvalue::FnRef(..)
            | Rvalue::Dyn(..)
            | Rvalue::Discriminant(_)
            | Rvalue::Clone(_)
            | Rvalue::BoxNew(_)
            | Rvalue::BoxInner(_)
            | Rvalue::Str(_)
            | Rvalue::Vec(..) => None,
        }
    }

    /// `function`, to change it.
    pub fn function_mut(&mut self) -> Option<(&mut usize, &mut Vec<Ty>)> {
        match self {
            Rvalue::FnValue { func, args, .. } | Rvalue::Closure { func, args, .. } => {
                Some((func, args))
            }
            Rvalue::Use(_)
            | Rvalue::Binary(..)
            | Rvalue::Unary(..)
            | Rvalue::Cast(..)
            | Rvalue::Aggregate(..)
            | Rvalue::Variant(..)
            | Rvalue::Ref(..)
            | Rvalue::FnRef(..)
            | Rvalue::Dyn(..)
            | Rvalue::Discriminant(_)
            | Rvalue::Clone(_)
            | Rvalue::BoxNew(_)
            | Rvalue::BoxInner(_)
            | Rvalue::Str(_)
            | Rvalue::Vec(..) => None,
        }
    }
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

/// What a panic says after `panic at file:line:col: `.
#[derive(Clone, Debug)]
pub enum PanicMessage {
    /// What `Print` with these pieces and the arguments of the call would
    /// print. Every operation of the program that this runs is done before
    /// anything is printed.
    Format(Vec<FmtPiece>),
    /// `assertion failed: ` and the condition as written: the arguments of
    /// the call of `assert`, with their parentheses, are at this span. The
    /// backend has the text of the program.
    Assert(Span),
}

#[derive(Clone, Debug)]
pub enum Callee {
    /// Index into `FirModule::fns`, and the type arguments, in the order
    /// of `FirFn::generics`.
    ///
    /// For a method of a trait this is the function in the trait, with the
    /// type that is `Self`. `mono::specialize` puts in the one of the impl.
    Fn(usize, Vec<Ty>),
    /// The method with this number of a trait, on a value whose type isn't
    /// known: the first argument is a `&dyn T` or `&mut dyn T`, and its
    /// table has the function. `mono::specialize` makes this of a `Fn` with
    /// a `dyn` type as `Self`.
    Dyn(TraitId, usize),
    /// The function value at the place, owned or borrowed. The place is
    /// read after the arguments, and only read: calling a function doesn't
    /// use it up.
    Value(Place),
    /// `Hash.hash(&x)`: an operation on values of this type, which are
    /// passed as references (see `TyCtx::op_sig`). After
    /// `mono::specialize`, only those that the program doesn't define are
    /// left.
    Op(Op, Ty),
    Print {
        pieces: Vec<FmtPiece>,
        newline: bool,
        stderr: bool,
    },
    /// `format("..", args)`: the `String` that `Print` with these pieces
    /// would print.
    Format { pieces: Vec<FmtPiece> },
    /// `panic(..)`, a failed `assert` or `assert_eq`, or `unwrap()` without
    /// a value. Never returns. The arguments are borrowed.
    Panic { message: PanicMessage },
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
    /// A method of `Vec` with a function. The first argument is the
    /// receiver, a `&Vec[T]`, `&mut Vec[T]` or `Vec[T]` as the method takes
    /// it; the second is the function, borrowed. It takes elements as `T`s
    /// or `&T`s: its type says which.
    VecFn(VecFn),
    /// A function of `Rc`. `new` and `try_unwrap` take their argument by
    /// value; `ptr_eq` and `count` take `&Rc[T]`s.
    Rc(RcFn),
    /// `chan[T](capacity)`: a new channel, as a `(Sender[T], Receiver[T])`.
    /// The argument is the capacity, an `int`; a negative one panics at
    /// the call's location.
    ChanNew,
    /// `tx.send(v)` or `rx.recv()`. The first argument is the handle, a
    /// `&Sender[T]` or `&Receiver[T]`; `send` takes the value after it.
    /// Both may wait. The span is that of the handle in the source, which
    /// the deadlock report shows with the call: `rx.recv()`.
    Chan(ChanMethod, Span),
    /// `select`: the first half of the arguments are `&Receiver[T]`s, the
    /// second half a `&mut Option[T]` for each, which holds `None`. Waits
    /// until one of the receivers has a value or is closed, picking one at
    /// random if several are, or, with a `default`, not at all. The result
    /// is the index of the receiver, whose `Option[T]` gets what `recv()`
    /// would have given, or -1 for the `default`.
    Select { default: bool },
    /// An operation on a mutex. `m.lock(f)` is a `Lock`, the call of `f`
    /// with the reference that it gives, and an `Unlock`. The span is that
    /// of the mutex in the source, for the deadlock report: `m.lock(..)`.
    Mutex(MutexOp, Span),
    /// `read_line()`: the next line of standard input as an
    /// `Option[String]`, without its line ending; `None` at the end of the
    /// input.
    ReadLine,
    /// `read_file(path)`: the contents of the file at the `&String`
    /// argument, as a `Result[String, String]` whose error is a message.
    ReadFile,
    /// `go`: starts a goroutine that calls the function with the
    /// arguments, which all move into it. The destination is the
    /// `Task[T]`, where `T` is what the function returns.
    Go(GoFn),
    /// `t.join()`: waits for the goroutine of the `Task[T]` argument, which
    /// is moved, and gives its `T`.
    TaskJoin,
    /// A function of `std.time`, with its arguments.
    Time(TimeFn),
    /// A function of `std.process`. `exit` never returns.
    Process(ProcessFn),
}

/// What `Callee::Mutex` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutexOp {
    /// `Mutex.new(v: T) -> Mutex[T]`.
    New,
    /// `Mutex.into_inner(m: Mutex[T]) -> T`.
    IntoInner,
    /// `(m: &Mutex[T]) -> &mut T`: waits for the mutex and holds it. Panics
    /// if the running goroutine holds it already.
    Lock,
    /// `(m: &Mutex[T])`: lets go of the mutex, which the running goroutine
    /// holds.
    Unlock,
}

impl MutexOp {
    pub fn name(self) -> &'static str {
        match self {
            MutexOp::New => "new",
            MutexOp::IntoInner => "into_inner",
            MutexOp::Lock => "lock",
            MutexOp::Unlock => "unlock",
        }
    }
}

/// What a goroutine calls.
#[derive(Clone, Debug)]
pub enum GoFn {
    /// A function of the program, as in `Callee::Fn`.
    Fn(usize, Vec<Ty>),
    /// The function value that is the first argument, an owned `fn(..)` or
    /// `mut fn(..)`. It is called with the other arguments, and dropped.
    Value,
}

impl Callee {
    /// The function of the program that is called and its type arguments,
    /// or `None` for a built-in one and for a function value.
    pub fn function(&self) -> Option<(usize, &[Ty])> {
        match self {
            Callee::Fn(i, type_args) | Callee::Go(GoFn::Fn(i, type_args)) => Some((*i, type_args)),
            Callee::Go(GoFn::Value) | Callee::TaskJoin | Callee::Time(_) | Callee::Process(_) => {
                None
            }
            Callee::Dyn(..)
            | Callee::Value(_)
            | Callee::Op(..)
            | Callee::Print { .. }
            | Callee::Format { .. }
            | Callee::Panic { .. }
            | Callee::MemSwap
            | Callee::MemReplace
            | Callee::MemTake
            | Callee::String(_)
            | Callee::Vec(_)
            | Callee::VecFn(_)
            | Callee::Rc(_)
            | Callee::ChanNew
            | Callee::Chan(..)
            | Callee::Mutex(..)
            | Callee::Select { .. }
            | Callee::ReadLine
            | Callee::ReadFile => None,
        }
    }

    /// The types written in the callee, to change them.
    pub fn types_mut(&mut self) -> &mut [Ty] {
        match self {
            Callee::Fn(_, type_args) | Callee::Go(GoFn::Fn(_, type_args)) => type_args,
            Callee::Op(_, ty) => std::slice::from_mut(ty),
            Callee::Go(GoFn::Value) | Callee::TaskJoin | Callee::Time(_) | Callee::Process(_) => {
                &mut []
            }
            Callee::Dyn(..)
            | Callee::Value(_)
            | Callee::Print { .. }
            | Callee::Format { .. }
            | Callee::Panic { .. }
            | Callee::MemSwap
            | Callee::MemReplace
            | Callee::MemTake
            | Callee::String(_)
            | Callee::Vec(_)
            | Callee::VecFn(_)
            | Callee::Rc(_)
            | Callee::ChanNew
            | Callee::Chan(..)
            | Callee::Mutex(..)
            | Callee::Select { .. }
            | Callee::ReadLine
            | Callee::ReadFile => &mut [],
        }
    }
}

impl Callee {
    /// Whether the call needs the scheduler of the runtime: it starts a
    /// goroutine, or may wait for one.
    pub fn needs_scheduler(&self) -> bool {
        match self {
            Callee::Go(_)
            | Callee::TaskJoin
            | Callee::Time(_)
            | Callee::ChanNew
            | Callee::Chan(..)
            | Callee::Mutex(..)
            | Callee::Select { .. } => true,
            Callee::Fn(..)
            | Callee::Process(_)
            | Callee::Dyn(..)
            | Callee::Value(_)
            | Callee::Op(..)
            | Callee::Print { .. }
            | Callee::Format { .. }
            | Callee::Panic { .. }
            | Callee::MemSwap
            | Callee::MemReplace
            | Callee::MemTake
            | Callee::String(_)
            | Callee::Vec(_)
            | Callee::VecFn(_)
            | Callee::Rc(_)
            | Callee::ReadLine
            | Callee::ReadFile => false,
        }
    }
}

/// Whether a value of type `ty` needs the scheduler of the runtime: a task
/// or a mutex.
pub fn needs_scheduler(tcx: &TyCtx, ty: Ty) -> bool {
    matches!(tcx.kind(ty), TyKind::Task(_) | TyKind::Mutex(_))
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
    /// The name for humans: `area`, `Rect.area` for a method, or
    /// `area.closure` for a closure in `area`.
    pub name: String,
    /// A name for the function that is unique in the program and a valid C
    /// identifier: `f_area` for a free function, `f1_area` for one in
    /// another package than the root, `m0_area` for a method of the first
    /// user-defined type, `i0_area` for one of the first impl of a trait,
    /// `c0_area` for the first closure, `g0_first` for the first instance of
    /// a generic function.
    pub symbol: String,
    /// The package it is in, for errors about it.
    pub package: PackageId,
    /// Where it is declared: its name, or the `fn` of a closure. A stack
    /// overflow in it is reported there.
    pub span: Span,
    /// Which method of which trait this is, if it is declared in one. Calls
    /// name it, but it only runs, as an instance, for impls that don't have
    /// a version of their own. Without a default it never runs, and its
    /// body is a lone `Unreachable`.
    pub trait_method: Option<(TraitId, usize)>,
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

    /// Whether this is the body of a closure that is called through its
    /// value: its first parameter is a reference to the environment, which
    /// a caller doesn't know the type of.
    pub fn takes_env(&self, tcx: &TyCtx) -> bool {
        let first = self.locals[1..=self.param_count].first();
        let env = first.and_then(|l| tcx.pointee(l.ty));
        env.is_some_and(|(ty, _)| matches!(tcx.kind(ty), TyKind::Env(_)))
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
        (TyKind::Tuple(elems) | TyKind::Env(elems), Proj::Field(i)) => {
            elems.get(i as usize).copied()
        }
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

/// The field types of a tuple, a struct or an environment, in declaration
/// order.
pub fn field_tys(tcx: &TyCtx, ty: Ty) -> Option<Vec<Ty>> {
    match tcx.kind(ty) {
        TyKind::Tuple(elems) | TyKind::Env(elems) => Some(elems.clone()),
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
    /// Index of `main` in `fns`. `None` if the program has none, which can
    /// be checked but not compiled.
    pub main: Option<usize>,
    /// The functions that are tests. If there are any, the executable runs
    /// one of them instead of `main`.
    pub tests: Vec<usize>,
    /// Every type the program uses; `Ty` ids in the FIR index into it.
    pub tcx: TyCtx,
    /// Every operation on a type that the C generator needs code for,
    /// filled in by `mono::specialize`: what the functions do themselves,
    /// and what that does in turn (cloning a `Vec[P]` clones a `P`).
    ///
    /// `Some`: the program defines it, with this function in `fns`.
    /// `None`: the compiler's version. For `Drop`, the compiler's version
    /// of the parts comes after the program's.
    pub ops: HashMap<(Op, Ty), Option<usize>>,
    /// The functions in `fns` that a type has for the methods of a trait,
    /// for every type that becomes a `dyn` type of it somewhere. Filled in
    /// by `mono::specialize`.
    pub dyn_fns: HashMap<(TraitId, Ty), Vec<usize>>,
    /// What the methods of a trait take after `self`, and return, for every
    /// trait with a `dyn` type. Filled in by `mono::specialize`.
    pub dyn_sigs: HashMap<TraitId, Vec<DynSig>>,
}

/// The signature of a method that is called through a table.
#[derive(Clone, Debug)]
pub struct DynSig {
    /// The type of `self`: a `&dyn T` or `&mut dyn T`.
    pub mutable: bool,
    /// The parameters after `self`.
    pub params: Vec<Ty>,
    pub ret: Ty,
}

impl FirModule {
    /// The function of the program that defines `op` for `ty`, if one
    /// does. Everything that generates code for an operation asks this.
    pub fn user_op(&self, op: Op, ty: Ty) -> Option<&FirFn> {
        let f = self.ops.get(&(op, ty)).copied().flatten()?;
        Some(&self.fns[f])
    }

    /// Whether any function has type parameters.
    pub fn has_generics(&self) -> bool {
        self.fns.iter().any(|f| !f.generics.is_empty())
    }

    /// Whether the program uses the scheduler of the runtime: it has a
    /// channel, another type that needs it, or a call that needs it (see
    /// `needs_scheduler` and `Callee::needs_scheduler`). Only such a
    /// program is built with the scheduler, runs `main` as a goroutine and
    /// checks its stack.
    /// Whether the program calls `std.process.args()`.
    pub fn uses_args(&self) -> bool {
        let terms = self.fns.iter().flat_map(|f| &f.blocks).map(|bb| &bb.term);
        terms.into_iter().any(|t| {
            matches!(
                t,
                Terminator::Call {
                    callee: Callee::Process(ProcessFn::Args),
                    ..
                }
            )
        })
    }

    pub fn uses_scheduler(&self) -> bool {
        if self.tcx.has_chan() {
            return true;
        }
        let types = self.tcx.all().filter(|&ty| !self.tcx.has_param(ty));
        if types.into_iter().any(|ty| needs_scheduler(&self.tcx, ty)) {
            return true;
        }
        let terms = self.fns.iter().flat_map(|f| &f.blocks).map(|bb| &bb.term);
        terms.into_iter().any(|t| match t {
            Terminator::Call { callee, .. } => callee.needs_scheduler(),
            Terminator::Goto(_)
            | Terminator::Branch { .. }
            | Terminator::Return
            | Terminator::Unreachable => false,
        })
    }
}
