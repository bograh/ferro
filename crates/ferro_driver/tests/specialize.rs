//! Runs generic code for many types, under the sanitizers.
//!
//! The programs in `tests/specialize` are generic functions over one type,
//! `T`. Each is run twice. In the first program, the type checker sees a
//! stand-in for `T`, a type of its own (or `String`, for a `T` with `==`).
//! Before lowering, the stand-in becomes a type parameter in all tables, so
//! everything from lowering on sees a generic program, which `main` uses
//! with every type of a list. In the second program, there is one copy of
//! the text for each type, written in place of `T`, and nothing is
//! generic. Both must print the same.

use std::collections::HashMap;

use ferro_codegen_c::CodegenOptions;
use ferro_diag::{Diagnostics, SourceFile, Span};
use ferro_driver::{BuildOptions, Program, Sanitize, Timings};
use ferro_fir::*;
use ferro_sema::{
    AdtDef, AdtKind, AdtTemplate, Bound, CallRes, MethodRes, ParamDef, Tables, TemplateId,
};
use ferro_syntax::Interner;
use ferro_syntax::ast::{ExprId, ExprKind, Module};

/// The types that `T` becomes, and values of each.
struct Arg {
    ty: &'static str,
    /// Function `i` of these makes value `i`.
    value: &'static str,
}

const INT: Arg = Arg {
    ty: "int",
    value: "i * 7 % 5",
};
const UNIT: Arg = Arg {
    ty: "()",
    value: "()",
};
const STRING: Arg = Arg {
    ty: "String",
    value: "name(i)",
};
const BOX: Arg = Arg {
    ty: "Box[int]",
    value: "Box.new(i)",
};
const VEC: Arg = Arg {
    ty: "Vec[String]",
    value: "vec[name(i), \"x\"]",
};
const TUPLE: Arg = Arg {
    ty: "(int, String)",
    value: "(i, name(i))",
};
const STRUCT: Arg = Arg {
    ty: "Point",
    value: "Point { x: i, name: name(i) }",
};
const SIZE: Arg = Arg {
    ty: "Size",
    value: "Size { w: i }",
};
const ENUM: Arg = Arg {
    ty: "Shape",
    value: "if i % 3 == 0 { Nothing } else { Named(name(i), Box.new(Nothing)) }",
};
const OPTION: Arg = Arg {
    ty: "Option[String]",
    value: "if i % 3 == 0 { None } else { Some(name(i)) }",
};
const FLOAT: Arg = Arg {
    ty: "f32",
    value: "(i * 7 % 5).as_f32()",
};
const CHAR: Arg = Arg {
    ty: "char",
    value: "if i % 2 == 0 { 'b' } else { 'a' }",
};
const BOOL: Arg = Arg {
    ty: "bool",
    value: "i % 2 == 0",
};
const COPY_TUPLE: Arg = Arg {
    ty: "(int, bool)",
    value: "(i, true)",
};

/// Declared in every program, for the types above.
const DECLS: &str = "
type Point struct { x: int, name: String }
type Size struct { w: int }
type Shape enum { Nothing, Named(name: String, next: Box[Shape]) }
fn name(i: int) -> String {
    var s = \"s\"
    for k in 0..i % 4 { s.push('a') }
    s
}
";

/// How many values of `T` each program gets.
const VALUES: usize = 60;

/// `src` with the word `T` replaced by `ty`.
fn with_type(src: &str, ty: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    for c in src.chars().chain(['\n']) {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        out.push_str(if word == "T" { ty } else { &word });
        word.clear();
        out.push(c);
    }
    out
}

/// `fn make<n>() -> Vec[X]`, which makes the values of type `X`.
fn maker(n: usize, a: &Arg) -> String {
    let (ty, value) = (a.ty, a.value);
    format!(
        "fn value{n}(i: int) -> {ty} {{ {value} }}
fn make{n}() -> Vec[{ty}] {{
    var v: Vec[{ty}] = Vec.new()
    for i in 0..{VALUES} {{ v.push(value{n}(i)) }}
    v
}}
"
    )
}

/// Type-checks `src`, which has no errors.
fn check(src: &str) -> (Module, Tables, Interner) {
    let file = SourceFile::new("t.fe", src);
    let mut interner = Interner::new();
    let mut diags = Diagnostics::new();
    let m = ferro_syntax::parse(&file, &mut interner, &mut diags);
    let t = ferro_sema::check(&m, &interner, &mut diags);
    let shown = ferro_driver::render_diagnostics(&diags.into_vec(), &file.into());
    assert!(!shown.contains("error["), "{shown}");
    (m, t, interner)
}

