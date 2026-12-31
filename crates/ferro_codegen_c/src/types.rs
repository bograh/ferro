//! C representations of Ferro types: type names, type definitions for
//! compound types, and the generated functions for them: `{:?}`
//! printers, `.clone()`, drop glue, and allocating and unboxing boxes
//! and `Rc`s.
//!
//! A `Box[T]` is a `T *` to memory from `ferro_alloc`. An `Rc[T]` is a
//! `T *` too, with the number of handles before the `T` (see
//! `ferro_rc_alloc`). A `Vec[T]` is a
//! struct of its own, `{ T *ptr; size_t len; size_t cap; }`, with
//! generated functions for its methods. Every compound type gets a
//! forward `typedef` first, so a type can hold a box or a vector of
//! itself. A `String` is the runtime's `ferro_string`, and the runtime
//! clones, drops and prints it.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write;

use ferro_fir::*;
use ferro_sema::{BuiltinEnum, FnTy};

use crate::dyn_::{self, contents, dyn_type};
use crate::ops::{self, OpFns, eq_expr};

/// The C type that represents `ty`.
pub(crate) fn c_type(m: &FirModule, ty: Ty) -> String {
    match m.tcx.kind(ty) {
        TyKind::Int(it) => int_c_type(*it).to_string(),
        TyKind::Float(FloatTy::F32) => "float".to_string(),
        TyKind::Float(FloatTy::F64) => "double".to_string(),
        TyKind::Bool => "bool".to_string(),
        TyKind::Char => "uint32_t".to_string(),
        TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit".to_string(),
        TyKind::Tuple(_) => format!("ferro_tup{}", type_num(ty)),
        TyKind::Env(_) => format!("ferro_env{}", type_num(ty)),
        // `Option[i64]` is `ferro_adt3_Option`: the id tells instances apart.
        TyKind::Adt(id) => {
            format!("ferro_adt{}_{}", id.0, m.tcx.adt(*id).name)
        }
        TyKind::Param(_) => unreachable!("a type parameter in C"),
        TyKind::Ref(_, inner) | TyKind::Box(inner) | TyKind::Rc(inner) => {
            match m.tcx.dyn_of(*inner) {
                Some(_) => dyn_type(*inner),
                None => format!("{} *", c_type(m, *inner)),
            }
        }
        TyKind::Dyn(_) => unreachable!("a `dyn` value without a pointer to it"),
        TyKind::Task(_) => "ferro_task *".to_string(),
        // The runtime's mutex, with the value right after it.
        TyKind::Mutex(_) => "ferro_mutex *".to_string(),
        TyKind::String => "ferro_string".to_string(),
        TyKind::Vec(_) => format!("ferro_vec{}", type_num(ty)),
        TyKind::Fn { .. } => format!("ferro_fn{}", type_num(one_fn_ty(m, ty))),
        TyKind::FnRef { .. } => format!("ferro_fnref{}", type_num(one_fn_ty(m, ty))),
        TyKind::Chan(..) => "ferro_chan *".to_string(),
    }
}

/// `fn(A) -> B` and `mut fn(A) -> B` are one type in C, so that the first
/// can be used as the second as it is, and so are the borrowed ones. This
/// is the one of the two that names it; any other type is itself.
fn one_fn_ty(m: &FirModule, ty: Ty) -> Ty {
    let other = match m.tcx.kind(ty) {
        TyKind::Fn { mutable, sig } => TyKind::Fn {
            mutable: !mutable,
            sig: sig.clone(),
        },
        TyKind::FnRef { mutable, sig } => TyKind::FnRef {
            mutable: !mutable,
            sig: sig.clone(),
        },
        _ => return ty,
    };
    m.tcx.lookup(&other).map_or(ty, |other| other.min(ty))
}

/// The number of the type `ty` in C names. The parameters of `Option` and
/// `Result` come first in the type table but never reach C, so they don't
/// count.
pub(crate) fn type_num(ty: Ty) -> u32 {
    ty.0 - Ty::BUILTIN_PARAMS
}

/// The types that C code can use: all but those that mention a type
/// parameter, which exist only inside generic code, and those with a part
/// that wasn't known while the program was checked.
pub(crate) fn c_types(m: &FirModule) -> impl Iterator<Item = Ty> {
    let types = m.tcx.all();
    types.filter(|&ty| !m.tcx.has_param(ty) && !m.tcx.has_error(ty))
}

/// A C identifier for a type with generated functions: its C type name
/// for a compound type, `ferro_box<id>` for a box, `ferro_rc<id>` for an
/// `Rc`.
fn type_ident(m: &FirModule, ty: Ty) -> String {
    match m.tcx.kind(ty) {
        TyKind::Box(_) => format!("ferro_box{}", type_num(ty)),
        TyKind::Rc(_) => format!("ferro_rc{}", type_num(ty)),
        TyKind::Task(_) => format!("ferro_task{}", type_num(ty)),
        TyKind::Mutex(_) => format!("ferro_mutex{}", type_num(ty)),
        TyKind::Chan(..) => format!("ferro_chan{}", type_num(ty)),
        _ => c_type(m, ty),
    }
}

pub(crate) fn int_c_type(it: IntTy) -> &'static str {
    match it {
        IntTy::I8 => "int8_t",
        IntTy::I16 => "int16_t",
        IntTy::I32 => "int32_t",
        IntTy::I64 => "int64_t",
        IntTy::U8 => "uint8_t",
        IntTy::U16 => "uint16_t",
        IntTy::U32 => "uint32_t",
        IntTy::U64 => "uint64_t",
    }
}

/// The C member name of field `i` of a value of type `ty`. Struct fields
/// keep their names (prefixed, so a field called `int` is valid C).
pub(crate) fn field_name(m: &FirModule, ty: Ty, i: u32) -> String {
    match m.tcx.kind(ty) {
        TyKind::Adt(id) => format!("f_{}", m.tcx.adt(*id).fields()[i as usize].name),
        _ => format!("f{i}"),
    }
}

