//! `==`, `<` and `.hash()` in C: expressions for the operators and the
//! methods, and the generated functions that go through a value part by
//! part, for the tuples, structs, enums and vectors that the program
//! compares or hashes.
//!
//! A type of the program that defines the operation itself is asked for it
//! wherever it occurs, also inside other values (see `FirModule::user_op`).
//! Such a function can answer anything, so nothing here relies on two
//! answers fitting together.

use std::collections::HashSet;
use std::fmt::Write;

use ferro_fir::*;

use crate::dyn_::contents;
use crate::types::{c_type, const_ptr, field_name, variant_field_name};

/// The types with a generated function for each operation, each type once.
pub(crate) struct OpFns {
    eq: Vec<Ty>,
    cmp: Vec<Ty>,
    hash: Vec<Ty>,
    /// Every type that these operations are applied to, but for those of
    /// the program that define the operation themselves.
    used: HashSet<(Op, Ty)>,
}

impl OpFns {
    pub(crate) fn new(m: &FirModule) -> OpFns {
        let mut fns = OpFns {
            eq: vec![],
            cmp: vec![],
            hash: vec![],
            used: HashSet::new(),
        };
        for f in &m.fns {
            for (op, ty, _) in ops_of(&m.tcx, f) {
                fns.add(m, op, ty);
            }
        }
        fns
    }

    /// Adds what `op` on a value of type `ty` needs.
    fn add(&mut self, m: &FirModule, op: Op, ty: Ty) {
        let found = match op {
            Op::Eq => &mut self.eq,
            Op::Ord => &mut self.cmp,
            Op::Hash => &mut self.hash,
            Op::Clone | Op::Display | Op::Drop => return,
        };
        let mut todo = vec![ty];
        while let Some(ty) = todo.pop() {
            if m.user_op(op, ty).is_some() || !self.used.insert((op, ty)) {
                continue;
            }
            if has_op_fn(m, ty) {
                found.push(ty);
            }
            todo.extend(m.tcx.op_parts(op, ty));
        }
    }

    /// Whether `eq_expr` works for `ty`: always for a type without parts,
    /// and otherwise if the program compares values of this type.
    pub(crate) fn can_eq(&self, m: &FirModule, ty: Ty) -> bool {
        match m.tcx.kind(ty) {
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::String => true,
            TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) | TyKind::Box(_) | TyKind::Rc(_) => {
                m.user_op(Op::Eq, ty).is_some() || self.used.contains(&(Op::Eq, ty))
            }
            TyKind::Param(_)
            | TyKind::Ref(..)
            | TyKind::Dyn(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Env(_)
            | TyKind::Never
            | TyKind::Error => false,
        }
    }

    pub(crate) fn emit_prototypes(&self, m: &FirModule, out: &mut String) {
        for &ty in &self.eq {
            let _ = writeln!(out, "{};", eq_signature(m, ty));
        }
        for &ty in &self.cmp {
            let _ = writeln!(out, "{};", cmp_signature(m, ty));
        }
        for &ty in &self.hash {
            let _ = writeln!(out, "{};", hash_signature(m, ty));
        }
    }

    pub(crate) fn emit(&self, m: &FirModule, out: &mut String) {
        for &ty in &self.eq {
            emit_fn(eq_signature(m, ty), eq_body(m, ty), out);
        }
        for &ty in &self.cmp {
            emit_fn(cmp_signature(m, ty), cmp_body(m, ty), out);
        }
        for &ty in &self.hash {
            emit_fn(hash_signature(m, ty), hash_body(m, ty), out);
        }
    }
}

fn emit_fn(signature: String, body: Vec<String>, out: &mut String) {
    let _ = writeln!(out, "{signature} {{");
    for line in body {
        let _ = writeln!(out, "    {line}");
    }
    out.push_str("}\n");
}

/// Whether the operations on `ty` are generated functions. The others are
/// expressions; a box or an `Rc` is the same as what it holds.
fn has_op_fn(m: &FirModule, ty: Ty) -> bool {
    match m.tcx.kind(ty) {
        TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) => true,
        TyKind::Int(_)
        | TyKind::Float(_)
        | TyKind::Bool
        | TyKind::Char
        | TyKind::Unit
        | TyKind::String
        | TyKind::Box(_)
        | TyKind::Rc(_)
        | TyKind::Param(_)
        | TyKind::Ref(..)
        | TyKind::Dyn(_)
        | TyKind::Task(_)
        | TyKind::Mutex(_)
        | TyKind::Chan(..)
        | TyKind::Fn { .. }
        | TyKind::FnRef { .. }
        | TyKind::Env(_)
        | TyKind::Never
        | TyKind::Error => false,
    }
}

