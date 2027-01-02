use std::collections::HashMap;

use ferro_diag::Span;
use ferro_syntax::Symbol;
use ferro_syntax::ast::{ExprId, ExprKind, FnDecl, Item, Module, PatId, PatKind, ReceiverKind};

use crate::{BuiltinEnum, FmtPiece, ImplId, Op, ParamId, TraitId, Ty, TyCtx};

/// Index into `Tables::locals`. Unique across the whole module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);

/// Index into `Tables::fns`. Independent of item order: later stages must
/// go through `FnInfo::source` to find a function's declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FnId(pub u32);

/// Where a function is declared in the AST.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FnSource {
    /// A top-level `fn`; the index is into `Module::items`.
    Item(usize),
    /// Function `index` of the `impl` block at `Module::items[item]`.
    Method { item: usize, index: usize },
    /// Function `index` of the trait at `Module::items[item]`.
    Trait { item: usize, index: usize },
}

/// The part of a trait, or of an impl of one, that a function is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraitItem {
    /// Method `n` of the trait, as declared there. Calls name this one; see
    /// `TraitMethod::func`.
    Decl(TraitId, usize),
    /// It belongs to an impl of a trait.
    Impl(ImplId),
}

impl FnSource {
    /// The index in `Module::items` of the item that holds the declaration.
    pub fn item(self) -> usize {
        match self {
            FnSource::Item(item) | FnSource::Method { item, .. } | FnSource::Trait { item, .. } => {
                item
            }
        }
    }

    pub fn decl(self, m: &Module) -> &FnDecl {
        match self {
            FnSource::Item(i) => match &m.items[i] {
                Item::Fn(f) => f,
                _ => panic!("item {i} is not a function"),
            },
            FnSource::Method { item, index } => match &m.items[item] {
                Item::Impl(imp) => &imp.fns[index],
                _ => panic!("item {item} is not an impl block"),
            },
            FnSource::Trait { item, index } => match &m.items[item] {
                Item::Trait(t) => &t.fns[index],
                _ => panic!("item {item} is not a trait"),
            },
        }
    }
}

/// A built-in function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Print,
    Println,
    Eprintln,
    /// `format("..", args) -> String`: what `print` would print.
    Format,
    /// `panic("..", args)` ends the program with what `print` would print
    /// as the message. Without arguments, the literal is the message as it
    /// is, braces and all.
    Panic,
    /// `assert(cond)`: panics with the condition as written if it's false.
    Assert,
    /// `assert_eq(a, b)`: panics with both values if `a == b` is false.
    AssertEq,
    /// `read_line() -> Option[String]`: the next line of standard input,
    /// without its line ending, or `None` at the end of the input.
    ReadLine,
    /// `read_file(path: &String) -> Result[String, String]`: the whole
    /// file, or an error message.
    ReadFile,
    /// `chan[T](capacity) -> (Sender[T], Receiver[T])`: a new channel.
    /// Panics if `capacity` is negative.
    Chan,
}

impl Builtin {
    pub fn args(self) -> ArgUse {
        match self {
            Builtin::Print
            | Builtin::Println
            | Builtin::Eprintln
            | Builtin::Format
            | Builtin::Panic
            | Builtin::AssertEq => ArgUse::Borrowed,
            Builtin::ReadLine => ArgUse::None,
            Builtin::ReadFile | Builtin::Assert | Builtin::Chan => ArgUse::Params,
        }
    }
}

/// How a call takes the arguments in its parentheses. Every ownership
/// check goes by this, so a new kind of call can't be left out of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgUse {
    /// There are none. Any that are written are reported already
    /// (E0203).
    None,
    /// Moved or copied in. The call keeps the value or returns it, so it
    /// can't be a reference.
    Owned,
    /// Borrowed where they are, without a `&`.
    Borrowed,
    /// As the parameter types say: references are borrows that last until
    /// the call returns, and other values are moved or copied in.
    Params,
}

impl ArgUse {
    /// Whether an argument may be written `&x` or `&mut x` (E0310).
    pub fn allows_refs(self) -> bool {
        match self {
            ArgUse::Borrowed | ArgUse::Params => true,
            ArgUse::None | ArgUse::Owned => false,
        }
    }
}

/// What a `Name` expression refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Res {
    Local(LocalId),
    Fn(FnId),
    Builtin(Builtin),
}

/// What a `callee(args)` expression calls (see `Tables::call_res`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallRes {
    /// `V(args)`: builds variant `n` of the enum type.
    Variant(Ty, u32),
    Fn(FnId),
    Builtin(Builtin),
    /// A name that can't be called, which is reported already.
    Unresolved,
    /// Any other expression: calls the function that is its value. The
    /// callee has the type `Ty::ERROR` if it can't be called, which is
    /// reported already.
    Expr(ExprId),
}

impl CallRes {
    pub fn args(self) -> ArgUse {
        match self {
            CallRes::Fn(_) | CallRes::Expr(_) => ArgUse::Params,
            CallRes::Builtin(b) => b.args(),
            CallRes::Variant(..) | CallRes::Unresolved => ArgUse::Owned,
        }
    }