/// The C member path of field `i` of variant `v` of the enum `ty`,
/// relative to the enum value: `u.v1.f_w`.
pub(crate) fn variant_field_name(m: &FirModule, ty: Ty, v: u32, i: u32) -> String {
    let TyKind::Adt(id) = m.tcx.kind(ty) else {
        unreachable!("variant field of a non-enum");
    };
    let variant = &m.tcx.adt(*id).variants()[v as usize];
    format!("u.v{v}.f_{}", variant.fields[i as usize].name)
}

fn enum_def(m: &FirModule, ty: Ty) -> Option<&AdtDef> {
    match m.tcx.kind(ty) {
        TyKind::Adt(id) if m.tcx.adt(*id).is_enum() => Some(m.tcx.adt(*id)),
        _ => None,
    }
}

/// The compound types (those needing a C definition) that `ty` contains
/// directly, i.e. that must be defined before it.
fn components(m: &FirModule, ty: Ty) -> Vec<Ty> {
    match m.tcx.kind(ty) {
        TyKind::Adt(id) => m.tcx.adt(*id).all_field_tys(),
        _ => field_tys(&m.tcx, ty).unwrap_or_default(),
    }
}

/// Types that are C structs made for the program: tuples, structs, enums,
/// vectors, functions and environments. A vector holds only a pointer to
/// its elements, and a function a pointer to C code that has its
/// parameters, so they have no components that must be defined first.
fn is_compound(m: &FirModule, ty: Ty) -> bool {
    is_fn(m, ty)
        || matches!(
            m.tcx.kind(ty),
            TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) | TyKind::Env(_)
        )
}

/// The environments of closures.
fn is_env(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Env(_))
}

/// The types of function values, owned or borrowed.
fn is_fn(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Fn { .. } | TyKind::FnRef { .. })
}

/// Types that are a pointer to a value on the heap: boxes and `Rc`s.
fn is_heap_ptr(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Box(_) | TyKind::Rc(_))
}

/// The handles of channels: `Sender[T]` and `Receiver[T]`.
fn is_chan(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Chan(..))
}

/// Types whose clones are made by a generated function: compound types,
/// boxes, `Rc`s and channels.
fn has_clone_fn(m: &FirModule, ty: Ty) -> bool {
    is_compound(m, ty) || is_heap_ptr(m, ty) || is_chan(m, ty)
}

/// Every compound type in the program, each after the types it contains
/// (a box only points to its contents, so they can come later).
fn compound_types_in_order(m: &FirModule) -> Vec<Ty> {
    fn visit(m: &FirModule, ty: Ty, seen: &mut HashSet<Ty>, order: &mut Vec<Ty>) {
        let ty = one_fn_ty(m, ty);
        if !is_compound(m, ty) || !seen.insert(ty) {
            return;
        }
        for c in components(m, ty) {
            visit(m, c, seen, order);
        }
        order.push(ty);
    }
    let mut seen = HashSet::new();
    let mut order = vec![];
    for ty in c_types(m) {
        visit(m, ty, &mut seen, &mut order);
    }
    order
}

/// The address of the memory that `*p`, a box or an `Rc` of type `ty`, owns.
fn heap_ptr(m: &FirModule, ty: Ty) -> &'static str {
    match m.tcx.dyn_inside(ty) {
        Some(_) => "p->data",
        None => "*p",
    }
}

/// The name of the generated `{:?}` printer for a compound type.
fn debug_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_dbg_{}", c_type(m, ty))
}

/// The name of the generated `.clone()` function for a compound type or
/// a box or an `Rc`.
fn clone_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_clone_{}", type_ident(m, ty))
}

/// The name of the function that drops a value of a type that needs
/// dropping, given a pointer to it: generated, or the runtime's for a
/// string.
pub(crate) fn drop_fn(m: &FirModule, ty: Ty) -> String {
    match m.tcx.kind(ty) {
        TyKind::String => "ferro_string_drop".to_string(),
        _ => format!("ferro_drop_{}", type_ident(m, ty)),
    }
}

/// The name of the generated function that allocates a box or an `Rc` of
/// type `ty` holding a given value.
pub(crate) fn box_new_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_new_{}", type_ident(m, ty))
}

/// The name of the generated function that takes the value out of a box
/// or an `Rc` of type `ty` and frees the memory.
pub(crate) fn box_inner_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_unbox_{}", type_ident(m, ty))
}

/// Whether the program runs `op` on a `ty`. Only then is there a function
/// for it, if the program defines `op` for some type: a function for any
/// other type couldn't know what the program's version is.
fn is_used(m: &FirModule, op: Op, ty: Ty) -> bool {
    // A function value leaves its drop to the C function in it. (Two types
    // of functions can share one in C, and `ops` may have the other.)
    !m.tcx.has_user_op(op) || is_fn(m, ty) || m.ops.contains_key(&(op, ty))
}

/// A C expression for a clone of the lvalue `v` of type `ty`. Everything
/// that clones a value asks this.
pub(crate) fn clone_value(m: &FirModule, v: &str, ty: Ty) -> String {
    if let Some(f) = m.user_op(Op::Clone, ty) {
        // `v` can be `const`, but `f` only reads it.
        format!("{}(({} *)&{v})", f.symbol, c_type(m, ty))
    } else if has_clone_fn(m, ty) {
        format!("{}(&{v})", clone_fn(m, ty))
    } else if ty == Ty::STRING {
        format!("ferro_string_clone(&{v})")
    } else {
        v.to_string()
    }
}

/// A C expression for the result of `op`, called like a method, for the
/// type `ty`. `args` are pointers to its operands. The program doesn't
/// define this operation itself (see `Callee::Op`).
pub(crate) fn op_value(m: &FirModule, op: Op, ty: Ty, args: &[String]) -> String {
    match op {
        Op::Clone => clone_value(m, &format!("(*{})", args[0]), ty),
        Op::Eq => ops::eq_value(m, &args[0], &args[1], ty),
        Op::Ord => ops::cmp_value(m, &args[0], &args[1], ty),
        Op::Hash => ops::hash_value(m, &args[0], ty),
        Op::Display => unreachable!("`Display.to_string` is written like `format`"),
        Op::Drop => unreachable!("a program can't call `drop`"),
    }
}