fn eq_signature(m: &FirModule, ty: Ty) -> String {
    let (a, b) = (const_ptr(m, ty, "a"), const_ptr(m, ty, "b"));
    format!("static bool ferro_eq_{}({a}, {b})", c_type(m, ty))
}

/// -1, 0 or 1 if `*a` is less than, equal to or greater than `*b`.
fn cmp_signature(m: &FirModule, ty: Ty) -> String {
    let (a, b) = (const_ptr(m, ty, "a"), const_ptr(m, ty, "b"));
    format!("static int ferro_cmp_{}({a}, {b})", c_type(m, ty))
}

fn hash_signature(m: &FirModule, ty: Ty) -> String {
    let a = const_ptr(m, ty, "a");
    format!("static uint64_t ferro_hash_{}({a})", c_type(m, ty))
}

/// A call of the function of the program that defines `op` for `ty`, if one
/// does, with the lvalues `args`. Its parameters are `&` references, which
/// are pointers to a type that isn't `const` in C.
fn user_call(m: &FirModule, op: Op, ty: Ty, args: &[&str]) -> Option<String> {
    let f = m.user_op(op, ty)?;
    let t = c_type(m, ty);
    let args: Vec<String> = args.iter().map(|a| format!("({t} *)&{a}")).collect();
    Some(format!("{}({})", f.symbol, args.join(", ")))
}

// ----- expressions -------------------------------------------------------

/// A C expression that is true if the lvalues `a` and `b` of type `ty` are
/// `==`.
pub(crate) fn eq_expr(m: &FirModule, a: &str, b: &str, ty: Ty) -> String {
    if let Some(call) = user_call(m, Op::Eq, ty, &[a, b]) {
        return call;
    }
    match m.tcx.kind(ty) {
        TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool => format!("{a} == {b}"),
        TyKind::Unit => "true".to_string(),
        TyKind::String => format!("ferro_string_eq(&{a}, &{b})"),
        TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) => {
            format!("ferro_eq_{}(&{a}, &{b})", c_type(m, ty))
        }
        TyKind::Box(inner) | TyKind::Rc(inner) => {
            eq_expr(m, &format!("(*{a})"), &format!("(*{b})"), *inner)
        }
        TyKind::Param(_)
        | TyKind::Ref(..)
        | TyKind::Dyn(_)
        | TyKind::Task(_)
        | TyKind::Mutex(_)
        | TyKind::Chan(..)
        | TyKind::Fn { .. }
        | TyKind::FnRef { .. }
        | TyKind::Env(_)
        | TyKind::Never
        | TyKind::Error => {
            unreachable!("`==` on `{}`", m.tcx.display(ty))
        }
    }
}

/// A C expression for the order of the lvalues `a` and `b` of type `ty`:
/// -1, 0 or 1.
fn cmp_expr(m: &FirModule, a: &str, b: &str, ty: Ty) -> String {
    if let Some(call) = user_call(m, Op::Ord, ty, &[a, b]) {
        // `Less`, `Equal` and `Greater` have the tags 0, 1 and 2.
        return format!("((int){call}.tag - 1)");
    }
    match m.tcx.kind(ty) {
        TyKind::Int(it) if it.signed() => format!("ferro_cmp_i64({a}, {b})"),
        TyKind::Int(_) | TyKind::Char | TyKind::Bool => format!("ferro_cmp_u64({a}, {b})"),
        TyKind::Float(_) => format!("ferro_cmp_f64({a}, {b})"),
        TyKind::String => format!("ferro_string_cmp(&{a}, &{b})"),
        TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) => {
            format!("ferro_cmp_{}(&{a}, &{b})", c_type(m, ty))
        }
        TyKind::Box(inner) | TyKind::Rc(inner) => {
            cmp_expr(m, &format!("(*{a})"), &format!("(*{b})"), *inner)
        }
        TyKind::Unit
        | TyKind::Param(_)
        | TyKind::Ref(..)
        | TyKind::Dyn(_)
        | TyKind::Task(_)
        | TyKind::Mutex(_)
        | TyKind::Chan(..)
        | TyKind::Fn { .. }
        | TyKind::FnRef { .. }
        | TyKind::Env(_)
        | TyKind::Never
        | TyKind::Error => {
            unreachable!("`<` on `{}`", m.tcx.display(ty))
        }
    }
}

