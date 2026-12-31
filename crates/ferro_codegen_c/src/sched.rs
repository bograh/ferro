//! What a program that uses the scheduler of the runtime gets (see
//! `FirModule::uses_scheduler`): `FERRO_SCHED`, a C `main` that runs the
//! program as goroutine 0, a stack check at the start of every function,
//! and a C function for each `go`.
//!
//! A `go` becomes a struct with the arguments, which the goroutine owns,
//! and a function that unpacks it and makes the call:
//!
//! ```c
//! typedef struct ferro_go0 { ferro_string a0; int64_t a1; } ferro_go0;
//! static void ferro_go0_run(void *arg, void *result) {
//!     ferro_go0 *a = arg;
//!     *(int64_t *)result = f_count(a->a0, a->a1);
//! }
//! ```
//!
//! The runtime frees the struct when the function returns.

use std::collections::HashMap;
use std::fmt::Write;

use ferro_fir::*;

use crate::types::{c_type, drop_fn};

/// Functions whose locals may take more than this many bytes check the
/// stack with their size (`FERRO_STACK_CHECK_FRAME`).
const LARGE_FRAME: u64 = 4096;

/// The `go`s of a program, by function symbol and block.
pub(crate) struct GoSites {
    sites: HashMap<(String, usize), usize>,
}

impl GoSites {
    /// The number of the `go` that ends block `block` of `f`.
    pub(crate) fn number(&self, f: &FirFn, block: usize) -> usize {
        self.sites[&(f.symbol.clone(), block)]
    }
}

/// Emits the struct and the function of every `go` of the program.
pub(crate) fn emit_go_fns(m: &FirModule, out: &mut String) -> GoSites {
    let mut sites = HashMap::new();
    for f in &m.fns {
        for (b, bb) in f.blocks.iter().enumerate() {
            let Terminator::Call {
                callee: Callee::Go(go),
                args,
                dest,
                ..
            } = &bb.term
            else {
                continue;
            };
            let n = sites.len();
            sites.insert((f.symbol.clone(), b), n);
            let tys: Vec<Ty> = args.iter().map(|a| f.operand_ty(&m.tcx, a)).collect();
            let result = m.tcx.task_result(f.place_ty(&m.tcx, dest));
            emit_go_fn(m, n, go, &tys, result.expect("`go` gives a task"), out);
        }
    }
    if !sites.is_empty() {
        out.push('\n');
    }
    GoSites { sites }
}

/// The struct and the function of `go` number `n`, which calls `go` with
/// arguments of types `tys` and gives a `result`.
fn emit_go_fn(m: &FirModule, n: usize, go: &GoFn, tys: &[Ty], result: Ty, out: &mut String) {
    let name = format!("ferro_go{n}");
    if !tys.is_empty() {
        let fields: String = tys
            .iter()
            .enumerate()
            .map(|(i, &t)| format!(" {} a{i};", c_type(m, t)))
            .collect();
        let _ = writeln!(out, "typedef struct {name} {{{fields} }} {name};");
    }
    if m.tcx.needs_drop(result) {
        let _ = writeln!(
            out,
            "static void {name}_drop(void *r) {{ {}(({} *)r); }}",
            drop_fn(m, result),
            c_type(m, result)
        );
    }
    let _ = writeln!(out, "static void {name}_run(void *arg, void *result) {{");
    if tys.is_empty() {
        let _ = writeln!(out, "    (void)arg;");
    } else {
        let _ = writeln!(out, "    {name} *a = arg;");
    }
    let field = |i: usize| format!("a->a{i}");
    let call = match go {
        GoFn::Fn(i, _) => {
            let args: Vec<String> = (0..tys.len()).map(field).collect();
            format!("{}({})", m.fns[*i].symbol, args.join(", "))
        }
        GoFn::Value => {
            let mut args = vec![format!("{}.env", field(0))];
            args.extend((1..tys.len()).map(field));
            format!("{}.call({})", field(0), args.join(", "))
        }
    };
    let _ = writeln!(out, "    *({} *)result = {call};", c_type(m, result));
    // The function value is used up: a closure's environment is dropped.
    if let GoFn::Value = go {
        let f = field(0);
        let _ = writeln!(out, "    if ({f}.drop) {f}.drop({f}.env);");
    }
    out.push_str("}\n");
}

/// The C statement that starts `go` number `n` with the C expressions
/// `args`, and stores the task in the lvalue `dest`. `loc` is where the
/// `go` is, as a C string.
pub(crate) fn go_call(
    m: &FirModule,
    n: usize,
    args: &[String],
    result: Ty,
    dest: &str,
    loc: &str,
) -> String {
    let name = format!("ferro_go{n}");
    let drop = match m.tcx.needs_drop(result) {
        true => format!("{name}_drop"),
        false => "NULL".to_string(),
    };
    let size = format!("sizeof({})", c_type(m, result));
    if args.is_empty() {
        return format!("{dest} = ferro_go({name}_run, NULL, {size}, {drop}, {loc});");
    }
    let mut s = format!("{{ {name} *ferro_a = ferro_alloc(sizeof *ferro_a);");
    for (i, a) in args.iter().enumerate() {
        let _ = write!(s, " ferro_a->a{i} = {a};");
    }
    let _ = write!(
        s,
        " {dest} = ferro_go({name}_run, ferro_a, {size}, {drop}, {loc}); }}"
    );
    s
}