/// The name of the generated function that does `op` to a vector of
/// type `ty`: `ferro_vec7_push`.
pub(crate) fn vec_fn(m: &FirModule, ty: Ty, op: &str) -> String {
    format!("{}_{op}", c_type(m, ty))
}

/// A C expression for an empty vector of type `ty`.
pub(crate) fn empty_vec(m: &FirModule, ty: Ty) -> String {
    format!("(({}){{ NULL, 0, 0 }})", c_type(m, ty))
}

/// A C expression for the value that `std.mem.take` leaves behind in a
/// place of type `ty` (see `TyCtx::has_empty_value`).
pub(crate) fn empty_value(m: &FirModule, ty: Ty) -> String {
    if ty == Ty::STRING {
        return "ferro_string_new()".to_string();
    }
    if m.tcx.vec_elem(ty).is_some() {
        return empty_vec(m, ty);
    }
    match m.tcx.builtin_enum_of(ty) {
        Some(BuiltinEnum::Option) => {
            format!("(({}){{ .tag = {} }})", c_type(m, ty), BuiltinEnum::NONE)
        }
        _ => unreachable!("`std.mem.take` of a type without an empty value"),
    }
}

/// The declaration of the parameter `name` of a function that reads a
/// value of type `ty` through a pointer, without changing it.
pub(crate) fn const_ptr(m: &FirModule, ty: Ty, name: &str) -> String {
    match m.tcx.kind(ty) {
        // `const T **` would make the pointee const, not the pointer.
        TyKind::Box(_) | TyKind::Rc(_) | TyKind::Chan(..) | TyKind::Mutex(_) => {
            format!("{} const *{name}", c_type(m, ty))
        }
        _ => format!("const {} *{name}", c_type(m, ty)),
    }
}

/// The types of a program that need something generated for them.
pub(crate) struct GenTypes {
    /// Every compound type, each after the types it contains. They have
    /// a C definition.
    compound: Vec<Ty>,
    /// The types of `compound` with a `{:?}` printer: all but functions,
    /// which all print as `<fn>`, and environments, which nothing prints.
    printed: Vec<Ty>,
    /// The boxes and `Rc`s.
    boxes: Vec<Ty>,
    /// The handles of channels.
    chans: Vec<Ty>,
    /// Types with a clone function: `compound`, then `boxes`, without
    /// those that can't be cloned or have a function of the program.
    cloned: Vec<Ty>,
    /// The types of `compound`, `boxes` and `chans` with a drop function.
    dropped: Vec<Ty>,
    /// The types with functions that compare or hash them.
    ops: OpFns,
}

impl GenTypes {
    pub(crate) fn new(m: &FirModule) -> GenTypes {
        let compound = compound_types_in_order(m);
        let boxes: Vec<Ty> = c_types(m).filter(|&ty| is_heap_ptr(m, ty)).collect();
        let chans: Vec<Ty> = c_types(m).filter(|&ty| is_chan(m, ty)).collect();
        let printed = compound
            .iter()
            .copied()
            .filter(|&ty| !is_fn(m, ty) && !is_env(m, ty));
        let printed = printed.collect();
        // A task and a mutex have only a drop function.
        let tasks: Vec<Ty> = c_types(m)
            .filter(|&ty| m.tcx.task_result(ty).is_some() || m.tcx.mutex_inner(ty).is_some())
            .collect();
        let all: Vec<Ty> = compound
            .iter()
            .chain(&boxes)
            .chain(&chans)
            .copied()
            .collect();
        let can_clone = |ty| m.tcx.all_clone() || m.tcx.satisfies(ty, Bound::Clone);
        let cloned = all.iter().copied().filter(|&ty| {
            is_used(m, Op::Clone, ty) && m.user_op(Op::Clone, ty).is_none() && can_clone(ty)
        });
        let cloned = cloned.collect();
        let dropped = all
            .into_iter()
            .chain(tasks.iter().copied())
            .filter(|&ty| m.tcx.needs_drop(ty) && is_used(m, Op::Drop, ty))
            .collect();
        GenTypes {
            compound,
            printed,
            boxes,
            chans,
            cloned,
            dropped,
            ops: OpFns::new(m),
        }
    }
}

/// Emits the C definitions of all compound types.
pub(crate) fn emit_types(m: &FirModule, types: &GenTypes, out: &mut String) {
    for &ty in &types.compound {
        let name = c_type(m, ty);
        let _ = writeln!(out, "typedef struct {name} {name};");
    }
    dyn_::emit_types(m, out);
    for &ty in &types.compound {
        let name = c_type(m, ty);
        let _ = writeln!(out, "struct {name} {{");
        if let Some(elem) = m.tcx.vec_elem(ty) {
            let _ = writeln!(out, "    {} *ptr;", c_type(m, elem));
            let _ = writeln!(out, "    size_t len;");
            let _ = writeln!(out, "    size_t cap;");
            let _ = writeln!(out, "}};");
            continue;
        }
        if let Some(def) = enum_def(m, ty) {
            emit_enum_body(m, def, out);
            let _ = writeln!(out, "}};");
            continue;
        }
        if let Some(f) = m.tcx.fn_ty(ty) {
            emit_fn_body(m, &f, out);
            let _ = writeln!(out, "}};");
            continue;
        }
        let fields = components(m, ty);
        if fields.is_empty() {
            // C doesn't allow empty structs.
            let _ = writeln!(out, "    uint8_t unused;");
        }
        for (i, c) in fields.into_iter().enumerate() {
            let _ = writeln!(out, "    {} {};", c_type(m, c), field_name(m, ty, i as u32));
        }
        let _ = writeln!(out, "}};");
    }
    if !types.compound.is_empty() {
        out.push('\n');
    }
}