/// A C expression for the hash of the lvalue `a` of type `ty`.
fn hash_expr(m: &FirModule, a: &str, ty: Ty) -> String {
    if let Some(call) = user_call(m, Op::Hash, ty, &[a]) {
        return call;
    }
    match m.tcx.kind(ty) {
        TyKind::Int(_) | TyKind::Char | TyKind::Bool => format!("ferro_hash_u64((uint64_t){a})"),
        TyKind::Unit => "ferro_hash_u64(0)".to_string(),
        TyKind::String => format!("ferro_string_hash(&{a})"),
        TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) => {
            format!("ferro_hash_{}(&{a})", c_type(m, ty))
        }
        TyKind::Box(inner) | TyKind::Rc(inner) => hash_expr(m, &contents(m, a, *inner), *inner),
        TyKind::Dyn(Bound::Hash) => format!("{a}.vt->hash({a}.data)"),
        TyKind::Float(_)
        | TyKind::Param(_)
        | TyKind::Ref(..)
        | TyKind::Dyn(_)
        | TyKind::Task(_)
        | TyKind::Mutex(_)
        | TyKind::Chan(..)
        | TyKind::Fn { .. }
        | TyKind::FnRef { .. }
        | TyKind::Env(_)
        | TyKind::Never
        | TyKind::Error => {
            unreachable!("`hash` on `{}`", m.tcx.display(ty))
        }
    }
}

/// A C expression for `a op b` on lvalues of type `ty`, which isn't a
/// number or another type that C compares. `None` if `op` doesn't compare.
pub(crate) fn compare(m: &FirModule, op: BinOp, a: &str, b: &str, ty: Ty) -> Option<String> {
    let order = |c: &str| Some(format!("({} {c} 0)", cmp_expr(m, a, b, ty)));
    match op {
        BinOp::Eq => Some(eq_expr(m, a, b, ty)),
        BinOp::Ne if ty == Ty::STRING => Some(format!("(!{})", eq_expr(m, a, b, ty))),
        // The value in a box can be one that C compares, as in `*a == *b`.
        BinOp::Ne => Some(format!("(!({}))", eq_expr(m, a, b, ty))),
        BinOp::Lt => order("<"),
        BinOp::Le => order("<="),
        BinOp::Gt => order(">"),
        BinOp::Ge => order(">="),
        BinOp::Add
        | BinOp::Sub
        | BinOp::Mul
        | BinOp::Div
        | BinOp::Rem
        | BinOp::And
        | BinOp::Or
        | BinOp::BitAnd
        | BinOp::BitOr
        | BinOp::BitXor
        | BinOp::Shl
        | BinOp::Shr => None,
    }
}

/// `x.eq(&y)`, with pointers to the values.
pub(crate) fn eq_value(m: &FirModule, a: &str, b: &str, ty: Ty) -> String {
    eq_expr(m, &format!("(*{a})"), &format!("(*{b})"), ty)
}

/// `x.cmp(&y)`, an `Ordering`, with pointers to the values.
pub(crate) fn cmp_value(m: &FirModule, a: &str, b: &str, ty: Ty) -> String {
    let ordering = m.tcx.known_ordering().expect("the type of the result");
    format!(
        "(({}){{ .tag = (uint32_t)({} + 1) }})",
        c_type(m, ordering),
        cmp_expr(m, &format!("(*{a})"), &format!("(*{b})"), ty)
    )
}

/// `x.hash()`, with a pointer to the value.
pub(crate) fn hash_value(m: &FirModule, a: &str, ty: Ty) -> String {
    hash_expr(m, &contents(m, a, ty), ty)
}

// ----- generated functions -----------------------------------------------

/// The fields of a tuple, struct or enum: the variant, the C member path
/// and the type of each. A field of type `()` has only one value, so it is
/// left out.
fn fields(m: &FirModule, ty: Ty) -> Vec<(Option<u32>, String, Ty)> {
    let mut found = vec![];
    match m.tcx.adt_of(ty) {
        Some((_, def)) if def.is_enum() => {
            for (v, variant) in (0..).zip(def.variants()) {
                for (i, f) in (0..).zip(&variant.fields) {
                    found.push((Some(v), variant_field_name(m, ty, v, i), f.ty));
                }
            }
        }
        _ => {
            let tys = field_tys(&m.tcx, ty).expect("a type with fields");
            for (i, t) in (0..).zip(tys) {
                found.push((None, field_name(m, ty, i), t));
            }
        }
    }
    found.retain(|(_, _, t)| *t != Ty::UNIT);
    found
}