/// A size in bytes that a value of type `ty` takes at most, padding
/// included.
fn size_at_most(m: &FirModule, ty: Ty) -> u64 {
    let all = |tys: &[Ty]| tys.iter().map(|&t| size_at_most(m, t) + 8).sum::<u64>();
    match m.tcx.kind(ty) {
        TyKind::Int(_) | TyKind::Float(_) | TyKind::Char => 8,
        TyKind::Bool | TyKind::Unit | TyKind::Never | TyKind::Error => 1,
        TyKind::Ref(..) | TyKind::Box(_) | TyKind::Rc(_) | TyKind::Task(_) => 16,
        TyKind::String | TyKind::Vec(_) | TyKind::Fn { .. } | TyKind::FnRef { .. } => 24,
        TyKind::Tuple(elems) | TyKind::Env(elems) => all(elems),
        TyKind::Adt(id) => {
            let def = m.tcx.adt(*id);
            if def.is_enum() {
                let variants = def.variants().iter();
                let sizes =
                    variants.map(|v| all(&v.fields.iter().map(|f| f.ty).collect::<Vec<_>>()));
                8 + sizes.max().unwrap_or(0)
            } else {
                all(&def.all_field_tys())
            }
        }
        TyKind::Param(_) | TyKind::Dyn(_) => unreachable!("not the type of a local"),
    }
}

/// Whether the locals of `f` may take more than `LARGE_FRAME` bytes: then
/// it checks the stack with their size, and isn't inlined.
pub(crate) fn large_frame(m: &FirModule, f: &FirFn) -> bool {
    let sizes = f.locals.iter().map(|l| size_at_most(m, l.ty));
    sizes.sum::<u64>() > LARGE_FRAME
}

/// The stack check at the start of `f`, whose locals are declared before it.
/// `loc` is where `f` is declared, as a C string.
pub(crate) fn stack_check(m: &FirModule, f: &FirFn, loc: &str) -> String {
    if !large_frame(m, f) {
        return format!("FERRO_STACK_CHECK({loc});");
    }
    let sizes: Vec<String> = (0..f.locals.len())
        .map(|i| format!("sizeof(_{i})"))
        .collect();
    format!("FERRO_STACK_CHECK_FRAME({}, {loc});", sizes.join(" + "))
}

/// Adds the stack check to every C function in `helpers`, the generated
/// functions that drop, clone, compare or print values, and the others
/// that run on a goroutine's stack. They may recurse as deep as a value
/// is: a long list of boxes.
pub(crate) fn check_helpers(helpers: &str) -> String {
    let mut out = String::with_capacity(helpers.len() + helpers.len() / 8);
    for line in helpers.split_inclusive('\n') {
        out.push_str(line);
        let text = line.trim_end();
        if text.starts_with("static ") && text.ends_with(") {") {
            let name = text.split('(').next().unwrap_or_default();
            let name = name.rsplit([' ', '*']).next().unwrap_or_default();
            let what = match name {
                n if n.starts_with("ferro_drop_") || n.starts_with("ferro_free_") => "a drop",
                n if n.starts_with("ferro_clone_") => "a clone",
                n if n.starts_with("ferro_dbg_") => "printing a value",
                n if n.starts_with("ferro_eq_") || n.starts_with("ferro_cmp_") => "a comparison",
                n if n.starts_with("ferro_hash_") => "a hash",
                _ => "a function of the runtime",
            };
            let _ = writeln!(out, "    FERRO_STACK_CHECK({});", crate::c_string(what));
        }
    }
    out
}

/// The C `main` of a program that uses the scheduler: it runs the program's
/// `main`, or the test whose number in `m.tests` is its argument, as
/// goroutine 0.
pub(crate) fn emit_main(m: &FirModule, out: &mut String) {
    let start = m.main.filter(|_| m.tests.is_empty());
    if let Some(main) = start {
        let symbol = &m.fns[main].symbol;
        let _ = writeln!(out, "static void ferro_main(void) {{\n    {symbol}();\n}}");
        out.push_str("int main(void) {\n    return ferro_sched_main(ferro_main);\n}\n");
        return;
    }
    out.push_str("#include <stdlib.h>\n");
    out.push_str("static int ferro_test_number;\n");
    out.push_str("static void ferro_run_test(void) {\n");
    out.push_str("    switch (ferro_test_number) {\n");
    for (i, &test) in m.tests.iter().enumerate() {
        let _ = writeln!(out, "    case {i}: {}(); break;", m.fns[test].symbol);
    }
    out.push_str("    }\n}\n");
    out.push_str("int main(int argc, char **argv) {\n");
    // See `emit_main` in lib.rs.
    out.push_str("    setvbuf(stdout, NULL, _IOLBF, BUFSIZ);\n");
    out.push_str("    ferro_test_number = argc == 2 ? atoi(argv[1]) : -1;\n");
    let _ = writeln!(
        out,
        "    if (ferro_test_number < 0 || ferro_test_number >= {}) return 2;",
        m.tests.len()
    );
    out.push_str("    return ferro_sched_main(ferro_run_test);\n}\n");
}