    /// The callee, if it is an operand of the call: one that is read,
    /// after the arguments, rather than a name for what is called.
    pub fn operand(self) -> Option<ExprId> {
        match self {
            CallRes::Expr(callee) => Some(callee),
            CallRes::Variant(..) | CallRes::Fn(_) | CallRes::Builtin(_) | CallRes::Unresolved => {
                None
            }
        }
    }
}

/// What a `receiver.name(args)` expression does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodRes {
    /// `x.as_T()`: a primitive conversion to the given type.
    Cast(Ty),
    /// `x.m(args)`: a method with a receiver. The receiver is passed first.
    /// For a method of a trait, this is the function in the trait, and its
    /// type argument is the type that is `Self`.
    Method(FnId),
    /// `Type.f(args)`: an associated function (no receiver). Also
    /// `Trait.f(args)`, where a receiver is one of `args`.
    Assoc(FnId),
    /// `x.eq(&y)`: the method of a built-in trait, on a receiver that is a
    /// value of this type.
    Op(Op, Ty),
    /// `Eq.eq(&x, &y)`: the same, with the receiver as the first argument.
    OpFn(Op, Ty),
    /// `x.clone()` on a type without its own `clone` method: a copy of
    /// the receiver, which is borrowed (through any references). A box is
    /// cloned with its contents; the clone of an `Rc` is another handle to
    /// the same contents.
    Clone,
    /// `Box.new(x)`: moves `x` into a new box.
    BoxNew,
    /// `Box.into_inner(b)`: moves the contents out of box `b` and frees
    /// the box.
    BoxInner,
    /// `Rc.new(x)`, `Rc.count(&r)` and the other functions of `Rc`.
    Rc(RcFn),
    /// `tx.send(v)` or `rx.recv()`. The receiver is borrowed (through any
    /// references and boxes).
    Chan(ChanMethod),
    /// `Mutex.new(v)`, `Mutex.into_inner(m)` or `m.lock(f)`.
    Mutex(MutexFn),
    /// `std.mem.swap(a, b)`: exchanges the values behind two `&mut T`.
    MemSwap,
    /// `std.mem.replace(dest, v)`: stores `v` behind the `&mut T` `dest`
    /// and returns the value that was there.
    MemReplace,
    /// `std.mem.take(dest)`: returns the value behind the `&mut T` `dest`
    /// and leaves `T`'s empty value there (see `TyCtx::has_empty_value`).
    MemTake,
    /// `std.mem.drop(x)`: moves `x` in and drops it.
    MemDrop,
    /// `t.join()`: waits for the goroutine of the `Task` receiver, which is
    /// moved, to end, and gives its result.
    TaskJoin,
    /// A function of `std.time`.
    Time(TimeFn),
    /// A function of `std.process`.
    Process(ProcessFn),
    /// `String.new()`: an empty string.
    StringNew,
    /// A method of `String`. The receiver is borrowed (through any
    /// references and boxes) as the method says.
    String(StringMethod),
    /// `Vec.new()`: an empty vector.
    VecNew,
    /// A method of `Vec`. The receiver is borrowed (through any
    /// references and boxes) as the method says.
    Vec(VecMethod),
    /// `o.is_some()`, `o.is_none()`, `r.is_ok()` or `r.is_err()`: whether
    /// the receiver, borrowed through any references and boxes, holds the
    /// variant with this index.
    IsVariant(u32),
    /// `x.unwrap()` on an `Option` or `Result`: moves the value out of the
    /// `Some` or `Ok` receiver, and panics on `None` or `Err`.
    Unwrap,
    /// `x.unwrap_or(default)`: the value in the `Some` or `Ok` receiver, or
    /// else `default`. Both are moved in; the one not returned is dropped.
    UnwrapOr,
    /// `r.ok()` or `r.err()`: `Some` of what variant `n` of the `Result`
    /// receiver (which is moved) holds, or else `None`, dropping what the
    /// other variant holds.
    VariantToOption(u32),
    /// `o.map(f)` and the other methods of `Option` and `Result` that call
    /// a function at most once. The receiver is moved.
    EnumFn(EnumFn),
    /// `v.map(f)` and the other methods of `Vec` that call a function.
    VecFn(VecFn),
    /// `h.cb(args)`: calls the function in the field with this index of the
    /// struct `h`, found through any references and boxes. `h` isn't an
    /// argument: the function is read, where it is, after the arguments.
    Field {
        index: u32,
        /// Whether it is a `mut fn`, which needs `h.cb` unshared.
        mutable: bool,
    },
}

