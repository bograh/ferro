//! C representations of Ferro types: type names, type definitions for
//! compound types, and the generated `{:?}` printers and `.clone()`
//! functions.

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
        TyKind::Adt(id) => format!("ferro_adt{}_{}", id.0, m.tcx.adt(*id).name),
        TyKind::Ref(_, inner) => format!("{} *", c_type(m, *inner)),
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

fn is_compound(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Tuple(_) | TyKind::Adt(_))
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

/// The name of the generated `.clone()` function for a compound type.
fn clone_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_clone_{}", c_type(m, ty))
}

/// A C expression for a clone of the lvalue `v` of type `ty`.
pub(crate) fn clone_value(m: &FirModule, v: &str, ty: Ty) -> String {
    if is_compound(m, ty) {
        format!("{}(&{v})", clone_fn(m, ty))
    } else {
        v.to_string()
    }
}

/// Emits the C definitions of all compound types, their `{:?}` printers
/// and their `.clone()` functions.
pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
    let order = compound_types_in_order(m);
    for &ty in &order {
        let name = c_type(m, ty);
        let _ = writeln!(out, "typedef struct {name} {{");
        if let Some(def) = enum_def(m, ty) {
            emit_enum_body(m, def, out);
            let _ = writeln!(out, "}} {name};");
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
    for &ty in &order {
        // No compound type owns memory yet, so a clone is a bitwise copy.
        let name = c_type(m, ty);
        let _ = writeln!(
            out,
            "static {name} {}(const {name} *p) {{\n    return *p;\n}}",
            clone_fn(m, ty)
        );
    }
    if !order.is_empty() {
        out.push('\n');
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
        TyKind::Tuple(_) | TyKind::Adt(_) => format!("{}({stream}, {v});", debug_fn(m, ty)),
        // References print what they point to, as in Rust.
        TyKind::Ref(_, inner) => write_value(m, stream, &format!("(*{v})"), *inner, debug),
    }
}
