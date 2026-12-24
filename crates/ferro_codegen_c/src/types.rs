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

use std::collections::HashSet;
use std::fmt::Write;

use ferro_fir::*;
use ferro_sema::BuiltinEnum;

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
        // `Option[i64]` is `ferro_adt3_Option`: the id tells instances apart.
        TyKind::Adt(id) => {
            format!("ferro_adt{}_{}", id.0, m.tcx.adt(*id).name)
        }
        TyKind::Param(_) => unreachable!("a type parameter in C"),
        TyKind::Ref(_, inner) | TyKind::Box(inner) | TyKind::Rc(inner) => {
            format!("{} *", c_type(m, *inner))
        }
        TyKind::String => "ferro_string".to_string(),
        TyKind::Vec(_) => format!("ferro_vec{}", type_num(ty)),
    }
}

/// The number of the type `ty` in C names. The parameters of `Option` and
/// `Result` come first in the type table but never reach C, so they don't
/// count.
fn type_num(ty: Ty) -> u32 {
    ty.0 - Ty::BUILTIN_PARAMS
}

/// The types that C code can use: all but those that mention a type
/// parameter, which exist only inside generic code.
fn c_types(m: &FirModule) -> impl Iterator<Item = Ty> {
    m.tcx.all().filter(|&ty| !m.tcx.has_param(ty))
}

/// A C identifier for a type with generated functions: its C type name
/// for a compound type, `ferro_box<id>` for a box, `ferro_rc<id>` for an
/// `Rc`.
fn type_ident(m: &FirModule, ty: Ty) -> String {
    match m.tcx.kind(ty) {
        TyKind::Box(_) => format!("ferro_box{}", type_num(ty)),
        TyKind::Rc(_) => format!("ferro_rc{}", type_num(ty)),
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

/// Types that are C structs made for the program: tuples, structs, enums
/// and vectors. A vector holds only a pointer to its elements, so it has
/// no components that must be defined first.
fn is_compound(m: &FirModule, ty: Ty) -> bool {
    matches!(
        m.tcx.kind(ty),
        TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_)
    )
}

/// Types that are a pointer to a value on the heap: boxes and `Rc`s.
fn is_heap_ptr(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Box(_) | TyKind::Rc(_))
}

/// Types whose clones are made by a generated function: compound types,
/// boxes and `Rc`s.
fn has_clone_fn(m: &FirModule, ty: Ty) -> bool {
    is_compound(m, ty) || is_heap_ptr(m, ty)
}

/// Every compound type in the program, each after the types it contains
/// (a box only points to its contents, so they can come later).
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
    for ty in c_types(m) {
        visit(m, ty, &mut seen, &mut order);
    }
    order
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