impl MethodRes {
    /// How the call takes what is written before the `.`, or `None` if
    /// that isn't a value but the name of a type or `std.mem`.
    pub fn receiver(self, t: &Tables) -> Option<ReceiverKind> {
        match self {
            MethodRes::Method(id) => t.fn_info(id).receiver,
            MethodRes::Op(op, _) => Some(op.receiver()),
            MethodRes::String(m) => Some(m.receiver()),
            MethodRes::Vec(m) => Some(m.receiver()),
            MethodRes::Clone
            | MethodRes::IsVariant(_)
            | MethodRes::Chan(_)
            | MethodRes::Mutex(MutexFn::Lock) => Some(ReceiverKind::Ref),
            // Its field is only borrowed.
            MethodRes::Field { mutable: false, .. } => Some(ReceiverKind::Ref),
            MethodRes::Field { mutable: true, .. } => Some(ReceiverKind::RefMut),
            MethodRes::Cast(_)
            | MethodRes::TaskJoin
            | MethodRes::Unwrap
            | MethodRes::UnwrapOr
            | MethodRes::VariantToOption(_)
            | MethodRes::EnumFn(_) => Some(ReceiverKind::Value),
            MethodRes::VecFn(m) => Some(m.receiver()),
            MethodRes::Assoc(_)
            | MethodRes::OpFn(..)
            | MethodRes::BoxNew
            | MethodRes::BoxInner
            | MethodRes::Rc(_)
            | MethodRes::Mutex(MutexFn::New | MutexFn::IntoInner)
            | MethodRes::MemSwap
            | MethodRes::MemReplace
            | MethodRes::MemTake
            | MethodRes::MemDrop
            | MethodRes::Time(_)
            | MethodRes::Process(_)
            | MethodRes::StringNew
            | MethodRes::VecNew => None,
        }
    }

    pub fn args(self) -> ArgUse {
        match self {
            MethodRes::Method(_)
            | MethodRes::Assoc(_)
            | MethodRes::Op(..)
            | MethodRes::OpFn(..)
            | MethodRes::MemSwap
            | MethodRes::MemReplace
            | MethodRes::MemTake
            | MethodRes::Time(_)
            | MethodRes::Process(_)
            | MethodRes::String(_)
            | MethodRes::Vec(_)
            | MethodRes::EnumFn(_)
            | MethodRes::VecFn(_)
            | MethodRes::Chan(_)
            | MethodRes::Mutex(MutexFn::Lock)
            | MethodRes::Field { .. } => ArgUse::Params,
            MethodRes::BoxNew
            | MethodRes::BoxInner
            | MethodRes::UnwrapOr
            | MethodRes::MemDrop
            | MethodRes::Mutex(MutexFn::New | MutexFn::IntoInner) => ArgUse::Owned,
            MethodRes::Rc(f) => f.args(),
            MethodRes::Cast(_)
            | MethodRes::Clone
            | MethodRes::TaskJoin
            | MethodRes::StringNew
            | MethodRes::VecNew
            | MethodRes::IsVariant(_)
            | MethodRes::Unwrap
            | MethodRes::VariantToOption(_) => ArgUse::None,
        }
    }
}

/// The functions of `Mutex[T]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutexFn {
    /// `Mutex.new(v: T) -> Mutex[T]`: a new mutex that holds `v`.
    New,
    /// `Mutex.into_inner(m: Mutex[T]) -> T`: takes the value out.
    IntoInner,
    /// `m.lock(f: &mut fn(&mut T) -> R) -> R`: waits for the mutex, calls
    /// `f` with its value, and lets go. The receiver is borrowed (through
    /// any references, boxes and `Rc`s). Locking a mutex that the same
    /// goroutine holds panics.
    Lock,
}

impl MutexFn {
    pub fn name(self) -> &'static str {
        match self {
            MutexFn::New => "new",
            MutexFn::IntoInner => "into_inner",
            MutexFn::Lock => "lock",
        }
    }
}

/// The methods of `Sender[T]` and `Receiver[T]`. Both borrow the handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChanMethod {
    /// `tx.send(v: T) -> Result[(), T]`: waits for room and moves `v` into
    /// the channel, or gives it back in an `Err` if every receiver is gone.
    Send,
    /// `rx.recv() -> Option[T]`: waits for a value, or `None` once every
    /// sender is gone and the channel is empty.
    Recv,
}

impl ChanMethod {
    pub fn name(self) -> &'static str {
        match self {
            ChanMethod::Send => "send",
            ChanMethod::Recv => "recv",
        }
    }

    /// The method `name` of a handle of the end `end`.
    pub fn named(end: crate::ChanEnd, name: &str) -> Option<ChanMethod> {
        match (end, name) {
            (crate::ChanEnd::Sender, "send") => Some(ChanMethod::Send),
            (crate::ChanEnd::Receiver, "recv") => Some(ChanMethod::Recv),
            _ => None,
        }
    }

    /// How the source shows the call, for the deadlock report: `send(..)`.
    pub fn shown(self) -> &'static str {
        match self {
            ChanMethod::Send => "send(..)",
            ChanMethod::Recv => "recv()",
        }
    }
}

/// The methods of `Option` and `Result` that take a function, which they
/// call at most once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnumFn {
    /// `map(f: fn(T) -> U)`: the same with what `f` makes of the value in a
    /// `Some` or `Ok`.
    Map,
    /// `map_err(f: fn(E) -> F)`: the same with what `f` makes of the error.
    MapErr,
    /// `and_then(f: fn(T) -> Option[U])`, or `fn(T) -> Result[U, E]`: what
    /// `f` returns for the value in a `Some` or `Ok`.
    AndThen,
    /// `unwrap_or_else(f: fn() -> T)`, or `fn(E) -> T` for a `Result`: the
    /// value, or else what `f` returns.
    UnwrapOrElse,
}

