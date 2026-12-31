//! Human-readable FIR dump, used by tests and `ferro build --emit=fir` later.

use std::fmt::Write;

use crate::fir::*;

/// `_3`, `_3.1.0`, `_3[_4]`.
pub fn place(p: &Place) -> String {
    let mut out = format!("_{}", p.local.0);
    for proj in &p.proj {
        match proj {
            Proj::Field(i) => {
                let _ = write!(out, ".{i}");
            }
            Proj::Deref => out = format!("(*{out})"),
            Proj::VariantField { variant, field } => {
                let _ = write!(out, ".v{variant}.{field}");
            }
            Proj::Index(l) => {
                let _ = write!(out, "[_{}]", l.0);
            }
        }
    }
    out
}

fn operand(op: &Operand) -> String {
    match op {
        Operand::Copy(p) => place(p),
        Operand::Move(p) => format!("move {}", place(p)),
        Operand::Const(c, _) => match c {
            Const::Int(v) => v.to_string(),
            Const::Float(v) => format!("{v:?}"),
            Const::Bool(b) => b.to_string(),
            Const::Char(c) => format!("{c:?}"),
            Const::Unit => "()".to_string(),
        },
    }
}

fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
    match rv {
        Rvalue::Cast(op, ty) => format!("{} as {}", operand(op), m.tcx.display(*ty)),
        Rvalue::Ref(false, p) => format!("&{}", place(p)),
        Rvalue::Ref(true, p) => format!("&mut {}", place(p)),
        Rvalue::FnRef(false, p) => format!("&fn {}", place(p)),
        Rvalue::FnRef(true, p) => format!("&mut fn {}", place(p)),
        Rvalue::FnValue { func, ty, .. } => {
            format!("{} as {}", m.fns[*func].name, m.tcx.display(*ty))
        }
        Rvalue::Closure { func, env, ty, .. } => {
            let (name, ty) = (&m.fns[*func].name, m.tcx.display(*ty));
            format!("{name} with {} as {ty}", operand(env))
        }
        Rvalue::Aggregate(ty, ops) => {
            let ops: Vec<String> = ops.iter().map(operand).collect();
            format!("{} {{ {} }}", m.tcx.display(*ty), ops.join(", "))
        }
        Rvalue::Variant(ty, v, ops) => {
            let TyKind::Adt(id) = m.tcx.kind(*ty) else {
                return format!("<variant {v} of non-enum>");
            };
            let def = m.tcx.adt(*id);
            let name = format!(
                "{}.{}",
                m.tcx.display(*ty),
                def.variants()[*v as usize].name
            );
            if ops.is_empty() {
                return name;
            }
            let ops: Vec<String> = ops.iter().map(operand).collect();
            format!("{name}({})", ops.join(", "))
        }
        Rvalue::Discriminant(p) => format!("discriminant({})", place(p)),
        Rvalue::Clone(p) => format!("clone({})", place(p)),
        Rvalue::BoxNew(op) => format!("box_new({})", operand(op)),
        Rvalue::Dyn(op, ty) => format!("{} as {}", operand(op), m.tcx.display(*ty)),
        Rvalue::BoxInner(op) => format!("box_inner({})", operand(op)),
        Rvalue::Str(text) => format!("{text:?}"),
        Rvalue::Vec(ty, ops) => {
            let ops: Vec<String> = ops.iter().map(operand).collect();
            format!("{} [{}]", m.tcx.display(*ty), ops.join(", "))
        }
        Rvalue::Use(op) => operand(op),
        Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
        Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
    }
}

pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
    let mut out = String::new();
    let params: Vec<String> = (1..=f.param_count)
        .map(|i| format!("_{i}: {}", m.tcx.display(f.locals[i].ty)))
        .collect();
    let _ = writeln!(
        out,
        "fn {}({}) -> {} {{",
        f.name,
        params.join(", "),
        m.tcx.display(f.ret_ty)
    );
    for (i, l) in f.locals.iter().enumerate().skip(f.param_count + 1) {
        let name = l
            .name
            .as_ref()
            .map(|n| format!(" // {n}"))
            .unwrap_or_default();
        let _ = writeln!(out, "    let _{i}: {}{name}", m.tcx.display(l.ty));
    }
    for (i, bb) in f.blocks.iter().enumerate() {
        let _ = writeln!(out, "  bb{i}:");
        for s in &bb.stmts {
            let _ = match &s.kind {
                StatementKind::Assign(p, rv) => {
                    writeln!(out, "    {} = {}", place(p), rvalue(m, rv))
                }
                StatementKind::Consume(p) => writeln!(out, "    consume {}", place(p)),
                StatementKind::Drop { place: p, flag } => match flag {
                    None => writeln!(out, "    drop {}", place(p)),
                    Some(f) => writeln!(out, "    drop {} if _{}", place(p), f.0),
                },
            };
        }
        let term = match &bb.term {
            Terminator::Goto(t) => format!("goto bb{}", t.0),
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                format!(
                    "branch {} -> bb{}, bb{}",
                    operand(cond),
                    then_bb.0,
                    else_bb.0
                )
            }
            Terminator::Call {
                callee,
                args,
                dest,
                target,
                ..
            } => {
                let args: Vec<String> = args.iter().map(operand).collect();
                let name = match callee {
                    Callee::Fn(i, _) => m.fns[*i].name.clone(),
                    Callee::Dyn(t, n) => {
                        format!("dyn {}.{n}", m.tcx.trait_def(*t).name)
                    }
                    Callee::Value(p) => format!("({})", place(p)),
                    Callee::Op(op, ty) => format!("{op:?}[{}]", m.tcx.display(*ty)),
                    Callee::Print {
                        pieces,
                        newline,
                        stderr,
                    } => {
                        let kind = match (newline, stderr) {
                            (_, true) => "eprintln",
                            (true, false) => "println",
                            (false, false) => "print",
                        };
                        format!("{kind}[{} pieces]", pieces.len())
                    }
                    Callee::Format { pieces } => format!("format[{} pieces]", pieces.len()),
                    Callee::Panic { message } => match message {
                        PanicMessage::Format(pieces) => match pieces.as_slice() {
                            [FmtPiece::Lit(text)] => format!("panic[{text:?}]"),
                            _ => format!("panic[{} pieces]", pieces.len()),
                        },
                        PanicMessage::Assert(_) => "panic[assert]".to_string(),
                    },
                    Callee::MemSwap => "std.mem.swap".to_string(),
                    Callee::MemReplace => "std.mem.replace".to_string(),
                    Callee::MemTake => "std.mem.take".to_string(),
                    Callee::String(sm) => format!("String.{}", sm.name()),
                    Callee::Vec(vm) => format!("Vec.{}", vm.name()),
                    Callee::VecFn(vm) => format!("Vec.{}", vm.name()),
                    Callee::Rc(f) => format!("Rc.{}", f.name()),
                    Callee::ChanNew => "chan".to_string(),
                    Callee::Chan(cm, _) => format!("chan.{}", cm.name()),
                    Callee::Mutex(f, _) => format!("Mutex.{}", f.name()),
                    Callee::Select { default: false } => "select".to_string(),
                    Callee::Select { default: true } => "select_default".to_string(),
                    Callee::ReadLine => "read_line".to_string(),
                    Callee::ReadFile => "read_file".to_string(),
                    Callee::Go(GoFn::Fn(i, _)) => format!("go {}", m.fns[*i].name),
                    Callee::Go(GoFn::Value) => "go".to_string(),
                    Callee::TaskJoin => "Task.join".to_string(),
                    Callee::Time(f) => format!("std.time.{}", f.name()),
                    Callee::Process(f) => format!("std.process.{}", f.name()),
                };
                let target = target.map(|t| format!(" -> bb{}", t.0)).unwrap_or_default();
                format!("{} = {}({}){}", place(dest), name, args.join(", "), target)
            }
            Terminator::Return => "return".to_string(),
            Terminator::Unreachable => "unreachable".to_string(),
        };
        let _ = writeln!(out, "    {term}");
    }
    out.push_str("}\n");
    out
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    use super::*;
    use crate::lower_module;

    fn lower(src: &str) -> FirModule {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = ferro_sema::check(&m, &interner, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        let fir = lower_module(&m, &t, &interner);
        crate::validate(&fir).unwrap();
        fir
    }

    fn pretty(src: &str, fn_index: usize) -> String {
        let m = lower(src);
        pretty_fn(&m, &m.fns[fn_index])
    }

    #[test]
    fn straight_line_code() {
        let got = pretty(
            "fn add(a: int, b: int) -> int {\n  let c = a + b\n  c * 2\n}\nfn main() {}",
            0,
        );
        let expected = "\
fn add(_1: i64, _2: i64) -> i64 {
    let _3: i64 // c
    let _4: i64
    let _5: i64
  bb0:
    _4 = _1
    _3 = _4 + _2
    _5 = _3
    _0 = _5 * 2
    return
}
";
        assert_eq!(got, expected);
    }

    /// The functions of `src` from `first` on.
    fn all_pretty(src: &str, first: usize) -> String {
        let m = lower(src);
        let fns: Vec<String> = m.fns[first..].iter().map(|f| pretty_fn(&m, f)).collect();
        fns.join("\n")
    }

    #[test]
    fn closures_that_borrow() {
        let got = all_pretty(
            "fn run(f: &mut fn(int)) {}\nfn main() { var n = 1\n let k = 2\n let s = \"\"\n run(fn(x) { n += x + k + s.len() }) }",
            1,
        );
        let expected = "\
fn main() -> () {
    let _1: i64 // n
    let _2: i64 // k
    let _3: String // s
    let _4: &mut fn(i64)
    let _5: i64
    let _6: &String
    let _7: &mut i64
    let _8: captures(i64, &String, &mut i64)
    let _9: &mut captures(i64, &String, &mut i64)
  bb0:
    _1 = 1
    _2 = 2
    _3 = \"\"
    _5 = _2
    _6 = &_3
    _7 = &mut _1
    _8 = captures(i64, &String, &mut i64) { _5, _6, _7 }
    _9 = &mut _8
    _4 = main.closure with _9 as &mut fn(i64)
    _0 = run(_4) -> bb1
  bb1:
    drop _3
    return
}

