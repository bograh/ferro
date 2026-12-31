//! `dyn` types in C.
//!
//! A `Box[dyn T]`, `Rc[dyn T]`, `&dyn T` and `&mut dyn T` are all one struct,
//! `{ void *data; const vt *vt; }`: the pointer that the box, `Rc` or
//! reference was before it became one, and the table of the type of the
//! value. The table has its drop and `{:?}`, and the methods of the trait.
//!
//! The functions in a table take a `void *`. Each is a small function of its
//! own that calls the one for the type: C doesn't allow calling a function
//! through a pointer of another type.
//!
//! A value behind a `dyn` type has no lvalue, since C doesn't know its type.
//! What stands for `*b` is the struct `b` itself (see `contents`).

use std::collections::BTreeSet;
use std::fmt::Write;

use ferro_fir::*;

use crate::ops::hash_value;
use crate::types::{c_type, c_types, drop_fn, type_num, user_string, write_value};

/// The C type of a pointer to the `dyn` type `d`.
pub(crate) fn dyn_type(d: Ty) -> String {
    format!("ferro_dyn{}", type_num(d))
}

/// The C type of a table for the `dyn` type `d`.
fn table_type(d: Ty) -> String {
    format!("ferro_vt{}", type_num(d))
}

/// The start of the C names for a value of type `ty` as the `dyn` type `d`,
/// and the name of its table.
fn table(d: Ty, ty: Ty) -> String {
    format!("{}_{}", table_type(d), type_num(ty))
}

/// The C lvalue of what `v`, a pointer to a `ty`, points to.
pub(crate) fn contents(m: &FirModule, v: &str, ty: Ty) -> String {
    match m.tcx.dyn_of(ty) {
        Some(_) => v.to_string(),
        None => format!("(*{v})"),
    }
}

/// A C expression for `v`, a pointer to a `held`, as the type `ty`, a pointer
/// to a `dyn` type.
pub(crate) fn dyn_value(m: &FirModule, v: &str, held: Ty, ty: Ty) -> String {
    let d = m.tcx.dyn_inside(ty).expect("checked by validate");
    format!("(({}){{ {v}, &{} }})", dyn_type(d), table(d, held))
}

/// The members of a table that call something for the value, after `drop`
/// and `debug`: the name of each, its return type and the types of its
/// parameters after the value.
fn members(m: &FirModule, d: Ty) -> Vec<(String, String, Vec<Ty>)> {
    match m.tcx.dyn_of(d).expect("a `dyn` type") {
        Bound::Display => vec![("text".to_string(), "ferro_string".to_string(), vec![])],
        Bound::Hash => vec![("hash".to_string(), "uint64_t".to_string(), vec![])],
        // A trait without methods has no signatures.
        Bound::User(t) => m
            .dyn_sigs
            .get(&t)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(n, sig)| (method(n), c_type(m, sig.ret), sig.params.clone()))
            .collect(),
        Bound::Copy | Bound::Clone | Bound::Eq | Bound::Ord | Bound::Drop => {
            unreachable!("a trait that can't be used with `dyn`")
        }
    }
}

/// The member of a table for the method `n` of its trait.
pub(crate) fn method(n: usize) -> String {
    format!("m{n}")
}

/// Emits the C types for every `dyn` type of the program. The tables only
/// mention the types of parameters, so those can be defined later.
pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
    for d in c_types(m).filter(|&ty| m.tcx.dyn_of(ty).is_some()) {
        let (name, vt) = (dyn_type(d), table_type(d));
        let _ = writeln!(out, "typedef struct {vt} {vt};");
        let _ = writeln!(
            out,
            "typedef struct {name} {{\n    void *data;\n    const {vt} *vt;\n}} {name};"
        );
        let _ = writeln!(out, "struct {vt} {{");
        // Null if there is nothing to do.
        let _ = writeln!(out, "    void (*drop)(void *p);");
        let _ = writeln!(out, "    void (*debug)(ferro_buf *f, void *p);");
        for (member, ret, params) in members(m, d) {
            let params: String = params
                .iter()
                .map(|&p| format!(", {}", c_type(m, p)))
                .collect();
            let _ = writeln!(out, "    {ret} (*{member})(void *p{params});");
        }
        let _ = writeln!(out, "}};");
    }
}

/// Emits the table, and the functions in it, for each type that becomes a
/// `dyn` type.
pub(crate) fn emit_tables(m: &FirModule, out: &mut String) {
    let mut used = BTreeSet::new();
    for f in &m.fns {
        for s in f.blocks.iter().flat_map(|bb| &bb.stmts) {
            if let StatementKind::Assign(_, Rvalue::Dyn(value, ty)) = &s.kind {
                let held = m.tcx.deref_target(f.operand_ty(&m.tcx, value));
                let d = m.tcx.dyn_inside(*ty).expect("checked by validate");
                used.insert((d, held.expect("checked by validate")));
            }
        }
    }
    for (d, held) in used {
        emit_table(m, d, held, out);
    }
}

fn emit_table(m: &FirModule, d: Ty, held: Ty, out: &mut String) {
    let name = table(d, held);
    // `v` can be unused: there is nothing to say about a `()`.
    let value = format!("{} *v = p;\n    (void)v;", c_type(m, held));
    let mut entries = vec![];
    if m.tcx.needs_drop(held) {
        let _ = writeln!(
            out,
            "static void {name}_drop(void *p) {{\n    {}(p);\n}}",
            drop_fn(m, held)
        );
        entries.push(format!("{name}_drop"));
    } else {
        entries.push("NULL".to_string());
    }
    let _ = writeln!(
        out,
        "static void {name}_debug(ferro_buf *f, void *p) {{\n    {value}\n    {}\n}}",
        write_value(m, "f", "(*v)", held, true)
    );
    entries.push(format!("{name}_debug"));
    let fns = match m.tcx.dyn_of(d) {
        Some(Bound::User(t)) => m.dyn_fns.get(&(t, held)),
        _ => None,
    };
    for (n, (member, ret, params)) in members(m, d).into_iter().enumerate() {
        let body = match (m.tcx.dyn_of(d), fns) {
            (Some(Bound::Display), _) => match user_string(m, "(*v)", held) {
                Some(text) => format!("{value}\n    return {text};"),
                None => format!(
                    "{value}\n    ferro_buf b;\n    ferro_buf_init(&b);\n    {}\n    return ferro_buf_string(&b);",
                    write_value(m, "&b", "(*v)", held, false)
                ),
            },
            (Some(Bound::Hash), _) => {
                format!("{value}\n    return {};", hash_value(m, "v", held))
            }
            (_, fns) => {
                let f = &m.fns[fns.expect("made by `specialize`")[n]];
                let args: String = (0..params.len()).map(|i| format!(", a{i}")).collect();
                format!("return {}(p{args});", f.symbol)
            }
        };
        let params: String = params
            .iter()
            .enumerate()
            .map(|(i, &ty)| format!(", {} a{i}", c_type(m, ty)))
            .collect();
        let _ = writeln!(
            out,
            "static {ret} {name}_{member}(void *p{params}) {{\n    {body}\n}}"
        );
        entries.push(format!("{name}_{member}"));
    }
    let _ = writeln!(
        out,
        "static const {} {name} = {{ {} }};",
        table_type(d),
        entries.join(", ")
    );
}