impl EnumFn {
    pub fn of(which: BuiltinEnum) -> &'static [EnumFn] {
        match which {
            BuiltinEnum::Option => &[EnumFn::Map, EnumFn::AndThen, EnumFn::UnwrapOrElse],
            BuiltinEnum::Result => &[
                EnumFn::Map,
                EnumFn::MapErr,
                EnumFn::AndThen,
                EnumFn::UnwrapOrElse,
            ],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            EnumFn::Map => "map",
            EnumFn::MapErr => "map_err",
            EnumFn::AndThen => "and_then",
            EnumFn::UnwrapOrElse => "unwrap_or_else",
        }
    }

    /// The method `name` of the enum `which`.
    pub fn named(which: BuiltinEnum, name: &str) -> Option<EnumFn> {
        let mut all = EnumFn::of(which).iter().copied();
        all.find(|m| m.name() == name)
    }

    /// The variant of `which` for which the function is called.
    pub fn called_on(self, which: BuiltinEnum) -> u32 {
        match self {
            EnumFn::Map | EnumFn::AndThen => which.success(),
            EnumFn::MapErr | EnumFn::UnwrapOrElse => which.failure(),
        }
    }
}

/// The methods of `Vec[T]` that take a function. It gets an element `x`: as
/// a `T` if that is Copy, and as a `&T` otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VecFn {
    /// `map(f: fn(x) -> U) -> Vec[U]`: what `f` makes of each element.
    Map,
    /// `filter(f: fn(x) -> bool) -> Vec[T]`: takes the vector, and returns
    /// it with the elements for which `f` is true.
    Filter,
    /// `retain(f: fn(x) -> bool)`: drops the elements for which `f` isn't
    /// true.
    Retain,
    /// `sort_by(before: fn(x, x) -> bool)`: sorts the elements. Those for
    /// which `before` is false both ways stay in order.
    SortBy,
}

impl VecFn {
    pub const ALL: [VecFn; 4] = [VecFn::Map, VecFn::Filter, VecFn::Retain, VecFn::SortBy];

    pub fn name(self) -> &'static str {
        match self {
            VecFn::Map => "map",
            VecFn::Filter => "filter",
            VecFn::Retain => "retain",
            VecFn::SortBy => "sort_by",
        }
    }

    pub fn named(name: &str) -> Option<VecFn> {
        VecFn::ALL.into_iter().find(|m| m.name() == name)
    }

    pub fn receiver(self) -> ReceiverKind {
        match self {
            VecFn::Map => ReceiverKind::Ref,
            VecFn::Filter => ReceiverKind::Value,
            VecFn::Retain | VecFn::SortBy => ReceiverKind::RefMut,
        }
    }

    /// The number of elements that the function takes.
    pub fn arity(self) -> usize {
        match self {
            VecFn::Map | VecFn::Filter | VecFn::Retain => 1,
            VecFn::SortBy => 2,
        }
    }
}

/// The functions of `std.time`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeFn {
    /// `sleep_ms(n: int)`: waits `n` milliseconds while other goroutines
    /// run.
    SleepMs,
    /// `now_ms() -> int`: milliseconds on a clock that never goes back.
    NowMs,
    /// `after_ms(n: int) -> Receiver[()]`: a channel that gets one `()`
    /// after `n` milliseconds.
    AfterMs,
}

impl TimeFn {
    pub const ALL: [TimeFn; 3] = [TimeFn::SleepMs, TimeFn::NowMs, TimeFn::AfterMs];

    pub fn name(self) -> &'static str {
        match self {
            TimeFn::SleepMs => "sleep_ms",
            TimeFn::NowMs => "now_ms",
            TimeFn::AfterMs => "after_ms",
        }
    }

    pub fn named(name: &str) -> Option<TimeFn> {
        TimeFn::ALL.into_iter().find(|f| f.name() == name)
    }

    /// The parameters, and the result. The `Receiver[()]` of `after_ms`
    /// is made by sema when it checks a call.
    pub fn sig(self, tcx: &crate::TyCtx) -> (&'static [crate::Ty], crate::Ty) {
        match self {
            TimeFn::SleepMs => (&[crate::Ty::I64], crate::Ty::UNIT),
            TimeFn::NowMs => (&[], crate::Ty::I64),
            TimeFn::AfterMs => {
                let rx = crate::TyKind::Chan(crate::ChanEnd::Receiver, crate::Ty::UNIT);
                let rx = tcx.lookup(&rx).unwrap_or(crate::Ty::ERROR);
                (&[crate::Ty::I64], rx)
            }
        }
    }
}

/// The functions of `std.process`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessFn {
    /// `exit(code: int) -> !`: ends the program with status `code`, which
    /// must be in 0..=255. Flushes standard output; drops nothing.
    Exit,
    /// `args() -> Vec[String]`: the program's arguments, without its name.
    Args,
}