fn main.closure(_1: &mut captures(i64, &String, &mut i64), _2: i64) -> () {
    let _3: i64
    let _4: i64
    let _5: i64
    let _6: i64
    let _7: &String
  bb0:
    _5 = _2
    _4 = _5 + (*_1).0
    _7 = &(*(*_1).1)
    _6 = String.len(_7) -> bb1
  bb1:
    _3 = _4 + _6
    (*(*_1).2) = (*(*_1).2) + _3
    _0 = ()
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn closures_that_own() {
        let got = all_pretty(
            "fn f(s: String) -> mut fn() -> int { var n = 0\n fn() { n += s.len()\n n } }\nfn main() { let g = fn(x: int) => x }",
            0,
        );
        let expected = "\
fn f(_1: String) -> mut fn() -> i64 {
    let _2: i64 // n
    let _3: String
    let _4: i64
    let _5: captures(String, i64)
  bb0:
    _2 = 0
    _3 = move _1
    _4 = move _2
    _5 = captures(String, i64) { move _3, _4 }
    _0 = f.closure with move _5 as mut fn() -> i64
    drop _5
    drop _3
    drop _1
    return
}

fn main() -> () {
    let _1: fn(i64) -> i64 // g
  bb0:
    _1 = main.closure as fn(i64) -> i64
    _0 = ()
    drop _1
    return
}

fn f.closure(_1: &mut captures(String, i64)) -> i64 {
    let _2: ()
    let _3: i64
    let _4: &String
  bb0:
    _4 = &(*_1).0
    _3 = String.len(_4) -> bb1
  bb1:
    (*_1).1 = (*_1).1 + _3
    _2 = ()
    _0 = (*_1).1
    return
}

fn main.closure(_1: i64) -> i64 {
  bb0:
    _0 = _1
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn function_values() {
        let got = pretty(
            "type H struct { cb: fn(int) -> int }\nfn f(h: &H, g: &fn(int) -> int, x: int) -> int { h.cb(g(x)) + ap(&h.cb) }\nfn ap(f: &mut fn(int) -> int) -> int { f(1) }\nfn d(x: int) -> int { x }\nfn main() { ap(d); let k = d }",
            0,
        );
        // Each function is read after the arguments of its call, and an
        // owned one is borrowed.
        let expected = "\
fn f(_1: &H, _2: &fn(i64) -> i64, _3: i64) -> i64 {
    let _4: i64
    let _5: i64
    let _6: i64
    let _7: &fn(i64) -> i64
    let _8: i64
    let _9: &mut fn(i64) -> i64
  bb0:
    _6 = _3
    _5 = (_2)(_6) -> bb1
  bb1:
    _7 = &fn (*_1).0
    _4 = (_7)(_5) -> bb2
  bb2:
    _9 = &mut fn (*_1).0
    _8 = ap(_9) -> bb3
  bb3:
    _0 = _4 + _8
    return
}
";
        assert_eq!(got, expected);
        let main = pretty(
            "fn ap(f: &mut fn(int) -> int) -> int { f(1) }\nfn d(x: int) -> int { x }\nfn main() { ap(d); let k = d }",
            2,
        );
        assert!(main.contains("= d as &mut fn(i64) -> i64\n"), "{main}");
        assert!(main.contains("_3 = d as fn(i64) -> i64\n"), "{main}");
    }

    #[test]
    fn if_else_and_calls() {
        let got = pretty(
            "fn f(x: int) -> int { if x < 0 { neg(x) } else { x } }\nfn neg(x: int) -> int { -x }\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: i64) -> i64 {
    let _2: bool
    let _3: i64
  bb0:
    _3 = _1
    _2 = _3 < 0
    branch _2 -> bb1, bb2
  bb1:
    _0 = neg(_1) -> bb4
  bb2:
    _0 = _1
    goto bb3
  bb3:
    return
  bb4:
    goto bb3
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn loops_breaks_and_short_circuit() {
        let got = pretty(
            "fn main() {\n  var i = 0\n  while i < 3 && true { i += 1 }\n  println(\"{}\", i)\n}",
            0,
        );
        let expected = "\
fn main() -> () {
    let _1: i64 // i
    let _2: ()
    let _3: bool
    let _4: bool
    let _5: i64
    let _6: ()
  bb0:
    _1 = 0
    goto bb1
  bb1:
    _5 = _1
    _4 = _5 < 3
    branch _4 -> bb4, bb5
  bb2:
    _1 = _1 + 1
    _6 = ()
    goto bb1
  bb3:
    _2 = ()
    _0 = println[1 pieces](_1) -> bb7
  bb4:
    _3 = true
    goto bb6
  bb5:
    _3 = false
    goto bb6
  bb6:
    branch _3 -> bb2, bb3
  bb7:
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn match_tests_arms_in_order() {
        let src = "type E enum { A(x: int), B }
fn f(e: E) -> int {
    match e {
        A(1) | B => 0
        A(n) if n > 5 => n
        _ => 2
    }
}
fn main() {}";
        let got = pretty(src, 0);
        let expected = "\
fn f(_1: E) -> i64 {
    let _2: u32
    let _3: bool
    let _4: bool
    let _5: u32
    let _6: bool
    let _7: u32
    let _8: bool
    let _9: i64 // n
    let _10: bool
    let _11: i64
  bb0:
    _2 = discriminant(_1)
    _3 = _2 == 0
    branch _3 -> bb5, bb4
  bb1:
    return
  bb2:
    _7 = discriminant(_1)
    _8 = _7 == 0
    branch _8 -> bb10, bb8
  bb3:
    _0 = 0
    goto bb1
  bb4:
    _5 = discriminant(_1)
    _6 = _5 == 1
    branch _6 -> bb7, bb2
  bb5:
    _4 = _1.v0.0 == 1
    branch _4 -> bb6, bb4
  bb6:
    goto bb3
  bb7:
    goto bb3
  bb8:
    _0 = 2
    goto bb1
  bb9:
    _0 = _9
    goto bb1
  bb10:
    _9 = _1.v0.0
    _11 = _9
    _10 = _11 > 5
    branch _10 -> bb9, bb8
  bb11:
    unreachable
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn tuples_and_projections() {
        let got = pretty(
            "fn main() {\n  var t = (1, (true, 2.5))\n  t.1.1 = 0.5\n  let (a, _) = t\n}",
            0,
        );
        let expected = "\
fn main() -> () {
    let _1: (i64, (bool, f64)) // t
    let _2: (bool, f64)
    let _3: ()
    let _4: i64 // a
  bb0:
    _2 = (bool, f64) { true, 2.5 }
    _1 = (i64, (bool, f64)) { 1, _2 }
    _1.1.1 = 0.5
    _3 = ()
    _4 = _1.0
    _0 = ()
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn methods_take_references_automatically() {
        let src = "type C struct { n: int }
impl C {
    fn bump(&mut self) { self.n += 1 }
    fn get(&self) -> int { self.n }
}
fn main() { var c = C { n: 0 }\n c.bump()\n let _ = c.get() }";
        let m = lower(src);
        assert_eq!(m.fns[0].name, "C.bump");
        assert_eq!(m.fns[0].symbol, "m0_bump");
        let expected = "\
fn C.bump(_1: &mut C) -> () {
  bb0:
    (*_1).0 = (*_1).0 + 1
    _0 = ()
    return
}
";
        assert_eq!(pretty_fn(&m, &m.fns[0]), expected);
        let expected = "\
fn main() -> () {
    let _1: C // c
    let _2: ()
    let _3: &mut C
    let _4: i64
    let _5: &C
  bb0:
    _1 = C { 0 }
    _3 = &mut _1
    _2 = C.bump(_3) -> bb1
  bb1:
    _5 = &_1
    _4 = C.get(_5) -> bb2
  bb2:
    _0 = ()
    return
}
";
        assert_eq!(pretty_fn(&m, &m.fns[2]), expected);
    }

    #[test]
    fn references_and_auto_deref() {
        let src = "type P struct { x: int }
impl P {
    fn get(&self) -> int { self.x }
}
fn swap(a: &mut int, b: &mut int) {
    let t = *a
    *a = *b
    *b = t
}
fn f(p: &mut P) -> int {
    match &p {
        q => q.x + q.get()
    }
}
fn main() { var x = 1\n var y = 2\n swap(&mut x, &mut y) }";
        let m = lower(src);
        let expected = "\
fn swap(_1: &mut i64, _2: &mut i64) -> () {
    let _3: i64 // t
    let _4: ()
  bb0:
    _3 = (*_1)
    (*_1) = (*_2)
    _4 = ()
    (*_2) = _3
    _0 = ()
    return
}
";
        assert_eq!(pretty_fn(&m, &m.fns[1]), expected);
        let expected = "\
fn f(_1: &mut P) -> i64 {
    let _2: &&mut P
    let _3: &&mut P // q
    let _4: i64
    let _5: i64
    let _6: &P
  bb0:
    _2 = &_1
    _3 = _2
    _4 = (*(*_3)).0
    _6 = &(*(*_3))
    _5 = P.get(_6) -> bb3
  bb1:
    return
  bb2:
    unreachable
  bb3:
    _0 = _4 + _5
    goto bb1
}
";
        assert_eq!(pretty_fn(&m, &m.fns[2]), expected);
        let expected = "\
fn main() -> () {
    let _1: i64 // x
    let _2: i64 // y
    let _3: &mut i64
    let _4: &mut i64
  bb0:
    _1 = 1
    _2 = 2
    _3 = &mut _1
    _4 = &mut _2
    _0 = swap(_3, _4) -> bb1
  bb1:
    return
}
";
        assert_eq!(pretty_fn(&m, &m.fns[3]), expected);
    }

    #[test]
    fn moves_consumes_and_clones() {
        let src = "type P struct { x: int }
fn take(p: P) {}
fn f(p: P, o: (P, int)) -> P {
    println(\"{:?}\", p)
    let q = p.clone()
    take(p)
    match o {
        (a, 1) => a
        _ => q
    }
}
fn main() {}";
        // Printing and `.clone()` only read `p`; the binding `a` is a
        // bitwise copy, and the arm that made it consumes `o`.
        let m = lower(src);
        let expected = "\
fn f(_1: P, _2: (P, i64)) -> P {
    let _3: ()
    let _4: &P
    let _5: P // q
    let _6: ()
    let _7: P
    let _8: P // a
    let _9: bool
  bb0:
    _4 = &_1
    _3 = println[1 pieces]((*_4)) -> bb1
  bb1:
    _5 = clone(_1)
    _7 = move _1
    _6 = take(move _7) -> bb2
  bb2:
    _8 = _2.0
    _9 = _2.1 == 1
    branch _9 -> bb5, bb4
  bb3:
    return
  bb4:
    _0 = move _5
    goto bb3
  bb5:
    consume _2
    _0 = move _8
    goto bb3
  bb6:
    unreachable
}
";
        assert_eq!(pretty_fn(&m, &m.fns[1]), expected);
    }

    #[test]
    fn boxes_and_drops() {
        let src = "fn f(b: Box[int], t: (Box[int], Box[int])) -> int {
    var c = Box.new(*b + 1)
    *c = 5
    c = Box.new(6)
    let (x, _) = t
    Box.into_inner(x)
}
fn main() {}";
        // Lowering drops every local that needs it at the end of its
        // scope, and the old value before an assignment; the residue `t.1`
        // is dropped before `t` is consumed. Drop elaboration (in
        // `ferro_borrowck`) later removes the drops of moved values.
        let m = lower(src);
        let expected = "\
fn f(_1: Box[i64], _2: (Box[i64], Box[i64])) -> i64 {
    let _3: Box[i64] // c
    let _4: i64
    let _5: i64
    let _6: ()
    let _7: ()
    let _8: Box[i64]
    let _9: Box[i64] // x
  bb0:
    _5 = (*_1)
    _4 = _5 + 1
    _3 = box_new(_4)
    (*_3) = 5
    _6 = ()
    _8 = box_new(6)
    drop _3
    _3 = move _8
    _7 = ()
    drop _8
    _9 = _2.0
    drop _2.1
    consume _2
    _0 = box_inner(move _9)
    drop _9
    drop _3
    drop _2
    drop _1
    return
}
";
        assert_eq!(pretty_fn(&m, &m.fns[0]), expected);
    }

    #[test]
    fn rcs() {
        let src = "fn f(r: Rc[int]) -> int {
    let s = r.clone()
    let n = *s + Rc.count(&r)
    let t = Rc.try_unwrap(r)
    n
}
fn main() {}";
        // Reading and sharing leave `r` alone; `try_unwrap` moves it.
        let m = lower(src);
        let expected = "\
fn f(_1: Rc[i64]) -> i64 {
    let _2: Rc[i64] // s
    let _3: i64 // n
    let _4: i64
    let _5: i64
    let _6: &Rc[i64]
    let _7: Result[i64, Rc[i64]] // t
    let _8: Rc[i64]
  bb0:
    _2 = clone(_1)
    _4 = (*_2)
    _6 = &_1
    _5 = Rc.count(_6) -> bb1
  bb1:
    _3 = _4 + _5
    _8 = move _1
    _7 = Rc.try_unwrap(move _8) -> bb2
  bb2:
    drop _8
    _0 = _3
    drop _7
    drop _2
    drop _1
    return
}
";
        assert_eq!(pretty_fn(&m, &m.fns[0]), expected);
    }

    #[test]
    fn coercions_and_std_mem() {
        let src = "fn read(n: &int) -> int { *n }
fn f(r: &mut Box[int], b: Box[int]) -> int {
    var c = b
    std.mem.swap(r, &mut c)
    let old = std.mem.replace(&mut c, Box.new(1))
    read(r) + read(&old)
}
fn main() {}";
        // A converted argument is a new borrow of the place it points to
        // (`&**r`, `&*old`); `std.mem` functions are calls.
        let m = lower(src);
        let expected = "\
fn f(_1: &mut Box[i64], _2: Box[i64]) -> i64 {
    let _3: Box[i64] // c
    let _4: ()
    let _5: &mut Box[i64]
    let _6: &mut Box[i64]
    let _7: Box[i64] // old
    let _8: &mut Box[i64]
    let _9: Box[i64]
    let _10: i64
    let _11: &i64
    let _12: i64
    let _13: &i64
  bb0:
    _3 = move _2
    _5 = _1
    _6 = &mut _3
    _4 = std.mem.swap(_5, _6) -> bb1
  bb1:
    _8 = &mut _3
    _9 = box_new(1)
    _7 = std.mem.replace(_8, move _9) -> bb2
  bb2:
    drop _9
    _11 = &(*(*_1))
    _10 = read(_11) -> bb3
  bb3:
    _13 = &(*_7)
    _12 = read(_13) -> bb4
  bb4:
    _0 = _10 + _12
    drop _7
    drop _3
    drop _2
    return
}
";
        assert_eq!(pretty_fn(&m, &m.fns[1]), expected);
    }

    #[test]
    fn question_mark_returns_early() {
        // The operand is moved into a temporary and tested. On `Some`, the
        // value is read out and the temporary consumed; on `None`, the
        // function returns `None`.
        let got = pretty(
            "fn f(o: Option[int]) -> Option[int] {\n  let x = o?\n  Some(x + 1)\n}\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: Option[i64]) -> Option[i64] {
    let _2: i64 // x
    let _3: Option[i64]
    let _4: u32
    let _5: bool
    let _6: i64
    let _7: i64
  bb0:
    _3 = move _1
    _4 = discriminant(_3)
    _5 = _4 == 1
    branch _5 -> bb1, bb2
  bb1:
    _2 = _3.v1.0
    consume _3
    _7 = _2
    _6 = _7 + 1
    _0 = Option[i64].Some(_6)
    return
  bb2:
    _0 = Option[i64].None
    consume _3
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn option_methods() {
        // `is_ok` borrows the receiver; `unwrap_or` moves both values in
        // and drops the one it doesn't return.
        let got = pretty(
            "fn f(r: &Result[int, bool]) -> bool { r.is_ok() }\nfn g(o: Option[Box[int]], d: Box[int]) -> Box[int] { o.unwrap_or(d) }\nfn main() {}",
            1,
        );
        let expected = "\
fn g(_1: Option[Box[i64]], _2: Box[i64]) -> Box[i64] {
    let _3: Option[Box[i64]]
    let _4: Box[i64]
    let _5: u32
    let _6: bool
  bb0:
    _3 = move _1
    _4 = move _2
    _5 = discriminant(_3)
    _6 = _5 == 1
    branch _6 -> bb1, bb2
  bb1:
    _0 = _3.v1.0
    consume _3
    drop _4
    goto bb3
  bb2:
    drop _3
    _0 = move _4
    goto bb3
  bb3:
    drop _4
    drop _3
    drop _2
    drop _1
    return
}
";
        assert_eq!(got, expected);
        let got = pretty(
            "fn f(r: &Result[int, bool]) -> bool { r.is_ok() }\nfn main() {}",
            0,
        );
        assert!(
            got.contains("_2 = discriminant((*_1))\n    _0 = _2 == 0\n"),
            "{got}"
        );
    }

    #[test]
    fn strings() {
        // Literals make new strings. Methods and `+=` are runtime calls
        // with the receiver borrowed; `+` and `==` borrow their operands,
        // so `t` isn't moved.
        let got = pretty(
            "fn f(s: &mut String, t: String) -> bool {\n  s.push('a')\n  *s += t\n  let u = \"hi\" + t\n  u.len() > 1 && u == \"x\"\n}\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: &mut String, _2: String) -> bool {
    let _3: ()
    let _4: ()
    let _5: &mut String
    let _6: &String
    let _7: ()
    let _8: String // u
    let _9: String
    let _10: &String
    let _11: bool
    let _12: i64
    let _13: &String
    let _14: &String
    let _15: String
  bb0:
    _3 = String.push(_1, 'a') -> bb1
  bb1:
    _5 = &mut (*_1)
    _6 = &_2
    _7 = String.push_str(_5, _6) -> bb2
  bb2:
    _4 = ()
    _9 = \"hi\"
    _10 = &_2
    _8 = _9 + (*_10)
    drop _9
    _13 = &_8
    _12 = String.len(_13) -> bb3
  bb3:
    _11 = _12 > 1
    branch _11 -> bb4, bb5
  bb4:
    _14 = &_8
    _15 = \"x\"
    _0 = (*_14) == _15
    drop _15
    goto bb6
  bb5:
    _0 = false
    goto bb6
  bb6:
    drop _8
    drop _2
    return
}
";
        assert_eq!(got, expected);
        // `std.mem.take` is a call, like `std.mem.replace`.
        let got = pretty(
            "fn g(o: &mut Option[String]) -> Option[String] { std.mem.take(o) }\nfn main() {}",
            0,
        );
        assert!(got.contains("_0 = std.mem.take(_1) -> bb1\n"), "{got}");
    }

    #[test]
    fn vectors() {
        // `v[i]` is a place with an `Index` projection; its index is a
        // temporary. A Copy element used as an operand is read into a
        // temporary of its own; assigning to an element drops the old one.
        let got = pretty(
            "fn f(v: &mut Vec[String], n: Vec[int], i: int) -> int {\n  v[i] = \"x\"\n  v.push(\"y\")\n  n[0] + n[i + 1]\n}\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: &mut Vec[String], _2: Vec[i64], _3: i64) -> i64 {
    let _4: ()
    let _5: i64
    let _6: String
    let _7: ()
    let _8: String
    let _9: i64
    let _10: i64
    let _11: i64
    let _12: i64
    let _13: i64
  bb0:
    _5 = _3
    _6 = \"x\"
    drop (*_1)[_5]
    (*_1)[_5] = move _6
    _4 = ()
    drop _6
    _8 = \"y\"
    _7 = Vec.push(_1, move _8) -> bb1
  bb1:
    drop _8
    _9 = 0
    _10 = _2[_9]
    _12 = _3
    _11 = _12 + 1
    _13 = _2[_11]
    _0 = _10 + _13
    drop _2
    return
}
";
        assert_eq!(got, expected);
        // Literals and `Vec.new()` build vectors; methods are calls.
        let got = pretty(
            "fn g() -> Option[int] {\n  var v: Vec[int] = Vec.new()\n  v = vec[1, 2]\n  v.pop()\n}\nfn main() {}",
            0,
        );
        let expected = "\
fn g() -> Option[i64] {
    let _1: Vec[i64] // v
    let _2: ()
    let _3: Vec[i64]
    let _4: &mut Vec[i64]
  bb0:
    _1 = Vec[i64] []
    _3 = Vec[i64] [1, 2]
    drop _1
    _1 = move _3
    _2 = ()
    drop _3
    _4 = &mut _1
    _0 = Vec.pop(_4) -> bb1
  bb1:
    drop _1
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn for_loops() {
        // A range: the bounds are computed once; the counter is stepped
        // right after the loop variable is bound, while it is below the
        // end, so it never overflows.
        let got = pretty(
            "fn f(n: u8) { for i in 1..n { g(i) } }\nfn g(i: u8) {}\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: u8) -> () {
    let _2: u8
    let _3: u8
    let _4: bool
    let _5: u8 // i
    let _6: ()
  bb0:
    _2 = 1
    _3 = _1
    goto bb1
  bb1:
    _4 = _2 < _3
    branch _4 -> bb2, bb3
  bb2:
    _5 = _2
    _2 = _2 + 1
    _6 = g(_5) -> bb4
  bb3:
    _0 = ()
    return
  bb4:
    goto bb1
}
";
        assert_eq!(got, expected);
        // A vector: the length is read once, and the loop variable is a
        // reference to the element at the counter. A temporary vector is
        // dropped after the loop.
        let got = pretty(
            "fn f(s: &String) { for c in &mut s.chars() { *c = 'x' } }\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: &String) -> () {
    let _2: Vec[char]
    let _3: &Vec[char]
    let _4: i64
    let _5: i64
    let _6: bool
    let _7: &mut char
    let _8: &mut char // c
    let _9: ()
  bb0:
    _2 = String.chars(_1) -> bb1
  bb1:
    _3 = &_2
    _4 = Vec.len(_3) -> bb2
  bb2:
    _5 = 0
    goto bb3
  bb3:
    _6 = _5 < _4
    branch _6 -> bb4, bb5
  bb4:
    _7 = &mut _2[_5]
    _8 = _7
    _5 = _5 + 1
    (*_8) = 'x'
    _9 = ()
    goto bb3
  bb5:
    drop _2
    _0 = ()
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn input_and_files() {
        // `read_line` and `read_file` are calls; the path is borrowed.
        let got = pretty(
            "fn f(p: String) -> Option[String] {\n  let _ = read_file(&p)\n  read_line()\n}\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: String) -> Option[String] {
    let _2: Result[String, String]
    let _3: &String
  bb0:
    _3 = &_1
    _2 = read_file(_3) -> bb1
  bb1:
    drop _2
    _0 = read_line() -> bb2
  bb2:
    drop _1
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn borrow_of_never() {
        // `&(return 7)` returns before anything is borrowed.
        let got = pretty(
            "fn g(x: &int) -> int { *x }\nfn f() -> int { g(&(return 7)) }\nfn main() {}",
            1,
        );
        assert!(!got.contains("= &"), "{got}");
        assert!(got.contains("_0 = 7\n"), "{got}");
    }

    #[test]
    fn loop_with_break_value() {
        let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
        let expected = "\
fn f() -> i64 {
    let _1: ()
  bb0:
    goto bb1
  bb1:
    _0 = 7
    goto bb2
  bb2:
    return
  bb3:
    goto bb1
}
";
        assert_eq!(got, expected);
    }
}