/// The members of the C struct for a function value: the C function that
/// runs it, what it owns or borrows (its environment), and for an owned
/// function the C function that drops the environment. A function of the
/// program and a closure without captures have no environment: `env` and
/// `drop` are null.
fn emit_fn_body(m: &FirModule, f: &FnTy, out: &mut String) {
    let params: String = f
        .params
        .iter()
        .map(|&p| format!(", {}", c_type(m, p)))
        .collect();
    let _ = writeln!(out, "    {} (*call)(void *env{params});", c_type(m, f.ret));
    let _ = writeln!(out, "    void *env;");
    if !f.borrowed {
        let _ = writeln!(out, "    void (*drop)(void *env);");
    }
}

/// The name of the C function that runs function `f` of the program as a
/// function value. No function of the program has a name like it.
fn value_fn(f: &FirFn) -> String {
    format!("v_{}", f.symbol)
}

/// A C expression for function `f` of the program as a value of type `ty`.
pub(crate) fn fn_value(m: &FirModule, f: &FirFn, ty: Ty) -> String {
    let borrowed = m.tcx.fn_ty(ty).expect("checked by validate").borrowed;
    let drop = if borrowed { "" } else { ", NULL" };
    format!("(({}){{ {}, NULL{drop} }})", c_type(m, ty), value_fn(f))
}

/// The name of the C function that moves an environment of type `ty` to
/// the heap.
fn env_new_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_new_{}", c_type(m, ty))
}

/// The name of the C function that drops an environment of type `ty` on
/// the heap and frees it.
fn env_free_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_free_{}", c_type(m, ty))
}

/// A C expression for the closure with the body `f` as a value of type
/// `ty`. `env` is its environment, of type `env_ty`: a pointer to it, if
/// the value is borrowed.
pub(crate) fn closure_value(m: &FirModule, f: &FirFn, env: &str, env_ty: Ty, ty: Ty) -> String {
    let (c_ty, call) = (c_type(m, ty), &f.symbol);
    if m.tcx.fn_ty(ty).expect("checked by validate").borrowed {
        return format!("(({c_ty}){{ {call}, {env} }})");
    }
    let (new, free) = (env_new_fn(m, env_ty), env_free_fn(m, env_ty));
    format!("(({c_ty}){{ {call}, {new}({env}), {free} }})")
}

/// Emits the functions of the environments that owned closures have on the
/// heap. A function value doesn't say what it holds, so the one that frees
/// it takes a `void *`.
pub(crate) fn emit_env_fns(m: &FirModule, out: &mut String) {
    let mut owned = BTreeSet::new();
    for f in &m.fns {
        for s in f.blocks.iter().flat_map(|bb| &bb.stmts) {
            if let StatementKind::Assign(_, Rvalue::Closure { env, .. }) = &s.kind {
                owned.insert(f.operand_ty(&m.tcx, env));
            }
        }
    }
    owned.retain(|&ty| is_env(m, ty));
    for ty in owned {
        let t = c_type(m, ty);
        let _ = writeln!(
            out,
            "static void *{}({t} v) {{\n    {t} *p = ferro_alloc(sizeof({t}));\n    *p = v;\n    return p;\n}}",
            env_new_fn(m, ty)
        );
        let drop = if m.tcx.needs_drop(ty) {
            format!("    {}(p);\n", drop_fn(m, ty))
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "static void {}(void *p) {{\n{drop}    ferro_free(p);\n}}",
            env_free_fn(m, ty)
        );
    }
}

/// Emits a C function for each function of the program that is used as a
/// value. It takes the environment, which there is none of, so that every
/// function value can be called in the same way.
pub(crate) fn emit_value_fns(m: &FirModule, out: &mut String) {
    let mut used = BTreeSet::new();
    for bb in m.fns.iter().flat_map(|f| &f.blocks) {
        for s in &bb.stmts {
            if let StatementKind::Assign(_, Rvalue::FnValue { func, .. }) = &s.kind {
                used.insert(*func);
            }
        }
    }
    for i in used {
        let f = &m.fns[i];
        let numbers = 1..=f.param_count;
        let params: String = numbers
            .clone()
            .map(|i| format!(", {} _{i}", c_type(m, f.locals[i].ty)))
            .collect();
        let args: Vec<String> = numbers.map(|i| format!("_{i}")).collect();
        let _ = writeln!(
            out,
            "static {} {}(void *env{params}) {{\n    (void)env;\n    return {}({});\n}}",
            c_type(m, f.ret_ty),
            value_fn(f),
            f.symbol,
            args.join(", ")
        );
    }
}

/// Emits prototypes of the printers, clone functions and drop functions,
/// which call each other for recursive types. The functions of boxes and
/// vectors need none: nothing before their definitions calls them.
pub(crate) fn emit_helper_prototypes(m: &FirModule, types: &GenTypes, out: &mut String) {
    for &ty in &types.printed {
        let _ = writeln!(
            out,
            "static void {}(ferro_buf *f, {} v);",
            debug_fn(m, ty),
            c_type(m, ty)
        );
    }
    for &ty in &types.cloned {
        let _ = writeln!(
            out,
            "static {} {}({});",
            c_type(m, ty),
            clone_fn(m, ty),
            const_ptr(m, ty, "p")
        );
    }
    for &ty in &types.dropped {
        let _ = writeln!(out, "static void {}({} *p);", drop_fn(m, ty), c_type(m, ty));
    }
    types.ops.emit_prototypes(m, out);
}

/// Emits the generated functions of all types.
pub(crate) fn emit_helpers(m: &FirModule, types: &GenTypes, out: &mut String) {
    for &ty in &types.boxes {
        // Nothing makes a box of a `dyn` value or takes one out.
        if m.tcx.dyn_inside(ty).is_none() {
            emit_box_fns(m, ty, out);
        }
    }
    for &ty in &types.compound {
        if m.tcx.vec_elem(ty).is_some() {
            emit_vec_fns(m, ty, types, out);
        }
    }
    for &ty in &types.printed {
        emit_debug_fn(m, ty, out);
    }
    for &ty in &types.cloned {
        emit_clone_fn(m, ty, out);
    }
    for &ty in &types.dropped {
        emit_drop_fn(m, ty, out);
    }
    emit_drop_elem_fns(m, types, out);
    types.ops.emit(m, out);
    if !types.compound.is_empty() || !types.boxes.is_empty() {
        out.push('\n');
    }
}