impl ProcessFn {
    pub const ALL: [ProcessFn; 2] = [ProcessFn::Exit, ProcessFn::Args];

    pub fn name(self) -> &'static str {
        match self {
            ProcessFn::Exit => "exit",
            ProcessFn::Args => "args",
        }
    }

    pub fn named(name: &str) -> Option<ProcessFn> {
        ProcessFn::ALL.into_iter().find(|f| f.name() == name)
    }

    /// The parameters, and the result. The `Vec[String]` of `args` is made
    /// by sema when it checks a call.
    pub fn sig(self, tcx: &crate::TyCtx) -> (&'static [crate::Ty], crate::Ty) {
        match self {
            ProcessFn::Exit => (&[crate::Ty::I64], crate::Ty::NEVER),
            ProcessFn::Args => {
                let v = crate::TyKind::Vec(crate::Ty::STRING);
                (&[], tcx.lookup(&v).unwrap_or(crate::Ty::ERROR))
            }
        }
    }
}

/// The functions of `Rc`. They are called on the name of the type, so
/// they never hide a method of the contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RcFn {
    /// `Rc.new(x: T) -> Rc[T]`: moves `x` into a new `Rc`.
    New,
    /// `Rc.try_unwrap(r: Rc[T]) -> Result[T, Rc[T]]`: the contents if `r`
    /// is the only handle, or else `r` itself.
    TryUnwrap,
    /// `Rc.ptr_eq(a: &Rc[T], b: &Rc[T]) -> bool`: whether both are handles
    /// to the same value.
    PtrEq,
    /// `Rc.count(r: &Rc[T]) -> int`: the number of handles.
    Count,
}

impl RcFn {
    pub const ALL: [RcFn; 4] = [RcFn::New, RcFn::TryUnwrap, RcFn::PtrEq, RcFn::Count];

    pub fn name(self) -> &'static str {
        match self {
            RcFn::New => "new",
            RcFn::TryUnwrap => "try_unwrap",
            RcFn::PtrEq => "ptr_eq",
            RcFn::Count => "count",
        }
    }

    pub fn named(name: &str) -> Option<RcFn> {
        RcFn::ALL.into_iter().find(|f| f.name() == name)
    }

    pub fn arity(self) -> usize {
        match self {
            RcFn::New | RcFn::TryUnwrap | RcFn::Count => 1,
            RcFn::PtrEq => 2,
        }
    }

    pub fn args(self) -> ArgUse {
        match self {
            RcFn::New | RcFn::TryUnwrap => ArgUse::Owned,
            RcFn::PtrEq | RcFn::Count => ArgUse::Params,
        }
    }
}

/// The methods of `String`, which the runtime implements. Each borrows
/// its receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringMethod {
    /// `len() -> int`: the length in bytes.
    Len,
    /// `is_empty() -> bool`
    IsEmpty,
    /// `push(c: char)`: appends `c`, UTF-8 encoded.
    Push,
    /// `push_str(s: &String)`: appends a copy of `s`.
    PushStr,
    /// `trim() -> String`: a copy without leading and trailing whitespace.
    Trim,
    /// `to_upper() -> String`: a copy with ASCII letters in upper case.
    ToUpper,
    /// `to_lower() -> String`: a copy with ASCII letters in lower case.
    ToLower,
    /// `parse_int() -> Result[int, String]`
    ParseInt,
    /// `parse_float() -> Result[f64, String]`
    ParseFloat,
    /// `chars() -> Vec[char]`: the characters, in order.
    Chars,
    /// `split_whitespace() -> Vec[String]`: the words between runs of
    /// whitespace, without empty ones.
    SplitWhitespace,
    /// `substring(lo: int, hi: int) -> String`: a copy of bytes `lo..hi`.
    /// Panics unless `0 <= lo <= hi <= len` and both are char boundaries.
    Substring,
    /// `find(pat: &String) -> Option[int]`: the byte position of the
    /// first `pat`.
    Find,
    /// `find_from(pat: &String, from: int) -> Option[int]`: the same,
    /// starting at byte `from`, which must be a char boundary.
    FindFrom,
    /// `find_whitespace_from(from: int) -> Option[int]`: the byte position
    /// of the first whitespace char at or after `from`, as `trim` sees it.
    FindWhitespaceFrom,
    /// `is_char_boundary(i: int) -> bool`: whether byte `i` starts a char,
    /// or is the length.
    IsCharBoundary,
}

impl StringMethod {
    pub const ALL: [StringMethod; 16] = [
        StringMethod::Len,
        StringMethod::IsEmpty,
        StringMethod::Push,
        StringMethod::PushStr,
        StringMethod::Trim,
        StringMethod::ToUpper,
        StringMethod::ToLower,
        StringMethod::ParseInt,
        StringMethod::ParseFloat,
        StringMethod::Chars,
        StringMethod::SplitWhitespace,
        StringMethod::Substring,
        StringMethod::Find,
        StringMethod::FindFrom,
        StringMethod::FindWhitespaceFrom,
        StringMethod::IsCharBoundary,
    ];