/// Replaces a type by a type parameter.
struct Generalize<'a> {
    tcx: &'a mut TyCtx,
    stand_in: Ty,
    /// The struct and enum types that have the stand-in in a field, and
    /// the templates that replace them.
    templates: HashMap<Ty, TemplateId>,
}

impl Generalize<'_> {
    /// Whether a value of type `ty` can hold the stand-in.
    fn mentions(&self, ty: Ty, seen: &mut Vec<Ty>) -> bool {
        if ty == self.stand_in {
            return true;
        }
        if seen.contains(&ty) {
            return false;
        }
        seen.push(ty);
        let inner = match self.tcx.kind(ty) {
            TyKind::Tuple(elems) => elems.clone(),
            TyKind::Ref(_, t) | TyKind::Box(t) | TyKind::Vec(t) => vec![*t],
            TyKind::Adt(id) => self.tcx.adt(*id).all_field_tys(),
            _ => vec![],
        };
        inner.into_iter().any(|t| self.mentions(t, seen))
    }

    /// Makes the templates. Each has a parameter of its own.
    fn templates(&mut self) {
        let user_types: Vec<(Ty, AdtDef)> = self
            .tcx
            .all()
            .filter_map(|ty| Some((ty, self.tcx.adt_of(ty)?.1.clone())))
            .filter(|(_, def)| def.generic.is_none())
            .filter(|(ty, _)| *ty != self.stand_in && self.mentions(*ty, &mut vec![]))
            .collect();
        self.tcx.begin_decls();
        let mut params = vec![];
        for (ty, def) in &user_types {
            let p = self.tcx.add_param(ParamDef {
                name: "T".into(),
                span: Span::default(),
                bounds: vec![],
            });
            let t = self.tcx.add_template(AdtTemplate {
                name: def.name.clone(),
                span: def.span,
                home: None,
                params: vec![p],
                kind: match def.kind {
                    AdtKind::Struct(_) => AdtKind::Struct(vec![]),
                    AdtKind::Enum(_) => AdtKind::Enum(vec![]),
                },
                builtin: None,
            });
            self.templates.insert(*ty, t);
            params.push(self.tcx.param_ty(p));
        }
        for ((ty, def), p) in user_types.into_iter().zip(params) {
            let mut kind = def.kind;
            match &mut kind {
                AdtKind::Struct(fields) => {
                    for f in fields {
                        f.ty = self.ty(f.ty, p);
                    }
                }
                AdtKind::Enum(variants) => {
                    for f in variants.iter_mut().flat_map(|v| &mut v.fields) {
                        f.ty = self.ty(f.ty, p);
                    }
                }
            }
            self.tcx.set_template_kind(self.templates[&ty], kind);
        }
        assert!(self.tcx.finish_decls().fields.is_empty());
    }

    /// `ty` with `param` in place of the stand-in.
    fn ty(&mut self, ty: Ty, param: Ty) -> Ty {
        if ty == self.stand_in {
            return param;
        }
        match self.tcx.kind(ty).clone() {
            TyKind::Tuple(elems) => {
                let elems = elems.into_iter().map(|t| self.ty(t, param)).collect();
                self.tcx.intern(TyKind::Tuple(elems))
            }
            TyKind::Ref(m, t) => {
                let t = self.ty(t, param);
                self.tcx.intern(TyKind::Ref(m, t))
            }
            TyKind::Box(t) => {
                let t = self.ty(t, param);
                self.tcx.intern(TyKind::Box(t))
            }
            TyKind::Vec(t) => {
                let t = self.ty(t, param);
                self.tcx.intern(TyKind::Vec(t))
            }
            TyKind::Adt(id) => {
                if let Some(&t) = self.templates.get(&ty) {
                    return self.tcx.instance(t, vec![param]);
                }
                match self.tcx.adt(id).generic.clone() {
                    Some((t, args)) => {
                        let args = args.into_iter().map(|t| self.ty(t, param)).collect();
                        self.tcx.instance(t, args)
                    }
                    None => ty,
                }
            }
            _ => ty,
        }
    }
}