/// `ferro_new_<box>` and `ferro_unbox_<box>` for the box or `Rc` type
/// `ty`.
fn emit_box_fns(m: &FirModule, ty: Ty, out: &mut String) {
    let (inner, alloc, free) = match *m.tcx.kind(ty) {
        TyKind::Box(inner) => (inner, "ferro_alloc", "ferro_free"),
        TyKind::Rc(inner) => (inner, "ferro_rc_alloc", "ferro_rc_free"),
        _ => unreachable!("not a box"),
    };
    let t = c_type(m, inner);
    let _ = writeln!(
        out,
        "static {t} *{}({t} v) {{\n    {t} *p = {alloc}(sizeof({t}));\n    *p = v;\n    return p;\n}}",
        box_new_fn(m, ty)
    );
    let _ = writeln!(
        out,
        "static {t} {}({t} *p) {{\n    {t} v = *p;\n    {free}(p);\n    return v;\n}}",
        box_inner_fn(m, ty)
    );
}

/// The functions of the vector type `ty`, for literals, indexing and the
/// methods that aren't written in place. An index out of range panics
/// with Rust's message, at the location `loc`.
fn emit_vec_fns(m: &FirModule, ty: Ty, types: &GenTypes, out: &mut String) {
    let elem = m.tcx.vec_elem(ty).expect("a vector type");
    let v = c_type(m, ty);
    let t = c_type(m, elem);
    let f = |op: &str| vec_fn(m, ty, op);
    let grow = format!(
        "if (v->len == v->cap) v->ptr = ferro_vec_grow(v->ptr, v->len, &v->cap, sizeof({t}));"
    );
    let _ = writeln!(
        out,
        "static {v} {}({t} *items, size_t n) {{
    {v} v = {{ ferro_alloc(n * sizeof({t})), n, n }};
    memcpy(v.ptr, items, n * sizeof({t}));
    return v;
}}",
        f("from")
    );
    let _ = writeln!(
        out,
        "static {t} *{}({v} *v, int64_t i, const char *loc) {{
    if (i < 0 || (uint64_t)i >= v->len) ferro_index_panic(v->len, i, loc);
    return &v->ptr[i];
}}",
        f("at")
    );
    let _ = writeln!(
        out,
        "static void {}({v} *v, {t} x) {{
    {grow}
    v->ptr[v->len++] = x;
}}",
        f("push")
    );
    let _ = writeln!(
        out,
        "static void {}({v} *v, int64_t i, {t} x, const char *loc) {{
    if (i < 0 || (uint64_t)i > v->len) ferro_insert_panic(v->len, i, loc);
    {grow}
    memmove(&v->ptr[i + 1], &v->ptr[i], (v->len - (size_t)i) * sizeof({t}));
    v->ptr[i] = x;
    v->len++;
}}",
        f("insert")
    );
    let _ = writeln!(
        out,
        "static {t} {}({v} *v, int64_t i, const char *loc) {{
    if (i < 0 || (uint64_t)i >= v->len) ferro_remove_panic(v->len, i, loc);
    {t} x = v->ptr[i];
    memmove(&v->ptr[i], &v->ptr[i + 1], (v->len - (size_t)i - 1) * sizeof({t}));
    v->len--;
    return x;
}}",
        f("remove")
    );
    let _ = writeln!(
        out,
        "static void {}({v} *v, int64_t i, int64_t j, const char *loc) {{
    {t} *a = {}(v, i, loc);
    {t} *b = {}(v, j, loc);
    {t} x = *a;
    *a = *b;
    *b = x;
}}",
        f("swap"),
        f("at"),
        f("at")
    );
    if is_used(m, Op::Drop, elem) {
        emit_clear_fn(m, ty, elem, out);
    }
    if types.ops.can_eq(m, elem) {
        let eq = eq_expr(m, "v->ptr[i]", "(*x)", elem);
        let x = const_ptr(m, elem, "x");
        let _ = writeln!(
            out,
            "static bool {}(const {v} *v, {x}) {{
    for (size_t i = 0; i < v->len; i++) {{
        if ({eq}) return true;
    }}
    return false;
}}",
            f("contains")
        );
    }
}

/// The function that drops every element of a vector of type `ty`.
fn emit_clear_fn(m: &FirModule, ty: Ty, elem: Ty, out: &mut String) {
    // The length is reset first: the vector holds no elements while they
    // are dropped.
    let drop_elems = if m.tcx.needs_drop(elem) {
        format!(
            "
    for (size_t i = 0; i < n; i++) {}(&v->ptr[i]);",
            drop_fn(m, elem)
        )
    } else {
        "
    (void)n;"
            .to_string()
    };
    let _ = writeln!(
        out,
        "static void {}({} *v) {{
    size_t n = v->len;
    v->len = 0;{drop_elems}
}}",
        vec_fn(m, ty, "clear"),
        c_type(m, ty),
    );
}

/// Whether a clone of a field of type `ty` can be anything but a copy of
/// its bytes. That is so if it owns something, and if the program defines
/// `Clone` for a type: one without anything to drop can be such a type, or
/// contain one.
fn clone_has_work(m: &FirModule, ty: Ty) -> bool {
    m.tcx.needs_drop(ty) || (m.tcx.has_user_op(Op::Clone) && has_clone_fn(m, ty))
}

/// The fields of a value of type `ty` (a struct, tuple or enum) whose types
/// have `work` to do. Each is the enum variant it belongs to (`None` for a
/// struct or tuple), its C lvalue through the pointer `p`, and its type.
fn parts_with(m: &FirModule, ty: Ty, work: impl Fn(Ty) -> bool) -> Vec<(Option<u32>, String, Ty)> {
    let tcx = &m.tcx;
    let mut parts = vec![];
    match tcx.kind(ty) {
        TyKind::Adt(id) if tcx.adt(*id).is_enum() => {
            for (vi, v) in tcx.adt(*id).variants().iter().enumerate() {
                for fd in &v.fields {
                    let lvalue = format!("p->u.v{vi}.f_{}", fd.name);
                    parts.push((Some(vi as u32), lvalue, fd.ty));
                }
            }
        }
        _ => {
            for (i, c) in components(m, ty).into_iter().enumerate() {
                parts.push((None, format!("p->{}", field_name(m, ty, i as u32)), c));
            }
        }
    }
    parts.retain(|(_, _, t)| work(*t));
    parts
}