    pub fn name(self) -> &'static str {
        match self {
            StringMethod::Len => "len",
            StringMethod::IsEmpty => "is_empty",
            StringMethod::Push => "push",
            StringMethod::PushStr => "push_str",
            StringMethod::Trim => "trim",
            StringMethod::ToUpper => "to_upper",
            StringMethod::ToLower => "to_lower",
            StringMethod::ParseInt => "parse_int",
            StringMethod::ParseFloat => "parse_float",
            StringMethod::Chars => "chars",
            StringMethod::SplitWhitespace => "split_whitespace",
            StringMethod::Substring => "substring",
            StringMethod::Find => "find",
            StringMethod::FindFrom => "find_from",
            StringMethod::FindWhitespaceFrom => "find_whitespace_from",
            StringMethod::IsCharBoundary => "is_char_boundary",
        }
    }

    pub fn named(name: &str) -> Option<StringMethod> {
        StringMethod::ALL.into_iter().find(|m| m.name() == name)
    }

    /// `&mut self` for the methods that change the string, `&self` for
    /// the others.
    pub fn receiver(self) -> ReceiverKind {
        match self {
            StringMethod::Push | StringMethod::PushStr => ReceiverKind::RefMut,
            StringMethod::Len
            | StringMethod::IsEmpty
            | StringMethod::Trim
            | StringMethod::ToUpper
            | StringMethod::ToLower
            | StringMethod::ParseInt
            | StringMethod::ParseFloat
            | StringMethod::Chars
            | StringMethod::SplitWhitespace
            | StringMethod::Substring
            | StringMethod::Find
            | StringMethod::FindFrom
            | StringMethod::FindWhitespaceFrom
            | StringMethod::IsCharBoundary => ReceiverKind::Ref,
        }
    }
}

/// The methods of `Vec[T]`. Each borrows its receiver. An index out of
/// range panics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VecMethod {
    /// `len() -> int`
    Len,
    /// `is_empty() -> bool`
    IsEmpty,
    /// `push(x: T)`: moves `x` in at the end.
    Push,
    /// `pop() -> Option[T]`: moves the last element out, if there is one.
    Pop,
    /// `insert(i: int, x: T)`: moves `x` in at index `i`, shifting the
    /// elements from `i` on one place up. `i` may be the length.
    Insert,
    /// `remove(i: int) -> T`: moves the element at `i` out, shifting the
    /// ones after it down.
    Remove,
    /// `swap(i: int, j: int)`: exchanges two elements.
    Swap,
    /// `clear()`: drops every element.
    Clear,
    /// `contains(x: &T) -> bool`: whether an element is `==` to `x`. Only
    /// for element types that have `==`.
    Contains,
    /// Reverses the order of the elements in place. Not a method a program
    /// can call: a `for` loop that consumes a vector reverses it, then pops
    /// each element.
    Reverse,
}

impl VecMethod {
    pub const ALL: [VecMethod; 9] = [
        VecMethod::Len,
        VecMethod::IsEmpty,
        VecMethod::Push,
        VecMethod::Pop,
        VecMethod::Insert,
        VecMethod::Remove,
        VecMethod::Swap,
        VecMethod::Clear,
        VecMethod::Contains,
    ];

    pub fn name(self) -> &'static str {
        match self {
            VecMethod::Len => "len",
            VecMethod::IsEmpty => "is_empty",
            VecMethod::Push => "push",
            VecMethod::Pop => "pop",
            VecMethod::Insert => "insert",
            VecMethod::Remove => "remove",
            VecMethod::Swap => "swap",
            VecMethod::Clear => "clear",
            VecMethod::Contains => "contains",
            VecMethod::Reverse => "reverse",
        }
    }

    pub fn named(name: &str) -> Option<VecMethod> {
        VecMethod::ALL.into_iter().find(|m| m.name() == name)
    }

    /// `&self` for the methods that only look at the vector, `&mut self`
    /// for the others.
    pub fn receiver(self) -> ReceiverKind {
        match self {
            VecMethod::Len | VecMethod::IsEmpty | VecMethod::Contains => ReceiverKind::Ref,
            VecMethod::Push
            | VecMethod::Pop
            | VecMethod::Insert
            | VecMethod::Remove
            | VecMethod::Swap
            | VecMethod::Clear
            | VecMethod::Reverse => ReceiverKind::RefMut,
        }
    }
}

/// An argument whose reference type is converted to the parameter's:
/// `&mut T` to `&T`, and through boxes, `&Box[T]` to `&T` and
/// `&mut Box[T]` to `&mut T` or `&T`. An `Rc` is looked through like a
/// box, but only to a `&T`. The argument is passed as a
/// reborrow of the place it points to, with `boxes` more dereferences:
/// `&*r`, `&**l` for `l: &Box[T]`. A reference to a function becomes a
/// borrowed function in the same way: `&f` a `&fn(..)`. If `to` is a
/// `&dyn T` and the place has another type, that is converted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coercion {
    /// How many boxes and `Rc`s to look through after the reference.
    pub boxes: u32,
    /// The parameter type: `&T`, `&mut T`, `&fn(..)` or `&mut fn(..)`.
    pub to: Ty,
}