/// Makes every function declared before the offset `end` generic, with one
/// parameter in place of the type `stand_in`.
fn make_generic(m: &Module, t: &mut Tables, stand_in: Ty, bounds: &[Bound], end: u32) {
    let old_tys: Vec<Ty> = t.tcx.all().collect();
    let mut g = Generalize {
        tcx: &mut t.tcx,
        stand_in,
        templates: HashMap::new(),
    };
    g.templates();
    let p = g.tcx.add_param(ParamDef {
        name: "T".into(),
        span: Span::default(),
        bounds: bounds.to_vec(),
    });
    let param = g.tcx.param_ty(p);
    let new: Vec<Ty> = old_tys.into_iter().map(|ty| g.ty(ty, param)).collect();
    let fix = |ty: &mut Ty| *ty = new[ty.0 as usize];
    let expr_in = |e: ExprId| m.expr(e).span.lo < end;

    for f in t.fns.iter_mut().filter(|f| f.span.lo < end) {
        f.generics = vec![p];
        f.sig.params.iter_mut().for_each(fix);
        fix(&mut f.sig.ret);
        f.owner.iter_mut().for_each(fix);
    }
    for l in t.locals.iter_mut().filter(|l| l.span.lo < end) {
        fix(&mut l.ty);
    }
    for (e, ty) in m.exprs.iter().zip(&mut t.expr_ty) {
        if e.span.lo < end {
            fix(ty);
        }
    }
    for (pat, ty) in m.pats.iter().zip(&mut t.pat_ty) {
        if pat.span.lo < end {
            fix(ty);
        }
    }
    for (e, (ty, _)) in &mut t.variant {
        if expr_in(*e) {
            fix(ty);
        }
    }
    for (e, c) in &mut t.coercions {
        if expr_in(*e) {
            fix(&mut c.to);
        }
    }
    for i in 0..m.exprs.len() as u32 {
        let e = ExprId(i);
        let callee = match &m.expr(e).kind {
            ExprKind::Call(callee, _) => match t.call_res(m, e, *callee) {
                CallRes::Fn(id) => Some(id),
                _ => None,
            },
            ExprKind::MethodCall(..) => match t.method.get(&e) {
                Some(MethodRes::Method(id) | MethodRes::Assoc(id)) => Some(*id),
                _ => None,
            },
            _ => None,
        };
        if let Some(id) = callee
            && !t.fn_info(id).generics.is_empty()
        {
            assert!(expr_in(e), "only generic code calls generic code");
            t.type_args.insert(e, vec![param]);
        }
    }
}

/// Writes the body of `main`: `run(make0())`, `run(make1())`, ...
fn write_main(m: &mut FirModule, count: usize) {
    let index = |name: &str| m.fns.iter().position(|f| f.name == name).unwrap();
    let run = index("run");
    let mut locals = vec![LocalDecl {
        ty: Ty::UNIT,
        name: None,
    }];
    let mut calls = vec![];
    for n in 0..count {
        let make = index(&format!("make{n}"));
        let values = m.fns[make].ret_ty;
        locals.push(LocalDecl {
            ty: values,
            name: None,
        });
        let local = Place::local(Local(n as u32 + 1));
        let arg = m.tcx.vec_elem(values).unwrap();
        calls.push((Callee::Fn(make, vec![]), vec![], local.clone()));
        let args = vec![Operand::Move(local)];
        calls.push((Callee::Fn(run, vec![arg]), args, Place::local(Local(0))));
    }
    let mut blocks: Vec<BasicBlock> = calls
        .into_iter()
        .enumerate()
        .map(|(i, (callee, args, dest))| BasicBlock {
            stmts: vec![],
            term: Terminator::Call {
                callee,
                args,
                dest,
                target: Some(BlockId(i as u32 + 1)),
                span: Span::default(),
            },
        })
        .collect();
    blocks.push(BasicBlock {
        stmts: vec![],
        term: Terminator::Return,
    });
    let main = m.main.unwrap();
    m.fns[main].locals = locals;
    m.fns[main].blocks = blocks;
}