/// Adds `line(lvalue, type)` to `body` for each field of `ty` whose type
/// has `work` to do, inside a `switch` on the tag for an enum.
fn per_part(
    m: &FirModule,
    ty: Ty,
    body: &mut Vec<String>,
    work: impl Fn(Ty) -> bool,
    mut line: impl FnMut(&str, Ty) -> String,
) {
    let parts = parts_with(m, ty, work);
    if enum_def(m, ty).is_none() {
        for (_, lvalue, t) in &parts {
            body.push(line(lvalue, *t));
        }
        return;
    }
    if parts.is_empty() {
        return;
    }
    body.push("switch (p->tag) {".to_string());
    let mut current = None;
    for (vi, lvalue, t) in &parts {
        if *vi != current {
            if current.is_some() {
                body.push("    break;".to_string());
            }
            body.push(format!("case {}:", vi.unwrap()));
            current = *vi;
        }
        body.push(format!("    {}", line(lvalue, *t)));
    }
    body.push("    break;".to_string());
    body.push("}".to_string());
}

/// `ferro_clone_<ty>`: a deep copy. Boxes are copied with their contents
/// and vectors with their elements, and values of a type with an impl of
/// `Clone` by its function. An `Rc` is shared: its copy is one more handle.
/// Everything else is copied bitwise.
fn emit_clone_fn(m: &FirModule, ty: Ty, out: &mut String) {
    let name = c_type(m, ty);
    let _ = writeln!(
        out,
        "static {name} {}({}) {{",
        clone_fn(m, ty),
        const_ptr(m, ty, "p")
    );
    let mut body = vec![];
    if let TyKind::Box(inner) = *m.tcx.kind(ty) {
        let t = c_type(m, inner);
        body.push(format!("{t} *r = ferro_alloc(sizeof({t}));"));
        body.push(format!("*r = {};", clone_value(m, "(**p)", inner)));
    } else if m.tcx.rc_inner(ty).is_some() {
        body.push(format!("ferro_rc_inc({});", heap_ptr(m, ty)));
        body.push(format!("{name} r = *p;"));
    } else if let Some((end, _)) = m.tcx.chan_of(ty) {
        body.push(format!("ferro_chan_clone_{}(*p);", chan_end(end)));
        body.push(format!("{name} r = *p;"));
    } else if let Some(elem) = m.tcx.vec_elem(ty) {
        let t = c_type(m, elem);
        body.push(format!("{name} r = {{ NULL, p->len, p->len }};"));
        body.push(format!(
            "if (p->len > 0) r.ptr = ferro_alloc(p->len * sizeof({t}));"
        ));
        body.push(format!(
            "for (size_t i = 0; i < p->len; i++) r.ptr[i] = {};",
            clone_value(m, "p->ptr[i]", elem)
        ));
    } else {
        body.push(format!("{name} r = *p;"));
        let work = |t| clone_has_work(m, t);
        per_part(m, ty, &mut body, work, |lvalue, t| {
            let r = lvalue.replacen("p->", "r.", 1);
            format!("{r} = {};", clone_value(m, lvalue, t))
        });
    }
    body.push("return r;".to_string());
    for line in body {
        let _ = writeln!(out, "    {line}");
    }
    out.push_str("}\n");
}

/// `ferro_drop_<ty>`: runs the `drop` of the program for the value at `p`,
/// if its type has one, then drops what is in it. The fields of
/// a struct or tuple are dropped in declaration order; a box drops its
/// contents, then frees its memory; a vector drops its elements in order,
/// then frees its buffer; a function drops its environment, if it has one.
/// An `Rc` does what a box does once its last handle is dropped.
fn emit_drop_fn(m: &FirModule, ty: Ty, out: &mut String) {
    let _ = writeln!(
        out,
        "static void {}({} *p) {{",
        drop_fn(m, ty),
        c_type(m, ty)
    );
    let mut body = vec![];
    if let Some(f) = m.user_op(Op::Drop, ty) {
        body.push(format!("{}(p);", f.symbol));
    }
    let drop_contents = |inner| {
        if m.tcx.dyn_of(inner).is_some() {
            Some("if (p->vt->drop) p->vt->drop(p->data);".to_string())
        } else if m.tcx.needs_drop(inner) {
            Some(format!("{}(*p);", drop_fn(m, inner)))
        } else {
            None
        }
    };
    if let TyKind::Box(inner) = *m.tcx.kind(ty) {
        body.extend(drop_contents(inner));
        body.push(format!("ferro_free({});", heap_ptr(m, ty)));
    } else if let Some(inner) = m.tcx.rc_inner(ty) {
        let data = heap_ptr(m, ty);
        body.push(format!("if (!ferro_rc_dec_is_last({data})) return;"));
        body.extend(drop_contents(inner));
        body.push(format!("ferro_rc_free({data});"));
    } else if let Some(elem) = m.tcx.vec_elem(ty) {
        if m.tcx.needs_drop(elem) {
            body.push(format!(
                "for (size_t i = 0; i < p->len; i++) {}(&p->ptr[i]);",
                drop_fn(m, elem)
            ));
        }
        body.push("ferro_free(p->ptr);".to_string());
    } else if let Some((end, _)) = m.tcx.chan_of(ty) {
        // The channel drops what is left in it when it goes.
        body.push(format!("ferro_chan_release_{}(*p);", chan_end(end)));
    } else if is_fn(m, ty) {
        body.push("if (p->drop) p->drop(p->env);".to_string());
    } else if m.tcx.task_result(ty).is_some() {
        // The goroutine goes on alone.
        body.push("ferro_task_release(*p);".to_string());
    } else if let Some(inner) = m.tcx.mutex_inner(ty) {
        // Nobody else has it, so it isn't locked.
        if m.tcx.needs_drop(inner) {
            body.push(format!(
                "{}({});",
                drop_fn(m, inner),
                mutex_value(m, "*p", inner)
            ));
        }
        body.push("ferro_free(*p);".to_string());
    } else {
        let work = |t| m.tcx.needs_drop(t);
        per_part(m, ty, &mut body, work, |lvalue, t| {
            format!("{}(&{lvalue});", drop_fn(m, t))
        });
    }
    for line in body {
        let _ = writeln!(out, "    {line}");
    }
    out.push_str("}\n");
}