/// A C expression for a clone of the lvalue `v` of type `ty`.
pub(crate) fn clone_value(m: &FirModule, v: &str, ty: Ty) -> String {
    if has_clone_fn(m, ty) {
        format!("{}(&{v})", clone_fn(m, ty))
    } else if ty == Ty::STRING {
        format!("ferro_string_clone(&{v})")
    } else {
        v.to_string()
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

/// A C expression that is true if the lvalues `a` and `b` of type `ty`
/// are `==`, for the types that have `==` (see `contains`).
fn eq_expr(m: &FirModule, a: &str, b: &str, ty: Ty) -> Option<String> {
    match m.tcx.kind(ty) {
        TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool => {
            Some(format!("{a} == {b}"))
        }
        TyKind::Unit => Some("true".to_string()),
        TyKind::String => Some(format!("ferro_string_eq(&{a}, &{b})")),
        _ => None,
    }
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

/// The parameter declaration `p` of a function that reads a value of type
/// `ty` through a pointer, without changing it.
fn const_ptr_param(m: &FirModule, ty: Ty) -> String {
    match m.tcx.kind(ty) {
        // `const T **` would make the pointee const, not the pointer.
        TyKind::Box(_) | TyKind::Rc(_) => format!("{} const *p", c_type(m, ty)),
        _ => format!("const {} *p", c_type(m, ty)),
    }
}

/// The types of a program that need something generated for them.
pub(crate) struct GenTypes {
    /// Every compound type, each after the types it contains. They have
    /// a C definition and a `{:?}` printer.
    compound: Vec<Ty>,
    /// The boxes and `Rc`s.
    boxes: Vec<Ty>,
    /// Types with a clone function: `compound`, then `boxes`.
    cloned: Vec<Ty>,
    /// The types of `cloned` with a drop function.
    dropped: Vec<Ty>,
}

impl GenTypes {
    pub(crate) fn new(m: &FirModule) -> GenTypes {
        let compound = compound_types_in_order(m);
        let boxes: Vec<Ty> = c_types(m).filter(|&ty| is_heap_ptr(m, ty)).collect();
        let cloned: Vec<Ty> = compound.iter().chain(&boxes).copied().collect();
        let dropped = cloned
            .iter()
            .copied()
            .filter(|&ty| m.tcx.needs_drop(ty))
            .collect();
        GenTypes {
            compound,
            boxes,
            cloned,
            dropped,
        }
    }
}

/// Emits the C definitions of all compound types.
pub(crate) fn emit_types(m: &FirModule, types: &GenTypes, out: &mut String) {
    for &ty in &types.compound {
        let name = c_type(m, ty);
        let _ = writeln!(out, "typedef struct {name} {name};");
    }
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

/// Emits prototypes of the printers, clone functions and drop functions,
/// which call each other for recursive types. The functions of boxes and
/// vectors need none: nothing before their definitions calls them.
pub(crate) fn emit_helper_prototypes(m: &FirModule, types: &GenTypes, out: &mut String) {
    for &ty in &types.compound {
        let _ = writeln!(
            out,
            "static void {}(FILE *f, {} v);",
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
            const_ptr_param(m, ty)
        );
    }
    for &ty in &types.dropped {
        let _ = writeln!(out, "static void {}({} *p);", drop_fn(m, ty), c_type(m, ty));
    }
}

/// Emits the generated functions of all types.
pub(crate) fn emit_helpers(m: &FirModule, types: &GenTypes, out: &mut String) {
    for &ty in &types.boxes {
        emit_box_fns(m, ty, out);
    }
    for &ty in &types.compound {
        if m.tcx.vec_elem(ty).is_some() {
            emit_vec_fns(m, ty, out);
        }
    }
    for &ty in &types.compound {
        emit_debug_fn(m, ty, out);
    }
    for &ty in &types.cloned {
        emit_clone_fn(m, ty, out);
    }
    for &ty in &types.dropped {
        emit_drop_fn(m, ty, out);
    }
    if !types.cloned.is_empty() {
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
fn emit_vec_fns(m: &FirModule, ty: Ty, out: &mut String) {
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
        "static void {}({v} *v) {{
    size_t n = v->len;
    v->len = 0;{drop_elems}
}}",
        f("clear")
    );
    if let Some(eq) = eq_expr(m, "v->ptr[i]", "(*x)", elem) {
        let _ = writeln!(
            out,
            "static bool {}(const {v} *v, const {t} *x) {{
    for (size_t i = 0; i < v->len; i++) {{
        if ({eq}) return true;
    }}
    return false;
}}",
            f("contains")
        );
    }
}

/// The fields of a value of type `ty` (a struct, tuple or enum) that need
/// dropping, so also more than a bitwise clone. Each is the enum variant
/// it belongs to (`None` for a struct or tuple), its C lvalue through the
/// pointer `p`, and its type.
fn owned_parts(m: &FirModule, ty: Ty) -> Vec<(Option<u32>, String, Ty)> {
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
    parts.retain(|(_, _, t)| tcx.needs_drop(*t));
    parts
}

/// Adds `line(lvalue, type)` to `body` for each owned field of `ty`,
/// inside a `switch` on the tag for an enum.
fn per_part(
    m: &FirModule,
    ty: Ty,
    body: &mut Vec<String>,
    mut line: impl FnMut(&str, Ty) -> String,
) {
    let parts = owned_parts(m, ty);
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
/// and vectors with their elements. An `Rc` is shared: its copy is one
/// more handle. Everything else is copied bitwise.
fn emit_clone_fn(m: &FirModule, ty: Ty, out: &mut String) {
    let name = c_type(m, ty);
    let _ = writeln!(
        out,
        "static {name} {}({}) {{",
        clone_fn(m, ty),
        const_ptr_param(m, ty)
    );
    let mut body = vec![];
    if let TyKind::Box(inner) = *m.tcx.kind(ty) {
        let t = c_type(m, inner);
        body.push(format!("{t} *r = ferro_alloc(sizeof({t}));"));
        body.push(format!("*r = {};", clone_value(m, "(**p)", inner)));
    } else if m.tcx.rc_inner(ty).is_some() {
        body.push("++*ferro_rc_count(*p);".to_string());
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
        per_part(m, ty, &mut body, |lvalue, t| {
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

/// `ferro_drop_<ty>`: frees every box in the value at `p`. The fields of
/// a struct or tuple are dropped in declaration order; a box drops its
/// contents, then frees its memory; a vector drops its elements in order,
/// then frees its buffer. An `Rc` does what a box does once its last
/// handle is dropped.
fn emit_drop_fn(m: &FirModule, ty: Ty, out: &mut String) {
    let _ = writeln!(
        out,
        "static void {}({} *p) {{",
        drop_fn(m, ty),
        c_type(m, ty)
    );
    let mut body = vec![];
    if let TyKind::Box(inner) = *m.tcx.kind(ty) {
        if m.tcx.needs_drop(inner) {
            body.push(format!("{}(*p);", drop_fn(m, inner)));
        }
        body.push("ferro_free(*p);".to_string());
    } else if let Some(inner) = m.tcx.rc_inner(ty) {
        body.push("if (--*ferro_rc_count(*p) > 0) return;".to_string());
        if m.tcx.needs_drop(inner) {
            body.push(format!("{}(*p);", drop_fn(m, inner)));
        }
        body.push("ferro_rc_free(*p);".to_string());
    } else if let Some(elem) = m.tcx.vec_elem(ty) {
        if m.tcx.needs_drop(elem) {
            body.push(format!(
                "for (size_t i = 0; i < p->len; i++) {}(&p->ptr[i]);",
                drop_fn(m, elem)
            ));
        }
        body.push("ferro_free(p->ptr);".to_string());
    } else {
        per_part(m, ty, &mut body, |lvalue, t| {
            format!("{}(&{lvalue});", drop_fn(m, t))
        });
    }
    for line in body {
        let _ = writeln!(out, "    {line}");
    }
    out.push_str("}\n");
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
        TyKind::String => format!("ferro_write_string({stream}, {v}, {debug});"),
        TyKind::Tuple(_) | TyKind::Adt(_) | TyKind::Vec(_) => {
            format!("{}({stream}, {v});", debug_fn(m, ty))
        }
        // References, boxes and `Rc`s print what they point to, as in Rust.
        TyKind::Ref(_, inner) | TyKind::Box(inner) | TyKind::Rc(inner) => {
            write_value(m, stream, &format!("(*{v})"), *inner, debug)
        }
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
        };
        let pair = tcx.add_template(AdtTemplate {
            name: "Pair".into(),
            span: Span::default(),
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
            main: 0,
            tcx,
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