/// `lines(field, type)` for each field of `ty`. For an enum, only those of
/// the variant that `*a` is run.
fn per_field(m: &FirModule, ty: Ty, line: impl Fn(&str, Ty) -> String) -> Vec<String> {
    let mut body = vec![];
    let mut current = None;
    for (variant, field, t) in fields(m, ty) {
        if let Some(v) = variant {
            if variant != current {
                match current {
                    Some(_) => body.push("    break;".to_string()),
                    None => body.push("switch (a->tag) {".to_string()),
                }
                body.push(format!("case {v}:"));
                current = variant;
            }
            body.push(format!("    {}", line(&field, t)));
        } else {
            body.push(line(&field, t));
        }
    }
    if current.is_some() {
        body.push("    break;".to_string());
        body.push("}".to_string());
    }
    body
}

fn is_enum(m: &FirModule, ty: Ty) -> bool {
    m.tcx.adt_of(ty).is_some_and(|(_, def)| def.is_enum())
}

fn eq_body(m: &FirModule, ty: Ty) -> Vec<String> {
    let mut body = vec![];
    if let Some(elem) = m.tcx.vec_elem(ty) {
        body.push("if (a->len != b->len) return false;".to_string());
        body.push("for (size_t i = 0; i < a->len; i++) {".to_string());
        let eq = eq_expr(m, "a->ptr[i]", "b->ptr[i]", elem);
        body.push(format!("    if (!({eq})) return false;"));
        body.push("}".to_string());
    } else {
        if is_enum(m, ty) {
            body.push("if (a->tag != b->tag) return false;".to_string());
        }
        body.extend(per_field(m, ty, |f, t| {
            let eq = eq_expr(m, &format!("a->{f}"), &format!("b->{f}"), t);
            format!("if (!({eq})) return false;")
        }));
    }
    body.push("return true;".to_string());
    body
}

/// Fields in the order of their declaration, an enum by its variant first,
/// and a vector like a word in a dictionary.
fn cmp_body(m: &FirModule, ty: Ty) -> Vec<String> {
    let mut body = vec![];
    if let Some(elem) = m.tcx.vec_elem(ty) {
        body.push("for (size_t i = 0; i < a->len && i < b->len; i++) {".to_string());
        let cmp = cmp_expr(m, "a->ptr[i]", "b->ptr[i]", elem);
        body.push(format!("    int c = {cmp};"));
        body.push("    if (c != 0) return c;".to_string());
        body.push("}".to_string());
        body.push("return ferro_cmp_u64(a->len, b->len);".to_string());
        return body;
    }
    if is_enum(m, ty) {
        body.push("int c = ferro_cmp_u64(a->tag, b->tag);".to_string());
        body.push("if (c != 0) return c;".to_string());
    } else {
        body.push("int c = 0;".to_string());
    }
    body.extend(per_field(m, ty, |f, t| {
        let cmp = cmp_expr(m, &format!("a->{f}"), &format!("b->{f}"), t);
        format!("if ((c = {cmp}) != 0) return c;")
    }));
    body.push("return c;".to_string());
    body
}

/// Starts with what tells apart values that have the same parts: the
/// variant of an enum, and the length of a vector.
fn hash_body(m: &FirModule, ty: Ty) -> Vec<String> {
    let start = match m.tcx.vec_elem(ty) {
        Some(_) => "a->len",
        None if is_enum(m, ty) => "a->tag",
        None => "0",
    };
    let mut body = vec![format!("uint64_t h = ferro_hash_u64({start});")];
    if let Some(elem) = m.tcx.vec_elem(ty) {
        body.push(format!(
            "for (size_t i = 0; i < a->len; i++) h = ferro_hash_add(h, {});",
            hash_expr(m, "a->ptr[i]", elem)
        ));
    } else {
        body.extend(per_field(m, ty, |f, t| {
            let hash = hash_expr(m, &format!("a->{f}"), t);
            format!("h = ferro_hash_add(h, {hash});")
        }));
    }
    body.push("return h;".to_string());
    body
}