/// The name of the type `ty` as a program writes it, for `{:?}`: `int` and
/// `uint` for `i64` and `u64`, as in `Sender[int]`.
fn shown_name(m: &FirModule, ty: Ty) -> String {
    let name = m.tcx.display(ty);
    let mut out = String::new();
    let mut word = String::new();
    for c in name.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        out.push_str(match word.as_str() {
            "i64" => "int",
            "u64" => "uint",
            w => w,
        });
        word.clear();
        out.push(c);
    }
    out.pop();
    out
}

/// A pointer to the value of type `inner` in the mutex `mutex`, a C
/// expression of type `ferro_mutex *`. The value comes right after the
/// runtime's mutex, which is aligned for any value.
pub(crate) fn mutex_value(m: &FirModule, mutex: &str, inner: Ty) -> String {
    format!("(({} *)({mutex} + 1))", c_type(m, inner))
}

/// The runtime's name for the end `end` of a channel, in its functions.
fn chan_end(end: ChanEnd) -> &'static str {
    match end {
        ChanEnd::Sender => "sender",
        ChanEnd::Receiver => "receiver",
    }
}

/// The name of the function that the runtime calls to drop a value of
/// type `elem` that is left in a channel, if it needs dropping.
pub(crate) fn drop_elem_fn(m: &FirModule, elem: Ty) -> Option<String> {
    m.tcx
        .needs_drop(elem)
        .then(|| format!("ferro_drop_elem{}", type_num(elem)))
}

/// The functions of `drop_elem_fn`, for the values of every channel. The
/// runtime passes a `void *`.
fn emit_drop_elem_fns(m: &FirModule, types: &GenTypes, out: &mut String) {
    let elems: BTreeSet<Ty> = types
        .chans
        .iter()
        .filter_map(|&ty| m.tcx.chan_of(ty))
        .map(|(_, t)| t)
        .collect();
    for elem in elems {
        if let Some(name) = drop_elem_fn(m, elem) {
            let _ = writeln!(
                out,
                "static void {name}(void *p) {{\n    {}(({} *)p);\n}}",
                drop_fn(m, elem),
                c_type(m, elem)
            );
        }
    }
}

/// The members of an enum's C struct: a tag, then a union with one struct
/// per variant that has fields (C doesn't allow empty structs).
fn emit_enum_body(m: &FirModule, def: &AdtDef, out: &mut String) {
    let _ = writeln!(out, "    uint32_t tag;");
    if def.variants().iter().all(|v| v.fields.is_empty()) {
        return;
    }
    let _ = writeln!(out, "    union {{");
    for (vi, v) in def.variants().iter().enumerate() {
        if v.fields.is_empty() {
            continue;
        }
        let _ = write!(out, "        struct {{");
        for f in &v.fields {
            let _ = write!(out, " {} f_{};", c_type(m, f.ty), f.name);
        }
        let _ = writeln!(out, " }} v{vi};");
    }
    let _ = writeln!(out, "    }} u;");
}

fn write_lit(buf: &str, s: &str) -> String {
    format!(
        "ferro_write_str({buf}, {}, {});",
        crate::c_string(s),
        s.len()
    )
}

fn emit_debug_fn(m: &FirModule, ty: Ty, out: &mut String) {
    let _ = writeln!(
        out,
        "static void {}(ferro_buf *f, {} v) {{",
        debug_fn(m, ty),
        c_type(m, ty)
    );
    let mut body = vec![];
    match m.tcx.kind(ty) {
        // `[1, 2, 3]`, like Rust.
        TyKind::Vec(elem) => {
            body.push(write_lit("f", "["));
            body.push("for (size_t i = 0; i < v.len; i++) {".to_string());
            body.push(format!("    if (i > 0) {}", write_lit("f", ", ")));
            body.push(format!(
                "    {}",
                write_value(m, "f", "v.ptr[i]", *elem, true)
            ));
            body.push("}".to_string());
            body.push(write_lit("f", "]"));
        }
        TyKind::Tuple(elems) => {
            body.push(write_lit("f", "("));
            for (i, &e) in elems.iter().enumerate() {
                if i > 0 {
                    body.push(write_lit("f", ", "));
                }
                let field = format!("v.{}", field_name(m, ty, i as u32));
                body.push(write_value(m, "f", &field, e, true));
            }
            body.push(write_lit("f", if elems.len() == 1 { ",)" } else { ")" }));
        }
        TyKind::Adt(id) if m.tcx.adt(*id).is_enum() => {
            // `Circle(1.0)` or `Empty`, like the expression that built it.
            body.push("switch (v.tag) {".to_string());
            for (vi, v) in m.tcx.adt(*id).variants().iter().enumerate() {
                body.push(format!("case {vi}:"));
                body.push(format!("    {}", write_lit("f", &v.name)));
                if !v.fields.is_empty() {
                    body.push(format!("    {}", write_lit("f", "(")));
                    for (i, fd) in v.fields.iter().enumerate() {
                        if i > 0 {
                            body.push(format!("    {}", write_lit("f", ", ")));
                        }
                        let field = format!("v.u.v{vi}.f_{}", fd.name);
                        body.push(format!("    {}", write_value(m, "f", &field, fd.ty, true)));
                    }
                    body.push(format!("    {}", write_lit("f", ")")));
                }
                body.push("    break;".to_string());
            }
            body.push("}".to_string());
        }
        TyKind::Adt(id) => {
            // Like Rust's derived Debug: `Point { x: 1, y: 2 }`, `Empty`.
            let def = m.tcx.adt(*id);
            if def.fields().is_empty() {
                body.push(write_lit("f", &def.name));
            } else {
                body.push(write_lit("f", &format!("{} {{ ", def.name)));
                for (i, fd) in def.fields().iter().enumerate() {
                    let sep = if i > 0 { ", " } else { "" };
                    body.push(write_lit("f", &format!("{sep}{}: ", fd.name)));
                    let field = format!("v.{}", field_name(m, ty, i as u32));
                    body.push(write_value(m, "f", &field, fd.ty, true));
                }
                body.push(write_lit("f", " }"));
            }
        }
        _ => unreachable!("not a compound type"),
    }
    for line in body {
        let _ = writeln!(out, "    {line}");
    }
    out.push_str("}\n");
}

