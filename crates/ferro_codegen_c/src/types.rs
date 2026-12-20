//! C representations of Ferro types: type names, type definitions for
//! compound types, and the generated `{:?}` printers.

use std::collections::HashSet;
use std::fmt::Write;

use ferro_fir::*;

/// The C type that represents `ty`.
pub(crate) fn c_type(m: &FirModule, ty: Ty) -> String {
    match m.tcx.kind(ty) {
        TyKind::Int(it) => int_c_type(*it).to_string(),
        TyKind::Float(FloatTy::F32) => "float".to_string(),
        TyKind::Float(FloatTy::F64) => "double".to_string(),
        TyKind::Bool => "bool".to_string(),
        TyKind::Char => "uint32_t".to_string(),
        TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit".to_string(),
        TyKind::Tuple(_) => format!("ferro_tup{}", ty.0),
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

/// The C member name of field `i` of a value of type `ty`.
pub(crate) fn field_name(_m: &FirModule, _ty: Ty, i: u32) -> String {
    format!("f{i}")
}

/// The compound types (those needing a C definition) that `ty` contains
/// directly, i.e. that must be defined before it.
fn components(m: &FirModule, ty: Ty) -> Vec<Ty> {
    match m.tcx.kind(ty) {
        TyKind::Tuple(elems) => elems.clone(),
        _ => vec![],
    }
}

fn is_compound(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Tuple(_))
}

/// Every compound type in the program, each after the types it contains.
fn compound_types_in_order(m: &FirModule) -> Vec<Ty> {
    fn visit(m: &FirModule, ty: Ty, seen: &mut HashSet<Ty>, order: &mut Vec<Ty>) {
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
    for ty in m.tcx.all() {
        visit(m, ty, &mut seen, &mut order);
    }
    order
}

/// The name of the generated `{:?}` printer for a compound type.
fn debug_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_dbg_{}", c_type(m, ty))
}

/// Emits the C definitions of all compound types and their `{:?}`
/// printers.
pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
    let order = compound_types_in_order(m);
    for &ty in &order {
        let name = c_type(m, ty);
        let _ = writeln!(out, "typedef struct {name} {{");
        for (i, c) in components(m, ty).into_iter().enumerate() {
            let _ = writeln!(out, "    {} {};", c_type(m, c), field_name(m, ty, i as u32));
        }
        let _ = writeln!(out, "}} {name};");
    }
    for &ty in &order {
        let _ = writeln!(
            out,
            "static void {}(FILE *f, {} v);",
            debug_fn(m, ty),
            c_type(m, ty)
        );
    }
    for &ty in &order {
        emit_debug_fn(m, ty, out);
    }
    if !order.is_empty() {
        out.push('\n');
    }
}

fn write_lit(stream: &str, s: &str) -> String {
    format!(
        "ferro_write_str({stream}, {}, {});",
        crate::c_string(s),
        s.len()
    )
}

fn emit_debug_fn(m: &FirModule, ty: Ty, out: &mut String) {
    let _ = writeln!(
        out,
        "static void {}(FILE *f, {} v) {{",
        debug_fn(m, ty),
        c_type(m, ty)
    );
    let mut body = vec![];
    match m.tcx.kind(ty) {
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
        _ => unreachable!("not a compound type"),
    }
    for line in body {
        let _ = writeln!(out, "    {line}");
    }
    out.push_str("}\n");
}

/// A C statement that prints the C expression `v` of type `ty` to
/// `stream`, with `{}` (`debug: false`) or `{:?}` formatting.
pub(crate) fn write_value(m: &FirModule, stream: &str, v: &str, ty: Ty, debug: bool) -> String {
    match m.tcx.kind(ty) {
        TyKind::Int(it) if it.signed() => format!("ferro_write_i64({stream}, (int64_t){v});"),
        TyKind::Int(_) => format!("ferro_write_u64({stream}, (uint64_t){v});"),
        TyKind::Float(FloatTy::F64) => format!("ferro_write_f64({stream}, {v}, {debug});"),
        TyKind::Float(FloatTy::F32) => format!("ferro_write_f32({stream}, {v}, {debug});"),
        TyKind::Char => format!("ferro_write_char({stream}, {v}, {debug});"),
        TyKind::Bool => format!("ferro_write_bool({stream}, {v});"),
        TyKind::Unit | TyKind::Never | TyKind::Error => write_lit(stream, "()"),
        TyKind::Tuple(_) => format!("{}({stream}, {v});", debug_fn(m, ty)),
    }
}
