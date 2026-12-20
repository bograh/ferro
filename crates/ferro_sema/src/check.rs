use std::collections::HashMap;

use ferro_diag::{Diagnostic, Diagnostics, Span};
use ferro_syntax::ast::*;
use ferro_syntax::{Interner, Symbol};

use crate::format::parse_format;
use crate::{
    Builtin, FmtPiece, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Res, Tables, Ty,
};

pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
    check_with(module, interner, diags, true)
}

/// Like [`check`]; `require_main` controls the "no `main` function" check
/// (skipped when parse errors may have dropped `main`).
pub fn check_with(
    module: &Module,
    interner: &Interner,
    diags: &mut Diagnostics,
    require_main: bool,
) -> Tables {
    let mut cx = Checker {
        m: module,
        interner,
        diags,
        t: Tables {
            expr_ty: vec![Ty::ERROR; module.exprs.len()],
            pat_ty: vec![Ty::ERROR; module.pats.len()],
            ..Tables::default()
        },
        fn_by_name: HashMap::new(),
        scopes: vec![],
        ret_ty: Ty::UNIT,
        loops: vec![],
    };
    cx.collect_fns();
    if require_main {
        cx.check_main();
    }
    for i in 0..cx.t.fns.len() {
        cx.check_fn(FnId(i as u32));
    }
    cx.t
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopKind {
    While,
    Loop,
}

struct LoopCx {
    kind: LoopKind,
    break_ty: Option<Ty>,
}

struct Checker<'a> {
    m: &'a Module,
    interner: &'a Interner,
    diags: &'a mut Diagnostics,
    t: Tables,
    fn_by_name: HashMap<Symbol, FnId>,
    scopes: Vec<HashMap<Symbol, LocalId>>,
    ret_ty: Ty,
    loops: Vec<LoopCx>,
}