/// A C expression for the `String` that the program's `to_string` makes of
/// the lvalue `v` of type `ty`, for `{}`. `None` if the program doesn't say
/// how to print it: `write_value` does.
pub(crate) fn user_string(m: &FirModule, v: &str, ty: Ty) -> Option<String> {
    let (mut v, mut ty) = (v.to_string(), ty);
    loop {
        if let Some(f) = m.user_op(Op::Display, ty) {
            return Some(format!("{}(&{v})", f.symbol));
        }
        if m.tcx.dyn_of(ty) == Some(Bound::Display) {
            return Some(format!("{v}.vt->text({v}.data)"));
        }
        ty = m.tcx.deref_target(ty)?;
        v = contents(m, &v, ty);
    }
}

/// A C statement that writes the C expression `v` of type `ty` to the
/// `ferro_buf *` `buf`, with `{}` (`debug: false`) or `{:?}` formatting.
pub(crate) fn write_value(m: &FirModule, buf: &str, v: &str, ty: Ty, debug: bool) -> String {
    match m.tcx.kind(ty) {
        TyKind::Int(it) if it.signed() => format!("ferro_write_i64({buf}, (int64_t){v});"),
        TyKind::Int(_) => format!("ferro_write_u64({buf}, (uint64_t){v});"),
        TyKind::Float(FloatTy::F64) => format!("ferro_write_f64({buf}, {v}, {debug});"),
        TyKind::Float(FloatTy::F32) => format!("ferro_write_f32({buf}, {v}, {debug});"),
        TyKind::Char => format!("ferro_write_char({buf}, {v}, {debug});"),
        TyKind::Bool => format!("ferro_write_bool({buf}, {v});"),
        TyKind::Unit | TyKind::Never | TyKind::Error => write_lit(buf, "()"),
        TyKind::String => format!("ferro_write_string({buf}, {v}, {debug});"),
        TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) => {
            format!("{}({buf}, {v});", debug_fn(m, ty))
        }
        // References, boxes and `Rc`s print what they point to, as in Rust.
        TyKind::Ref(_, inner) | TyKind::Box(inner) | TyKind::Rc(inner) => {
            write_value(m, buf, &contents(m, v, *inner), *inner, debug)
        }
        // `{}` is up to `user_string`.
        TyKind::Dyn(_) => format!("{v}.vt->debug({buf}, {v}.data);"),
        TyKind::Fn { .. } | TyKind::FnRef { .. } => write_lit(buf, "<fn>"),
        // Without waiting for it.
        TyKind::Task(_) => write_lit(buf, &shown_name(m, ty)),
        // Without locking it.
        TyKind::Mutex(_) => write_lit(buf, &shown_name(m, ty)),
        // `Sender[int]`: a channel's values can't be seen without taking
        // them out.
        TyKind::Chan(..) => write_lit(buf, &shown_name(m, ty)),
        TyKind::Env(_) => unreachable!("no program can print an environment"),
        TyKind::Param(_) => unreachable!("a type parameter in C"),
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::Span;
    use ferro_sema::{AdtKind, AdtTemplate, FieldDef, ParamDef};
    use ferro_syntax::Symbol;

    use super::*;

    /// `type Pair[T] struct { a: T, b: Vec[T] }`, used as `Pair[T]` in
    /// generic code and as `Pair[bool]`.
    #[test]
    fn types_with_parameters_are_skipped() {
        let mut tcx = TyCtx::new();
        let p = tcx.add_param(ParamDef {
            name: "T".into(),
            span: Span::default(),
            bounds: vec![],
        });
        let t = tcx.param_ty(p);
        let vec_t = tcx.intern(TyKind::Vec(t));
        let field = |name: &str, ty| FieldDef {
            name: name.into(),
            sym: Symbol(0),
            ty,
            public: true,
        };
        let pair = tcx.add_template(AdtTemplate {
            name: "Pair".into(),
            span: Span::default(),
            home: None,
            params: vec![p],
            kind: AdtKind::Struct(vec![field("a", t), field("b", vec_t)]),
            builtin: None,
        });
        let open = tcx.template_ty(pair);
        tcx.intern(TyKind::Box(open));
        tcx.intern(TyKind::Tuple(vec![open, Ty::I64]));
        tcx.option(vec_t);
        let bools = tcx.instance(pair, vec![Ty::BOOL]);
        let boxed = tcx.intern(TyKind::Box(bools));
        let vec_bool = tcx.lookup(&TyKind::Vec(Ty::BOOL)).unwrap();
        let m = FirModule {
            fns: vec![],
            main: Some(0),
            tests: vec![],
            tcx,
            ops: Default::default(),
            dyn_fns: Default::default(),
            dyn_sigs: Default::default(),
        };
        let types = GenTypes::new(&m);
        assert_eq!(types.compound, [vec_bool, bools]);
        assert_eq!(types.boxes, [boxed]);
        assert_eq!(types.dropped, [vec_bool, bools, boxed]);
        let mut c = String::new();
        emit_types(&m, &types, &mut c);
        emit_helper_prototypes(&m, &types, &mut c);
        emit_helpers(&m, &types, &mut c);
        // `{:?}` and C names use the name without type arguments.
        assert!(c.contains(r#""Pair { ", 7);"#), "{c}");
        assert!(c.contains("struct ferro_adt2_Pair {"), "{c}");
        assert!(!c.contains("Pair["), "{c}");
    }
}