/// What the type checker finds out about a closure.
#[derive(Clone, Debug)]
pub struct ClosureInfo {
    /// One for each parameter. A `_` has one too, which nothing uses.
    pub params: Vec<LocalId>,
    pub ret: Ty,
    /// Whether the body changes something it reaches from a capture, or
    /// may change it: then the closure is a `mut fn` or `&mut fn`.
    pub mutable: bool,
    pub mode: ClosureMode,
    /// In the order of their first use in the body. What a closure inside
    /// this one captures from outside of both is captured by both.
    pub captures: Vec<Capture>,
    /// A variable declared at a smaller depth (see `LocalInfo::depth`) is
    /// a capture; the others are the closure's own.
    pub depth: u32,
}

/// How a closure holds its captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosureMode {
    /// It borrows them: it is passed straight to a call that takes a
    /// `&fn(..)` or `&mut fn(..)`, and gone when the call returns.
    Borrow,
    /// It owns them, so it can be stored and returned.
    Own,
    /// Like `Borrow`, but it is passed to a method that calls it at most
    /// once, so its body may move captures out: it takes those.
    Once,
    /// It follows `go`: it owns its captures, like `Own`, and runs exactly
    /// once, so its body may move them out, like `Once`.
    Go,
}

/// A variable outside of a closure that its body uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capture {
    pub local: LocalId,
    pub by: CaptureBy,
    /// The first use; for `RefMut`, the first change.
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureBy {
    /// The value is copied in: it is Copy and only read, or it is a
    /// reference or a borrowed function.
    Copy,
    /// The closure holds a `&` to the variable. Not in `Own` mode, as
    /// `RefMut`.
    Ref,
    /// The closure holds a `&mut` to the variable.
    RefMut,
    /// The variable is moved in, or copied if it is Copy; the body changes
    /// the closure's own. Only in `Own` mode.
    Move,
}

#[derive(Clone, Debug)]
pub struct LocalInfo {
    pub name: Symbol,
    pub ty: Ty,
    pub mutable: bool,
    pub span: Span,
    /// The number of closures around the declaration.
    pub depth: u32,
}

#[derive(Clone, Debug)]
pub struct FnSig {
    pub params: Vec<Ty>,
    pub ret: Ty,
}

#[derive(Clone, Debug)]
pub struct FnInfo {
    pub name: Symbol,
    /// Parameter types include the receiver, first.
    pub sig: FnSig,
    /// One local per parameter, in order (the receiver, `self`, first).
    pub params: Vec<LocalId>,
    /// The type of the `impl` block for methods and associated functions.
    /// In a trait, the type parameter that stands for `Self`.
    pub owner: Option<Ty>,
    pub trait_item: Option<TraitItem>,
    /// The type parameters: those of the `impl` block, then the
    /// function's own.
    pub generics: Vec<ParamId>,
    pub receiver: Option<ReceiverKind>,
    pub source: FnSource,
    pub span: Span,
}

/// What a `for` loop iterates over, when it isn't a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForKind {
    /// A reference to a vector: the loop variable borrows each element.
    VecRef,
    /// A vector, which the loop consumes: each element is moved out.
    Vec,
    /// A `Receiver`, which the loop consumes.
    Recv,
    /// A reference to a `Receiver`.
    RecvRef,
}

impl ForKind {
    /// Whether the loop takes its target by value.
    pub fn consumes(self) -> bool {
        matches!(self, ForKind::Vec | ForKind::Recv)
    }
}

#[derive(Debug, Default)]
pub struct Tables {
    pub tcx: TyCtx,
    pub fns: Vec<FnInfo>,
    pub locals: Vec<LocalInfo>,
    /// Type of every expression, indexed by `ExprId`.
    pub expr_ty: Vec<Ty>,
    /// Resolution of every `Name` expression, and of `f[int]` where `f` is
    /// a function.
    pub res: HashMap<ExprId, Res>,
    /// Resolution of every `MethodCall` expression.
    pub method: HashMap<ExprId, MethodRes>,
    /// Enum values built by an expression: `E.V(args)` (a `MethodCall`),
    /// `E.V` (a `Field`), or the unqualified `V(args)` (a `Call`) and `V` (a
    /// `Name`). Maps the expression to the enum type and variant index.
    pub variant: HashMap<ExprId, (Ty, u32)>,
    /// Type of every pattern, indexed by `PatId`.
    pub pat_ty: Vec<Ty>,
    /// The variant matched by each variant pattern (including a bare name
    /// that resolved to a unit variant).
    pub pat_variant: HashMap<PatId, u32>,
    /// The local introduced by each binding pattern.
    pub pat_local: HashMap<PatId, LocalId>,
    /// Call arguments that are passed as a different reference type, by
    /// the argument expression.
    pub coercions: HashMap<ExprId, Coercion>,
    /// The expressions whose value, a `Box[C]` or `Rc[C]`, becomes a
    /// `Box[dyn T]` or `Rc[dyn T]`, with that type. `expr_ty` is the type
    /// before: that is what is moved. See `value_ty`.
    pub dyn_values: HashMap<ExprId, Ty>,
    /// Parsed format string of each `print`/`println`/`eprintln`/`format`/
    /// `panic` call, keyed by the call.
    pub fmt: HashMap<ExprId, Vec<FmtPiece>>,
    /// The type arguments of each call of a generic function or method,
    /// in the order of `FnInfo::generics`, by the `Call` or `MethodCall`.
    /// For a generic function used as a value, by its key in `fn_values`.
    pub type_args: HashMap<ExprId, Vec<Ty>>,
    /// Functions and methods used as values: `double`, `id[int]` or
    /// `Shape.area`, by the whole expression. Its type is a `Fn`, or a
    /// `FnRef` where one is expected.
    pub fn_values: HashMap<ExprId, FnId>,
    /// What is known about each closure, by the literal.
    pub closures: HashMap<ExprId, ClosureInfo>,
    /// What each `for` loop that isn't over a range iterates over, by its
    /// target expression.
    pub for_targets: HashMap<ExprId, ForKind>,
    /// The `go` expressions and the calls that end a block whose value is
    /// `()` but give something else, as in `for c in conns { go serve(c) }`
    /// or `while n > 0 { v.pop() }`. Each is a statement: its value is
    /// dropped and the block gives `()`.
    pub stmt_tails: std::collections::HashSet<ExprId>,
    pub main_fn: Option<FnId>,
    /// The tests, for `ferro test`: see `find_tests`.
    pub tests: Vec<FnId>,
}