impl Checker<'_> {
    fn name(&self, sym: Symbol) -> &str {
        self.interner.get(sym)
    }

    fn err(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    fn span(&self, e: ExprId) -> Span {
        self.m.expr(e).span
    }

    // ----- items ---------------------------------------------------------

    fn resolve_type(&mut self, t: &TypeExpr) -> Ty {
        match t.kind {
            TypeExprKind::Unit => Ty::UNIT,
            TypeExprKind::Named(sym) => match self.name(sym) {
                "int" | "i64" => Ty::INT,
                "bool" => Ty::BOOL,
                other => {
                    let msg = format!("cannot find type `{other}` in this scope");
                    self.err(Diagnostic::error("E0204", msg).primary(t.span, "not found"));
                    Ty::ERROR
                }
            },
        }
    }

    fn new_local(&mut self, name: Ident, ty: Ty, mutable: bool) -> LocalId {
        let id = LocalId(self.t.locals.len() as u32);
        self.t.locals.push(LocalInfo {
            name: name.sym,
            ty,
            mutable,
            span: name.span,
        });
        id
    }

    fn ty_name(&self, ty: Ty) -> String {
        self.t.tcx.display(ty)
    }

    fn collect_fns(&mut self) {
        for (i, item) in self.m.items.iter().enumerate() {
            let Item::Fn(f) = item;
            self.collect_fn(f, FnSource::Item(i));
        }
    }

    fn collect_fn(&mut self, f: &FnDecl, source: FnSource) {
        let params: Vec<Ty> = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
        let ret = f
            .ret
            .as_ref()
            .map(|t| self.resolve_type(t))
            .unwrap_or(Ty::UNIT);
        let param_locals = f
            .params
            .iter()
            .zip(&params)
            .map(|(p, &ty)| self.new_local(p.name, ty, false))
            .collect();
        for (j, p) in f.params.iter().enumerate() {
            if let Some(first) = f.params[..j].iter().find(|q| q.name.sym == p.name.sym) {
                let msg = format!(
                    "identifier `{}` is bound more than once in this parameter list",
                    self.name(p.name.sym)
                );
                self.err(
                    Diagnostic::error("E0206", msg)
                        .primary(p.name.span, "bound again here")
                        .secondary(first.name.span, "first bound here"),
                );
            }
        }
        let id = FnId(self.t.fns.len() as u32);
        if let Some(&prev) = self.fn_by_name.get(&f.name.sym) {
            let prev_span = self.t.fns[prev.0 as usize].span;
            let msg = format!(
                "the function `{}` is defined multiple times",
                self.name(f.name.sym)
            );
            self.err(
                Diagnostic::error("E0212", msg)
                    .primary(f.name.span, "redefined here")
                    .secondary(prev_span, "first defined here"),
            );
        } else {
            self.fn_by_name.insert(f.name.sym, id);
        }
        self.t.fns.push(FnInfo {
            name: f.name.sym,
            sig: FnSig { params, ret },
            params: param_locals,
            source,
            span: f.name.span,
        });
    }

    fn check_main(&mut self) {
        let main = self
            .fn_by_name
            .iter()
            .find(|(s, _)| self.interner.get(**s) == "main")
            .map(|(_, &id)| id);
        let Some(id) = main else {
            self.err(
                Diagnostic::error("E0211", "no `main` function found")
                    .hint("add `fn main() { ... }`"),
            );
            return;
        };
        let info = &self.t.fns[id.0 as usize];
        if !info.sig.params.is_empty() || !matches!(info.sig.ret, Ty::UNIT | Ty::ERROR) {
            let span = info.span;
            self.err(
                Diagnostic::error("E0211", "`main` must take no parameters and return `()`")
                    .primary(span, "invalid `main` signature"),
            );
        }
        self.t.main_fn = Some(id);
    }

    fn check_fn(&mut self, id: FnId) {
        let info = self.t.fns[id.0 as usize].clone();
        let f = info.source.decl(self.m);
        self.ret_ty = info.sig.ret;
        let mut scope = HashMap::new();
        for local in &info.params {
            scope.insert(self.t.local(*local).name, *local);
        }
        self.scopes = vec![scope];
        let body_ty = self.block(&f.body);
        let span = f.body.tail.map(|t| self.span(t)).unwrap_or(f.body.span);
        self.coerce(body_ty, info.sig.ret, span);
    }

    // ----- helpers -------------------------------------------------------

    /// Checks that a value of type `found` can be used where `expected` is
    /// required, reporting E0202 if not. `Never` and `Error` fit anywhere.
    fn coerce(&mut self, found: Ty, expected: Ty, span: Span) -> bool {
        if found == expected || matches!(found, Ty::NEVER | Ty::ERROR) || expected == Ty::ERROR {
            return true;
        }
        let msg = format!(
            "expected `{}`, found `{}`",
            self.ty_name(expected),
            self.ty_name(found)
        );
        self.err(Diagnostic::error("E0202", "mismatched types").primary(span, msg));
        false
    }

    /// Joins two branch/break types. `Never` and `Error` are absorbed by the
    /// other side; two concrete types must agree (E0202 at `span` otherwise).
    fn join(&mut self, cur: Ty, new: Ty, span: Span) -> Ty {
        if matches!(cur, Ty::NEVER | Ty::ERROR) {
            new
        } else if matches!(new, Ty::NEVER | Ty::ERROR) {
            cur
        } else {
            self.coerce(new, cur, span);
            cur
        }
    }

    fn expect(&mut self, e: ExprId, expected: Ty) -> Ty {
        let ty = self.expr(e);
        let span = self.span(e);
        self.coerce(ty, expected, span);
        ty
    }

    fn lookup(&self, sym: Symbol) -> Option<Res> {
        for scope in self.scopes.iter().rev() {
            if let Some(&l) = scope.get(&sym) {
                return Some(Res::Local(l));
            }
        }
        if let Some(&f) = self.fn_by_name.get(&sym) {
            return Some(Res::Fn(f));
        }
        Some(Res::Builtin(match self.name(sym) {
            "print" => Builtin::Print,
            "println" => Builtin::Println,
            "eprintln" => Builtin::Eprintln,
            "panic" => Builtin::Panic,
            _ => return None,
        }))
    }

    // ----- blocks and expressions ----------------------------------------

    fn block(&mut self, b: &Block) -> Ty {
        self.scopes.push(HashMap::new());
        let mut diverges = false;
        for stmt in &b.stmts {
            match stmt {
                Stmt::Let {
                    pat,
                    mutable,
                    ty,
                    init,
                    ..
                } => {
                    let init_ty = self.expr(*init);
                    let local_ty = match ty {
                        Some(t) => {
                            let ann = self.resolve_type(t);
                            let span = self.span(*init);
                            self.coerce(init_ty, ann, span);
                            ann
                        }
                        None => init_ty,
                    };
                    if init_ty == Ty::NEVER {
                        diverges = true;
                    }
                    self.bind_pat(*pat, local_ty, *mutable);
                }
                Stmt::Expr(e) => {
                    if self.expr(*e) == Ty::NEVER {
                        diverges = true;
                    }
                }
            }
        }
        let ty = match b.tail {
            Some(t) => self.expr(t),
            None if diverges => Ty::NEVER,
            None => Ty::UNIT,
        };
        self.scopes.pop();
        ty
    }

    /// Checks an irrefutable pattern against `ty` and brings its bindings
    /// into the innermost scope.
    fn bind_pat(&mut self, p: PatId, ty: Ty, mutable: bool) {
        self.t.pat_ty[p.0 as usize] = ty;
        match &self.m.pat(p).kind {
            PatKind::Wild => {}
            PatKind::Binding(name) => {
                let local = self.new_local(*name, ty, mutable);
                self.t.pat_local.insert(p, local);
                self.scopes.last_mut().unwrap().insert(name.sym, local);
            }
        }
    }

    fn expr(&mut self, e: ExprId) -> Ty {
        let ty = self.expr_inner(e);
        self.t.expr_ty[e.0 as usize] = ty;
        ty
    }

    fn unsupported(&mut self, e: ExprId, what: &str) -> Ty {
        let span = self.span(e);
        self.err(
            Diagnostic::error("E0299", format!("{what} are not supported yet"))
                .primary(span, "not supported in this version of ferro"),
        );
        Ty::ERROR
    }

    fn expr_inner(&mut self, e: ExprId) -> Ty {
        let span = self.span(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(v) => {
                if *v > i64::MAX as u64 {
                    self.err(
                        Diagnostic::error("E0205", "integer literal is out of range for `i64`")
                            .primary(span, format!("the maximum is {}", i64::MAX)),
                    );
                }
                Ty::INT
            }
            ExprKind::Float(_) => self.unsupported(e, "float values"),
            ExprKind::Char(_) => self.unsupported(e, "char values"),
            ExprKind::Str(_) => self.unsupported(e, "string values outside of `println`"),
            ExprKind::Bool(_) => Ty::BOOL,
            ExprKind::Unit => Ty::UNIT,
            ExprKind::Name(sym) => self.name_expr(e, *sym),
            ExprKind::Unary(op, a) => match op {
                UnOp::Neg => {
                    self.expect(*a, Ty::INT);
                    Ty::INT
                }
                UnOp::Not => {
                    let ty = self.expr(*a);
                    if !matches!(ty, Ty::INT | Ty::BOOL | Ty::ERROR | Ty::NEVER) {
                        let msg = format!("expected `i64` or `bool`, found `{}`", self.ty_name(ty));
                        self.err(
                            Diagnostic::error("E0202", "mismatched types")
                                .primary(self.span(*a), msg),
                        );
                        return Ty::ERROR;
                    }
                    if ty == Ty::NEVER { Ty::BOOL } else { ty }
                }
            },
            ExprKind::Binary(op, a, b) => self.binary(*op, *a, *b),
            ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
            ExprKind::Call(callee, args) => self.call(e, *callee, args),
            ExprKind::If(cond, then, els) => {
                self.expect(*cond, Ty::BOOL);
                let then_ty = self.block(then);
                match els {
                    Some(els) => {
                        let else_ty = self.expr(*els);
                        let span = self.span(*els);
                        self.join(then_ty, else_ty, span)
                    }
                    None => {
                        let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
                        self.coerce(then_ty, Ty::UNIT, span);
                        Ty::UNIT
                    }
                }
            }
            ExprKind::While(cond, body) => {
                self.expect(*cond, Ty::BOOL);
                self.loops.push(LoopCx {
                    kind: LoopKind::While,
                    break_ty: None,
                });
                let ty = self.block(body);
                self.loops.pop();
                self.coerce(ty, Ty::UNIT, body.span);
                Ty::UNIT
            }
            ExprKind::Loop(body) => {
                self.loops.push(LoopCx {
                    kind: LoopKind::Loop,
                    break_ty: None,
                });
                let ty = self.block(body);
                let cx = self.loops.pop().unwrap();
                self.coerce(ty, Ty::UNIT, body.span);
                cx.break_ty.unwrap_or(Ty::NEVER)
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Break(value) => {
                let value_ty = value.map(|v| self.expr(v)).unwrap_or(Ty::UNIT);
                let Some(cx) = self.loops.last() else {
                    self.err(
                        Diagnostic::error("E0209", "`break` outside of a loop").primary(span, ""),
                    );
                    return Ty::NEVER;
                };
                if value.is_some() && cx.kind == LoopKind::While {
                    self.err(
                        Diagnostic::error(
                            "E0210",
                            "`break` with a value is only allowed inside `loop`",
                        )
                        .primary(span, "cannot break with a value from `while`"),
                    );
                    return Ty::NEVER;
                }
                let cur = cx.break_ty.unwrap_or(Ty::NEVER);
                let joined = self.join(cur, value_ty, span);
                if !matches!(joined, Ty::NEVER | Ty::ERROR) {
                    self.loops.last_mut().unwrap().break_ty = Some(joined);
                }
                Ty::NEVER
            }
            ExprKind::Continue => {
                if self.loops.is_empty() {
                    self.err(
                        Diagnostic::error("E0209", "`continue` outside of a loop")
                            .primary(span, ""),
                    );
                }
                Ty::NEVER
            }
            ExprKind::Return(value) => {
                let ty = value.map(|v| self.expr(v)).unwrap_or(Ty::UNIT);
                let span = value.map(|v| self.span(v)).unwrap_or(span);
                self.coerce(ty, self.ret_ty, span);
                Ty::NEVER
            }
            ExprKind::Error => Ty::ERROR,
        }
    }

    fn name_expr(&mut self, e: ExprId, sym: Symbol) -> Ty {
        let span = self.span(e);
        match self.lookup(sym) {
            Some(Res::Local(l)) => {
                self.t.res.insert(e, Res::Local(l));
                self.t.local(l).ty
            }
            Some(_) => {
                let msg = format!(
                    "`{}` is a function and cannot be used as a value yet",
                    self.name(sym)
                );
                self.err(
                    Diagnostic::error("E0207", msg)
                        .primary(span, "")
                        .hint("did you mean to call it?"),
                );
                Ty::ERROR
            }
            None => {
                let msg = format!("cannot find value `{}` in this scope", self.name(sym));
                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
                Ty::ERROR
            }
        }
    }

    fn binary(&mut self, op: BinOp, a: ExprId, b: ExprId) -> Ty {
        use BinOp::*;
        match op {
            Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor | Shl | Shr => {
                self.expect(a, Ty::INT);
                self.expect(b, Ty::INT);
                Ty::INT
            }
            And | Or => {
                self.expect(a, Ty::BOOL);
                self.expect(b, Ty::BOOL);
                Ty::BOOL
            }
            Eq | Ne => {
                let lt = self.expr(a);
                let lt = if lt == Ty::NEVER { Ty::ERROR } else { lt };
                self.expect(b, lt);
                Ty::BOOL
            }
            Lt | Le | Gt | Ge => {
                self.expect(a, Ty::INT);
                self.expect(b, Ty::INT);
                Ty::BOOL
            }
        }
    }

    fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
        let lhs_span = self.span(lhs);
        let ExprKind::Name(sym) = self.m.expr(lhs).kind else {
            self.expr(rhs);
            self.err(
                Diagnostic::error("E0213", "invalid left-hand side of assignment")
                    .primary(lhs_span, "cannot assign to this expression"),
            );
            return Ty::UNIT;
        };
        let lhs_ty = self.name_expr(lhs, sym);
        self.t.expr_ty[lhs.0 as usize] = lhs_ty;
        if let Some(Res::Local(l)) = self.t.res.get(&lhs).copied() {
            let info = self.t.local(l).clone();
            if !info.mutable {
                let msg = format!("cannot assign to immutable variable `{}`", self.name(sym));
                self.err(
                    Diagnostic::error("E0208", msg)
                        .primary(lhs_span, "cannot assign")
                        .secondary(info.span, "declared here")
                        .hint("declare it with `var` to make it mutable"),
                );
            }
        }
        match op {
            Some(_) => {
                let span = lhs_span;
                self.coerce(lhs_ty, Ty::INT, span);
                self.expect(rhs, Ty::INT);
            }
            None => {
                self.expect(rhs, lhs_ty);
            }
        }
        Ty::UNIT
    }

    fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId]) -> Ty {
        let span = self.span(callee);
        let ExprKind::Name(sym) = self.m.expr(callee).kind else {
            for a in args {
                self.expr(*a);
            }
            self.err(
                Diagnostic::error("E0214", "this expression cannot be called").primary(span, ""),
            );
            return Ty::ERROR;
        };
        self.t.expr_ty[callee.0 as usize] = Ty::UNIT;
        match self.lookup(sym) {
            None => {
                for a in args {
                    self.expr(*a);
                }
                let msg = format!("cannot find function `{}` in this scope", self.name(sym));
                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
                Ty::ERROR
            }
            Some(Res::Local(_)) => {
                for a in args {
                    self.expr(*a);
                }
                let msg = format!("`{}` is a variable, not a function", self.name(sym));
                self.err(Diagnostic::error("E0214", msg).primary(span, "not a function"));
                Ty::ERROR
            }
            Some(Res::Fn(id)) => {
                self.t.res.insert(callee, Res::Fn(id));
                let sig = self.t.fns[id.0 as usize].sig.clone();
                if sig.params.len() != args.len() {
                    let msg = format!(
                        "function `{}` takes {} argument(s) but {} were supplied",
                        self.name(sym),
                        sig.params.len(),
                        args.len()
                    );
                    let call_span = self.span(call);
                    self.err(Diagnostic::error("E0203", msg).primary(call_span, ""));
                }
                for (i, a) in args.iter().enumerate() {
                    match sig.params.get(i) {
                        Some(&p) => {
                            self.expect(*a, p);
                        }
                        None => {
                            self.expr(*a);
                        }
                    }
                }
                sig.ret
            }
            Some(Res::Builtin(b)) => {
                self.t.res.insert(callee, Res::Builtin(b));
                self.builtin_call(call, b, sym, args)
            }
        }
    }

    fn builtin_call(&mut self, call: ExprId, b: Builtin, sym: Symbol, args: &[ExprId]) -> Ty {
        let call_span = self.span(call);
        let fname = self.name(sym).to_string();
        let lit = args.first().and_then(|a| match &self.m.expr(*a).kind {
            ExprKind::Str(s) => Some(s.clone()),
            _ => None,
        });
        let Some(lit) = lit else {
            for a in args {
                self.expr(*a);
            }
            self.err(
                Diagnostic::error(
                    "E0215",
                    format!("the first argument to `{fname}` must be a string literal"),
                )
                .primary(call_span, ""),
            );
            return if b == Builtin::Panic {
                Ty::NEVER
            } else {
                Ty::UNIT
            };
        };
        self.t.expr_ty[args[0].0 as usize] = Ty::UNIT;
        let fmt_span = self.span(args[0]);
        if b == Builtin::Panic {
            for a in &args[1..] {
                self.expr(*a);
            }
            if args.len() != 1 {
                self.err(
                    Diagnostic::error("E0217", "`panic` takes exactly one string literal")
                        .primary(call_span, ""),
                );
            }
            return Ty::NEVER;
        }
        let pieces = match parse_format(&lit) {
            Ok(p) => p,
            Err(msg) => {
                for a in &args[1..] {
                    self.expr(*a);
                }
                self.err(
                    Diagnostic::error("E0216", format!("invalid format string: {msg}"))
                        .primary(fmt_span, ""),
                );
                return Ty::UNIT;
            }
        };
        let placeholders = pieces.iter().filter(|p| **p == FmtPiece::Arg).count();
        if placeholders != args.len() - 1 {
            self.err(
                Diagnostic::error(
                    "E0217",
                    format!("format string has {placeholders} placeholder(s) but {} argument(s) were supplied", args.len() - 1),
                )
                .primary(call_span, ""),
            );
        }
        for a in &args[1..] {
            let ty = self.expr(*a);
            if ty == Ty::UNIT {
                let span = self.span(*a);
                self.err(Diagnostic::error("E0218", "`()` cannot be formatted").primary(span, ""));
            }
        }
        self.t.fmt.insert(call, pieces);
        Ty::UNIT
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::SourceFile;
    use ferro_syntax::parse;

    use super::*;

    /// Type-checks `src` and returns the error codes reported (in order).
    fn codes(src: &str) -> Vec<&'static str> {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        assert!(!diags.has_errors(), "parse errors in test source");
        check(&m, &interner, &mut diags);
        diags.iter().map(|d| d.code).collect()
    }

    fn ok(src: &str) {
        assert_eq!(codes(src), Vec::<&str>::new(), "in:\n{src}");
    }

    #[test]
    fn well_typed_programs() {
        ok("fn main() {}");
        ok(
            "fn add(a: int, b: i64) -> int { a + b }\nfn main() { let x = add(1, 2)\n println(\"{}\", x) }",
        );
        ok("fn f(b: bool) -> int { if b { 1 } else { 2 } }\nfn main() {}");
        ok("fn f() -> int { return 1 }\nfn main() {}");
        ok("fn f() -> int { loop { break 3 } }\nfn main() {}");
        ok("fn f() -> int { panic(\"no\") }\nfn main() {}");
        ok("fn main() { var i = 0\n while i < 3 { i += 1 } }");
        ok(
            "fn main() { let x = 1\n { let x = true\n println(\"{}\", x) }\n println(\"{}\", x + 1) }",
        );
        ok("fn main() { println(\"{{}} {} {:?}\", 1 == 2, !5) }");
        ok("fn f(x: int) -> int { if x < 0 { return 0 }\n x }\nfn main() {}");
        ok("fn main() { let _ = 1\n let _ = 2 }");
    }

    #[test]
    fn fn_ids_follow_declaration_order() {
        let file = SourceFile::new("t.fe", "fn a() {}\nfn main() { a() }\nfn b() {}");
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = check(&m, &interner, &mut diags);
        let names: Vec<&str> = t.fns.iter().map(|f| interner.get(f.name)).collect();
        assert_eq!(names, ["a", "main", "b"]);
        assert_eq!(t.main_fn, Some(FnId(1)));
        assert_eq!(t.fns[2].source, FnSource::Item(2));
    }

    #[test]
    fn diverging_break_does_not_poison_loop_type() {
        // diverging break first, concrete second
        ok("fn f(c: bool) -> int { loop { if c { break return 0 }\n break 1 } }\nfn main() {}");
        // concrete first, diverging second
        ok("fn f(c: bool) -> int { loop { if c { break 1 }\n break return 0 } }\nfn main() {}");
        // genuine mismatch still reported
        assert_eq!(
            codes("fn f() -> int { loop { break 1\n break true } }\nfn main() {}"),
            ["E0202"]
        );
    }

    #[test]
    fn duplicate_param_names() {
        assert_eq!(
            codes("fn f(a: int, a: int) -> int { a }\nfn main() {}"),
            ["E0206"]
        );
        ok("fn f(a: int, b: int) -> int { a + b }\nfn main() {}");
    }

    #[test]
    fn name_errors() {
        assert_eq!(codes("fn main() { x }"), ["E0201"]);
        assert_eq!(codes("fn main() { foo() }"), ["E0201"]);
        assert_eq!(codes("fn f(x: Foo) {}\nfn main() {}"), ["E0204"]);
        assert_eq!(codes("fn f() {}\nfn main() { let g = f }"), ["E0207"]);
        assert_eq!(codes("fn main() { let x = 1\n x() }"), ["E0214"]);
    }

    #[test]
    fn type_errors() {
        assert_eq!(codes("fn main() { let x: int = true }"), ["E0202"]);
        assert_eq!(codes("fn main() { if 1 {} }"), ["E0202"]);
        assert_eq!(codes("fn f() -> int { true }\nfn main() {}"), ["E0202"]);
        assert_eq!(codes("fn f() -> int {}\nfn main() {}"), ["E0202"]);
        assert_eq!(
            codes("fn main() { let x = if true { 1 } else { false } }"),
            ["E0202"]
        );
        assert_eq!(codes("fn main() { let _x = 1 + true }"), ["E0202"]);
        assert_eq!(codes("fn main() { let _x = 1 == true }"), ["E0202"]);
        assert_eq!(codes("fn f(a: int) {}\nfn main() { f(1, 2) }"), ["E0203"]);
        assert_eq!(codes("fn f(a: int) {}\nfn main() { f(true) }"), ["E0202"]);
    }

    #[test]
    fn mutability_and_control_flow_errors() {
        assert_eq!(codes("fn main() { let x = 1\n x = 2 }"), ["E0208"]);
        assert_eq!(codes("fn main() { 1 = 2 }"), ["E0213"]);
        assert_eq!(codes("fn main() { break }"), ["E0209"]);
        assert_eq!(codes("fn main() { continue }"), ["E0209"]);
        assert_eq!(codes("fn main() { while true { break 1 } }"), ["E0210"]);
        assert_eq!(
            codes("fn f() -> int { loop { break true } }\nfn main() {}"),
            ["E0202"]
        );
    }

    #[test]
    fn item_errors() {
        assert_eq!(codes("fn f() {}"), ["E0211"]);
        assert_eq!(codes("fn main(x: int) {}"), ["E0211"]);
        assert_eq!(codes("fn main() {}\nfn main() {}"), ["E0212"]);
    }

    #[test]
    fn builtin_errors() {
        assert_eq!(codes("fn main() { println(1) }"), ["E0215"]);
        assert_eq!(codes("fn main() { println(\"{}\") }"), ["E0217"]);
        assert_eq!(codes("fn main() { println(\"{\") }"), ["E0216"]);
        assert_eq!(codes("fn main() { println(\"{}\", ()) }"), ["E0218"]);
        assert_eq!(codes("fn main() { let s = \"hi\" }"), ["E0299"]);
        assert_eq!(codes("fn main() { let f = 1.5 }"), ["E0299"]);
    }
}