/// The C for the generic program `body`, used with `args`.
fn generic_c(body: &str, stand_in: &str, bounds: &[Bound], args: &[Arg]) -> String {
    let own_type = stand_in == "T";
    let decl = if own_type {
        "type T struct { it: int }"
    } else {
        ""
    };
    let generic = format!("{decl}\n{}", with_type(body, stand_in));
    let end = generic.len() as u32;
    let makers: String = args.iter().enumerate().map(|(n, a)| maker(n, a)).collect();
    let src = format!("{generic}\n{DECLS}\n{makers}\nfn main() {{}}\n");
    let (m, mut t, interner) = check(&src);
    let ty = match stand_in {
        "String" => Ty::STRING,
        "u8" => Ty::U8,
        _ => {
            let is_t = |ty: &Ty| t.tcx.adt_of(*ty).is_some_and(|(_, d)| d.name == "T");
            t.tcx.all().find(is_t).unwrap()
        }
    };
    make_generic(&m, &mut t, ty, bounds, end);

    let mut fir = lower_module(&m, &t, &interner);
    write_main(&mut fir, args.len());
    let mut diags = Diagnostics::new();
    ferro_borrowck::check(&fir, &mut diags);
    ferro_borrowck::elaborate_drops(&mut fir);
    growth::check(&fir, &mut diags);
    assert_eq!(diags.iter().count(), 0, "{:?}", diags.into_vec());
    assert!(fir.has_generics());
    validate(&fir).unwrap();
    let fir = mono::specialize(fir).unwrap();
    assert!(!fir.has_generics());
    validate(&fir).unwrap();
    let file = SourceFile::new("t.fe", src);
    let opts = CodegenOptions {
        checked: true,
        c_file: "t.c".to_string(),
    };
    ferro_codegen_c::generate(&fir, &file.into(), &opts)
}

/// Builds `c`, runs it and returns what it prints.
fn run_c(c: &str, name: &str, sanitize: Sanitize) -> String {
    let dir = ferro_driver::temp_dir("ferro-specialize").unwrap();
    let exe = dir.join(name);
    let opts = BuildOptions {
        sanitize,
        ..Default::default()
    };
    if let Err(e) = ferro_driver::build_c(c, &exe, &opts, &mut Timings::default()) {
        panic!("{name}: {e:?}");
    }
    let output = std::process::Command::new(&exe).output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{name}: {stderr}");
    assert_eq!(stderr, "", "{name}");
    String::from_utf8(output.stdout).unwrap()
}

/// What `body` prints when `a.ty` is written in place of `T`.
fn expected(body: &str, a: &Arg, name: &str) -> String {
    let main = "fn main() { run(make0()) }\n";
    let src = format!("{}{DECLS}{}{main}", with_type(body, a.ty), maker(0, a));
    let program = Program::from(SourceFile::new("t.fe", src));
    let compiled = ferro_driver::compile_to_c(&program, false, &mut Timings::default());
    let c = compiled
        .unwrap_or_else(|d| panic!("{}", ferro_driver::render_diagnostics(&d, &program.sources)));
    run_c(&c.c, name, Sanitize::None)
}

/// Runs `body` for each type of `args`, both ways. The types are split up
/// between a few programs, which are built at the same time.
fn compare(name: &str, body: &str, stand_in: &str, bounds: &[Bound], args: &[Arg]) {
    let compare_some = |args: &[Arg]| {
        let c = generic_c(body, stand_in, bounds, args);
        let got = run_c(&c, name, Sanitize::Address);
        assert!(got.lines().count() > args.len(), "{name} prints nothing");
        let expected: String = args.iter().map(|a| expected(body, a, name)).collect();
        assert_eq!(got, expected, "{name}");
        // One copy of `run` for each type, named by a comment.
        assert_eq!(c.matches("/* run[").count(), args.len());
    };
    std::thread::scope(|s| {
        for args in args.chunks(3) {
            s.spawn(|| compare_some(args));
        }
    });
}

#[test]
fn any_type() {
    let args = [
        INT, UNIT, STRING, BOX, VEC, TUPLE, STRUCT, SIZE, ENUM, OPTION, COPY_TUPLE,
    ];
    compare("any", include_str!("specialize/any.fe"), "T", &[], &args);
}

#[test]
fn clone_bound() {
    let args = [INT, STRING, BOX, VEC, TUPLE, ENUM];
    let bounds = [Bound::Clone];
    let body = include_str!("specialize/clone.fe");
    compare("clone", body, "T", &bounds, &args);
}

#[test]
fn eq_bound() {
    let args = [INT, UNIT, STRING, FLOAT, CHAR, BOOL];
    let bounds = [Bound::Clone, Bound::Eq];
    let body = include_str!("specialize/eq.fe");
    compare("eq", body, "String", &bounds, &args);
}

#[test]
fn copy_and_ord_bounds() {
    let args = [INT, FLOAT, CHAR, BOOL];
    let bounds = [Bound::Copy, Bound::Ord, Bound::Eq];
    let body = include_str!("specialize/ord.fe");
    compare("ord", body, "u8", &bounds, &args);
}