impl Tables {
    pub fn ty(&self, e: ExprId) -> Ty {
        self.expr_ty[e.0 as usize]
    }

    /// The type of the value that `e` gives to the code around it: `ty`,
    /// or the `dyn` type that it becomes.
    pub fn value_ty(&self, e: ExprId) -> Ty {
        self.dyn_values
            .get(&e)
            .copied()
            .unwrap_or_else(|| self.ty(e))
    }

    pub fn pat_ty(&self, p: PatId) -> Ty {
        self.pat_ty[p.0 as usize]
    }

    pub fn local(&self, id: LocalId) -> &LocalInfo {
        &self.locals[id.0 as usize]
    }

    pub fn fn_info(&self, id: FnId) -> &FnInfo {
        &self.fns[id.0 as usize]
    }

    /// What `Self` is in the method call `call`, if it calls a method of a
    /// trait of the program.
    pub fn trait_self_ty(&self, call: ExprId) -> Option<Ty> {
        let MethodRes::Method(id) = self.method.get(&call)? else {
            return None;
        };
        match self.fn_info(*id).trait_item? {
            TraitItem::Decl(..) => self.type_args.get(&call)?.first().copied(),
            TraitItem::Impl(_) => None,
        }
    }

    /// What the `Call` expression `call`, whose callee is `callee`, calls.
    pub fn call_res(&self, m: &Module, call: ExprId, callee: ExprId) -> CallRes {
        if let Some(&(ty, vi)) = self.variant.get(&call) {
            return CallRes::Variant(ty, vi);
        }
        match self.res.get(&callee) {
            // Also for `f[int]`, a function with type arguments.
            Some(&Res::Fn(id)) => CallRes::Fn(id),
            Some(&Res::Builtin(b)) => CallRes::Builtin(b),
            Some(Res::Local(_)) => CallRes::Expr(callee),
            None => match m.expr(callee).kind {
                ExprKind::Name(_) => CallRes::Unresolved,
                _ => CallRes::Expr(callee),
            },
        }
    }

    /// The first binding in `pat` that takes a value that isn't Copy by
    /// value. Matching such a pattern moves the whole scrutinee; bindings
    /// made through a reference are references, which are Copy.
    pub fn moving_binding(&self, m: &Module, pat: PatId) -> Option<PatId> {
        self.binding_where(m, pat, &|ty| !self.tcx.is_copy(ty))
    }

    /// The first binding in `pat` that is a `&mut` reference or a
    /// `&mut fn`.
    pub fn mut_ref_binding(&self, m: &Module, pat: PatId) -> Option<PatId> {
        self.binding_where(m, pat, &|ty| self.tcx.borrow_mutability(ty) == Some(true))
    }

    /// The first binding in `pat` whose type satisfies `pred`.
    fn binding_where(&self, m: &Module, pat: PatId, pred: &dyn Fn(Ty) -> bool) -> Option<PatId> {
        match &m.pat(pat).kind {
            PatKind::Binding(..) => {
                let local = self.pat_local.get(&pat)?;
                pred(self.local(*local).ty).then_some(pat)
            }
            PatKind::Tuple(subs) | PatKind::Or(subs) => {
                subs.iter().find_map(|&s| self.binding_where(m, s, pred))
            }
            PatKind::Variant { args, .. } => args
                .iter()
                .flatten()
                .find_map(|&s| self.binding_where(m, s, pred)),
            PatKind::Struct { fields, .. } => fields
                .iter()
                .find_map(|f| self.binding_where(m, f.pat, pred)),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => None,
        }
    }
}
