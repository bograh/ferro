//! Closures: `fn(x) => x + n`.
//!
//! A closure is checked where it stands, with the variables around it in
//! scope. What is expected there says what kind of function it is, what it
//! takes and what it returns; what isn't known from that must follow from
//! the literal:
//!
//! - the type of a parameter from its annotation (E0237 without one);
//! - the result from the body, like the value of a `loop` from its
//!   `break`s: the tail and every `return` must agree;
//! - whether it changes something from its body.
//!
//! Then the uses of outer variables in the body say what it captures, and
//! how (see `ClosureInfo`).

use std::collections::HashMap;

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::own::TypePos;
use crate::own::alias::{Access, Uses};
use crate::{BuiltinEnum, Capture, CaptureBy, ClosureInfo, ClosureMode, FnTy, Ty};

/// A closure whose body is being checked.
pub(crate) struct ClosureCx {
    /// The type of what the body returns so far, while the result type isn't
    /// known from elsewhere.
    ret: Option<Ty>,
    /// Whether the closure stands inside a loop, which a `break` in it
    /// can't leave.
    in_loop: bool,
}

/// What is expected of a closure.
struct Wanted {
    /// The parameter types; `Ty::ERROR` for one that isn't known.
    params: Vec<Ty>,
    /// The result type, if all of it is known.
    ret: Option<Ty>,
    /// The type of function, for messages, and what it says.
    ty: Ty,
    f: FnTy,
}

impl Checker<'_> {
    /// Checks the closure `c`, written as `e`. `expected` is only a hint, as
    /// always; its parts that aren't known are `Ty::ERROR` (see
    /// `partial_fn`).
    pub(crate) fn closure(&mut self, e: ExprId, c: &Closure, expected: Option<Ty>) -> Ty {
        // Where an error was reported, what is missing isn't another.
        let silent = expected == Some(Ty::ERROR);
        let wanted = expected.and_then(|ty| {
            let f = self.t.tcx.fn_ty(ty)?;
            Some(Wanted {
                params: f.params.clone(),
                ret: Some(f.ret).filter(|&ty| !self.t.tcx.has_error(ty)),
                ty,
                f,
            })
        });
        let wanted = match wanted {
            Some(w) if w.params.len() != c.params.len() => {
                let (n, m) = (c.params.len(), w.params.len());
                let msg = format!(
                    "expected `{}`, found a closure with {n} parameter(s)",
                    self.ty_name(w.ty)
                );
                self.err(
                    Diagnostic::error("E0202", "mismatched types")
                        .primary(self.span(e), msg)
                        .hint(format!(
                            "it is called with {m} argument(s); write `_` for one that isn't used"
                        )),
                );
                self.check_body(e, c, None, true);
                return Ty::ERROR;
            }
            wanted => wanted,
        };
        let (params, ret, changed) = self.check_body(e, c, wanted.as_ref(), silent);
        let info = &self.t.closures[&e];
        let mutable = info.mutable;
        let borrowed = match info.mode {
            ClosureMode::Borrow | ClosureMode::Once => true,
            ClosureMode::Own | ClosureMode::Go => false,
        };
        if params.contains(&Ty::ERROR) || ret == Ty::ERROR {
            return Ty::ERROR;
        }
        if let Some(w) = &wanted {
            if mutable
                && !w.f.mutable
                && let Some((span, text)) = changed
            {
                self.must_not_change(w, span, &text);
                return Ty::ERROR;
            }
            // A `fn` does as a `mut fn`.
            if w.params == params && w.f.ret == ret {
                return w.ty;
            }
        }
        self.t.tcx.intern_fn(FnTy {
            mutable: wanted.as_ref().map_or(mutable, |w| w.f.mutable),
            borrowed,
            params,
            ret,
        })
    }

    /// Checks the argument `a` of a method of a built-in type: the function
    /// that it calls with `params`, at most `once` or any number of times.
    /// `ret` is what the function returns, with `Ty::ERROR` for what the
    /// method doesn't say. Gives the type of the function, `None` if there is
    /// none, which is reported.
    pub(crate) fn callback(
        &mut self,
        a: ExprId,
        params: Vec<Ty>,
        ret: Ty,
        once: bool,
    ) -> Option<FnTy> {
        // The contents of a `Vec[Missing]`: reported already.
        if params.iter().any(|&p| self.t.tcx.has_error(p)) {
            self.expr_with(a, Some(Ty::ERROR));
            return None;
        }
        // A function that changes something is as good as any other.
        let f = FnTy {
            mutable: true,
            borrowed: true,
            params,
            ret,
        };
        let hint = self.t.tcx.intern_fn(f.clone());
        self.called_once = once.then_some(a);
        let outer = std::mem::replace(&mut self.open_types, true);
        let ty = self.expr_with(a, Some(hint));
        self.called_once = None;
        let f = self.callback_result(a, ty, hint, f);
        self.open_types = outer;
        f
    }

    /// What `callback` gives for its argument `a` of type `ty`, where the
    /// function `f`, whose type is `hint`, is wanted.
    fn callback_result(&mut self, a: ExprId, ty: Ty, hint: Ty, mut f: FnTy) -> Option<FnTy> {
        if ty == Ty::ERROR {
            return None;
        }
        if ty != Ty::NEVER && self.t.tcx.has_error(f.ret) {
            let found = self.t.tcx.fn_ty(self.t.tcx.auto_deref(ty));
            match found.filter(|found| found.params == f.params) {
                Some(found) => f.ret = found.ret,
                None => {
                    self.mismatch(ty, hint, self.span(a), None);
                    return None;
                }
            }
        }
        let wanted = self.t.tcx.intern_fn(f.clone());
        self.coerce_arg(a, ty, wanted).then_some(f)
    }

    /// Checks the parameters and the body of `c` and records its
    /// `ClosureInfo`. Returns the types of its parameters, its result type,
    /// and the first change of an outer variable, with its text.
    fn check_body(
        &mut self,
        e: ExprId,
        c: &Closure,
        wanted: Option<&Wanted>,
        silent: bool,
    ) -> (Vec<Ty>, Ty, Option<(Span, String)>) {
        let once = self.called_once.take() == Some(e);
        let go = self.go_closure.take() == Some(e);
        let mut params = vec![];
        for (i, p) in c.params.iter().enumerate() {
            let wanted = wanted.map(|w| w.params[i]);
            let known = wanted.filter(|&ty| !self.t.tcx.has_error(ty));
            // An `Option[Missing]` is reported where it is written. (Nothing
            // tells it from an `Option[T]` with a `T` that isn't known yet.)
            let reported = known.is_none()
                && wanted.is_some_and(|ty| ty != Ty::ERROR)
                && self.diags.has_errors();
            params.push(self.closure_param(p, known, silent || reported));
        }
        let written = c
            .ret
            .as_ref()
            .map(|t| (self.resolve_type_at(t, TypePos::Return), t.span));
        let wanted_ret = wanted.and_then(|w| w.ret);
        if let (Some((ret, span)), Some(wanted)) = (written, wanted_ret) {
            self.coerce(ret, wanted, span);
        }
        let ret = match (written, wanted_ret) {
            (Some((ret, _)), _) => Some(ret),
            (None, Some(ret)) => Some(ret),
            (None, None) if silent => Some(Ty::ERROR),
            (None, None) => None,
        };

        let outer_loops = std::mem::take(&mut self.loops);
        let outer_ret = (self.ret_ty, self.ret_span);
        self.closures.push(ClosureCx {
            ret: ret.is_none().then_some(Ty::NEVER),
            in_loop: !outer_loops.is_empty(),
        });
        let depth = self.closures.len() as u32;
        self.ret_ty = ret.unwrap_or(Ty::ERROR);
        self.ret_span = written.map_or(self.span(e), |(_, span)| span);
        let mut scope = HashMap::new();
        let mut locals = vec![];
        for (p, &ty) in c.params.iter().zip(&params) {
            let underscore = self.interner.find("_");
            let sym = p.name.map_or_else(
                || underscore.expect("`_` is interned by the parser"),
                |n| n.sym,
            );
            let l = self.new_local(Ident { sym, span: p.span }, ty, p.mutable);
            self.closure_params.insert(l);
            locals.push(l);
            if let Some(name) = p.name
                && let Some(first) = scope.insert(name.sym, l)
            {
                self.param_twice(name, self.t.local(first).span);
            }
        }
        self.scopes.push(scope);
        let body_ty = self.expr_with(c.body, ret);
        let tail = self.value_span(c.body);
        let ret = match ret {
            Some(ret) => {
                self.coerce_expr_at(c.body, body_ty, ret, tail);
                ret
            }
            None => {
                let so_far = self.closures.last().and_then(|cx| cx.ret);
                let ty = self.join(so_far.unwrap_or(Ty::NEVER), body_ty, tail);
                self.closure_result(ty, tail)
            }
        };
        self.scopes.pop();
        self.closures.pop();
        self.loops = outer_loops;
        (self.ret_ty, self.ret_span) = outer_ret;

        let mode = match wanted {
            _ if go => ClosureMode::Go,
            Some(w) if w.f.borrowed && once => ClosureMode::Once,
            Some(w) if w.f.borrowed => ClosureMode::Borrow,
            Some(_) | None => ClosureMode::Own,
        };
        let (captures, changed) = self.captures(c.body, depth, mode);
        match mode {
            ClosureMode::Own => self.captured_refs(&captures, depth),
            ClosureMode::Go => self.go_captured_refs(&captures, depth),
            ClosureMode::Borrow | ClosureMode::Once => {}
        }
        let info = ClosureInfo {
            params: locals,
            ret,
            mutable: changed.is_some(),
            mode,
            captures,
            depth,
        };
        self.t.closures.insert(e, info);
        (params, ret, changed)
    }

    /// The type of the parameter `p`, where `known` is expected.
    fn closure_param(&mut self, p: &ClosureParam, known: Option<Ty>, silent: bool) -> Ty {
        if let Some(t) = &p.ty {
            let ty = self.resolve_type_at(t, TypePos::Param);
            if let Some(known) = known
                && ty != known
                && ty != Ty::ERROR
            {
                self.mismatch(ty, known, t.span, None);
                return Ty::ERROR;
            }
            return ty;
        }
        if known.is_none() && !silent {
            let (what, example) = match p.name {
                Some(_) if p.pat.is_some() => (
                    "this parameter".to_string(),
                    "`fn((a, b): (int, int)) => ...`".into(),
                ),
                Some(name) => {
                    let name = self.name(name.sym);
                    (format!("`{name}`"), format!("`fn({name}: int) => ...`"))
                }
                None => ("this parameter".to_string(), "`fn(_: int) => ...`".into()),
            };
            self.err(
                Diagnostic::error("E0237", "type annotations needed")
                    .primary(p.span, format!("can't tell what {what} is"))
                    .hint(format!("write its type, e.g. {example}")),
            );
        }
        known.unwrap_or(Ty::ERROR)
    }

    /// E0206 for the parameter `name`, which is also at `first`.
    fn param_twice(&mut self, name: Ident, first: Span) {
        let msg = format!(
            "identifier `{}` is bound more than once in this parameter list",
            self.name(name.sym)
        );
        self.err(
            Diagnostic::error("E0206", msg)
                .primary(name.span, "bound again here")
                .secondary(first, "first bound here"),
        );
    }

    /// The result type of a closure whose body gives a `ty` at `span`.
    fn closure_result(&mut self, ty: Ty, span: Span) -> Ty {
        if ty == Ty::NEVER {
            // It never returns. As in Rust, `()` will do.
            return Ty::UNIT;
        }
        if self.t.tcx.contains_ref(ty) {
            let label = format!("this is a `{}`", self.ty_name(ty));
            self.err(
                Diagnostic::error("E0310", "a closure can't return a reference")
                    .primary(span, label)
                    .hint("return a value, such as a copy made with `.clone()`"),
            );
            return Ty::ERROR;
        }
        ty
    }

    /// The span of what gives `e` its value: the tail of a block.
    fn value_span(&self, e: ExprId) -> Span {
        match &self.m.expr(e).kind {
            ExprKind::Block(b) => b.tail.map_or(b.span, |t| self.span(t)),
            _ => self.span(e),
        }
    }

    /// `coerce_expr`, reported at `span` for a block.
    fn coerce_expr_at(&mut self, e: ExprId, found: Ty, expected: Ty, span: Span) {
        match self.m.expr(e).kind {
            ExprKind::Block(_) => self.coerce(found, expected, span),
            _ => self.coerce_expr(e, found, expected),
        };
    }

    // ----- return, `?`, break --------------------------------------------

    /// Whether `return` and `?` leave a closure whose result type isn't
    /// known yet.
    pub(crate) fn returns_open(&self) -> bool {
        self.closures.last().is_some_and(|cx| cx.ret.is_some())
    }

    /// `return value` where `returns_open`: the values returned must agree.
    pub(crate) fn open_return(&mut self, value: Option<ExprId>, span: Span) -> Ty {
        let so_far = self.closures.last().and_then(|cx| cx.ret);
        let so_far = so_far.unwrap_or(Ty::NEVER);
        let hint = Some(so_far).filter(|t| *t != Ty::NEVER);
        let ty = value.map_or(Ty::UNIT, |v| self.expr_with(v, hint));
        let span = value.map_or(span, |v| self.span(v));
        let ty = self.join(so_far, ty, span);
        if let Some(cx) = self.closures.last_mut() {
            cx.ret = Some(ty);
        }
        Ty::NEVER
    }

    /// E0237 for `?` on a `ty` where `returns_open`: the type it returns
    /// has a part that nothing says.
    pub(crate) fn unknown_try_result(&mut self, span: Span, which: BuiltinEnum, ty: Ty) {
        let example = match which {
            BuiltinEnum::Option => "Option[int]".to_string(),
            BuiltinEnum::Result => {
                let err = self.t.tcx.builtin_payload(ty, BuiltinEnum::ERR);
                format!("Result[int, {}]", self.ty_name(err.unwrap_or(Ty::ERROR)))
            }
        };
        self.err(
            Diagnostic::error("E0237", "type annotations needed")
                .primary(span, "can't tell what this closure returns")
                .hint(format!(
                    "write its result type: `fn(..) -> {example} {{ ... }}`"
                )),
        );
    }

    /// `d`, for a `break` or `continue` outside of a loop, with a note if
    /// there is one around the closure.
    pub(crate) fn loop_outside_note(&self, d: Diagnostic) -> Diagnostic {
        match self.closures.last() {
            Some(cx) if cx.in_loop => {
                d.note("a closure is a function of its own, so it can't leave the loop around it")
            }
            Some(_) | None => d,
        }
    }

    // ----- captures ------------------------------------------------------

    /// What a closure with the body `body` captures in `mode`, and the
    /// first change of something it reaches from a capture.
    fn captures(
        &self,
        body: ExprId,
        depth: u32,
        mode: ClosureMode,
    ) -> (Vec<Capture>, Option<(Span, String)>) {
        let mut uses = Uses::new(self);
        uses.value(body);
        let mut captures: Vec<Capture> = vec![];
        let mut changed = None;
        for u in uses.out {
            let local = self.t.local(u.path.root);
            if local.depth >= depth {
                continue;
            }
            let (changes, moves) = match u.access {
                Access::Assign | Access::Mut => (true, false),
                Access::Move => (false, true),
                Access::Read | Access::Shared => (false, false),
            };
            if changes && changed.is_none() {
                changed = Some((u.span, u.text));
            }
            let copy = self.t.tcx.is_copy(local.ty);
            let by = match mode {
                // What changes is what the reference points to.
                _ if self.t.tcx.contains_ref(local.ty) => CaptureBy::Copy,
                ClosureMode::Once if moves => CaptureBy::Move,
                ClosureMode::Borrow | ClosureMode::Once if changes => CaptureBy::RefMut,
                ClosureMode::Own | ClosureMode::Go if changes => CaptureBy::Move,
                ClosureMode::Go if moves => CaptureBy::Move,
                _ if copy => CaptureBy::Copy,
                ClosureMode::Borrow | ClosureMode::Once => CaptureBy::Ref,
                ClosureMode::Own | ClosureMode::Go => CaptureBy::Move,
            };
            let new = Capture {
                local: u.path.root,
                by,
                span: u.span,
            };
            match captures.iter_mut().find(|c| c.local == new.local) {
                None => captures.push(new),
                // A change counts for more than what came before it, and
                // a move for more than a change.
                Some(c) if moves && by == CaptureBy::Move && c.by != by => *c = new,
                Some(c) if changes && c.by != by && c.by != CaptureBy::Move => *c = new,
                Some(_) => {}
            }
        }
        (captures, changed)
    }

    /// E0310 for each reference among the `captures` of a closure that owns
    /// them: it can live longer than what the reference points to. A use in
    /// a closure inside this one that owns its captures, too, was reported
    /// for that one.
    fn captured_refs(&mut self, captures: &[Capture], depth: u32) {
        for c in captures {
            let local = self.t.local(c.local).clone();
            if !self.t.tcx.contains_ref(local.ty) {
                continue;
            }
            let reported = self.t.closures.values().any(|inner| {
                inner.depth > depth
                    && matches!(inner.mode, ClosureMode::Own | ClosureMode::Go)
                    && inner.captures.iter().any(|i| i.span == c.span)
            });
            if reported {
                continue;
            }
            let name = self.name(local.name).to_string();
            let label = format!("`{name}` is a `{}`", self.ty_name(local.ty));
            let owned = self.t.tcx.strip_refs(local.ty);
            let straight = "pass the closure straight to a function that takes a `&fn(..)`";
            let hint = if self.t.tcx.fn_ty(local.ty).is_some() {
                format!("{straight}, or take an owned function, `fn(..)`")
            } else if self.t.tcx.dyn_of(owned).is_some() {
                let owned = self.ty_name(owned);
                format!("{straight}, or take an `Rc[{owned}]` and capture a clone of that")
            } else {
                format!("{straight}, or capture a copy made before it: `{name}.clone()`")
            };
            let d = Diagnostic::error(
                "E0310",
                "a closure that is stored can't capture a reference",
            );
            let d = d.primary(c.span, label).hint(hint);
            self.err(self.with_clone_help(d, owned));
        }
    }

    /// E0302 for a closure that changes `text` at `span` where `wanted`, a
    /// function that changes nothing, is expected.
    fn must_not_change(&mut self, wanted: &Wanted, span: Span, text: &str) {
        let name = self.ty_name(wanted.ty);
        let change = self.t.tcx.intern_fn(FnTy {
            mutable: true,
            ..wanted.f.clone()
        });
        let msg = format!("this closure can't change `{text}`, because it is used as a `{name}`");
        self.err(
            Diagnostic::error("E0302", msg)
                .primary(span, "changes something outside of the closure")
                .hint(format!(
                    "a function that may change something is a `{}`",
                    self.ty_name(change)
                )),
        );
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    use crate::check;

    const DECLS: &str = "type P struct { n: int, s: String }
impl P { fn look(&self) -> int { 1 }  fn change(&mut self) {}  fn eat(self) {} }
fn run(f: &fn()) {}
fn run_mut(f: &mut fn()) {}
fn own(f: fn()) {}
fn own_mut(f: mut fn()) {}
fn conv[T, U](x: T, f: fn(T) -> U) -> U { f(x) }
fn see(x: &int) {}
fn set(x: &mut int) {}
";

    /// For each closure in the body of `f`, in the order of the source: its
    /// type, how it holds its captures, and the captures.
    fn closures(body: &str) -> Vec<String> {
        let src = format!(
            "{DECLS}fn f(r: &P, m: &mut P, g: &fn(), h: &mut fn(), q: P) {{ var n = 1\n var p = q\n let k = 2\n{body} }}\nfn main() {{}}"
        );
        let file = SourceFile::new("t.fe", src.clone());
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        assert!(!diags.has_errors(), "parse errors in:\n{src}");
        let t = check(&m, &interner, &mut diags);
        let errors: Vec<_> = diags.iter().map(|d| &d.message).collect();
        assert!(errors.is_empty(), "{errors:?}\n{body}");
        let mut found: Vec<_> = t.closures.iter().collect();
        found.sort_by_key(|(e, _)| m.expr(**e).span.lo);
        found
            .into_iter()
            .map(|(e, info)| {
                assert_eq!(
                    info.params.len(),
                    t.tcx.fn_ty(t.ty(*e)).unwrap().params.len()
                );
                let captures: Vec<String> = info
                    .captures
                    .iter()
                    .map(|c| {
                        let text = &src[c.span.lo as usize..c.span.hi as usize];
                        assert!(!text.is_empty());
                        format!("{:?} {}", c.by, interner.get(t.local(c.local).name))
                    })
                    .collect();
                format!(
                    "{} {:?}{}: {}",
                    t.tcx.display(t.ty(*e)),
                    info.mode,
                    if info.mutable { " mutable" } else { "" },
                    captures.join(", ")
                )
            })
            .collect()
    }

    #[test]
    fn captures_of_borrowing_closures() {
        for (body, expected) in [
            ("run(fn() {})", "&fn() Borrow: "),
            // Read: a number is copied in, other values are borrowed.
            (
                "run(fn() { let x = n + k })",
                "&fn() Borrow: Copy n, Copy k",
            ),
            ("run(fn() { p.look(); })", "&fn() Borrow: Ref p"),
            ("run(fn() { let x = p.n })", "&fn() Borrow: Ref p"),
            ("run(fn() { println(\"{:?}\", p) })", "&fn() Borrow: Ref p"),
            ("run(fn() { see(&n) })", "&fn() Borrow: Copy n"),
            // Changed.
            (
                "run_mut(fn() { n = 2 })",
                "&mut fn() Borrow mutable: RefMut n",
            ),
            (
                "run_mut(fn() { n += 2 })",
                "&mut fn() Borrow mutable: RefMut n",
            ),
            (
                "run_mut(fn() { set(&mut n) })",
                "&mut fn() Borrow mutable: RefMut n",
            ),
            (
                "run_mut(fn() { p.change() })",
                "&mut fn() Borrow mutable: RefMut p",
            ),
            (
                "run_mut(fn() { p.s = \"\" })",
                "&mut fn() Borrow mutable: RefMut p",
            ),
            (
                "run_mut(fn() { p.s.push('c') })",
                "&mut fn() Borrow mutable: RefMut p",
            ),
            // Read first, and changed later.
            (
                "run_mut(fn() { let x = n + k\n n = x })",
                "&mut fn() Borrow mutable: RefMut n, Copy k",
            ),
            // One that changes nothing does as a `&mut fn`.
            ("run_mut(fn() { p.look(); })", "&mut fn() Borrow: Ref p"),
            // References are copied, whatever is done through them.
            ("run(fn() { r.look(); })", "&fn() Borrow: Copy r"),
            (
                "run_mut(fn() { m.change() })",
                "&mut fn() Borrow mutable: Copy m",
            ),
            (
                "run_mut(fn() { m.n = 1 })",
                "&mut fn() Borrow mutable: Copy m",
            ),
            ("run(fn() { g() })", "&fn() Borrow: Copy g"),
            ("run_mut(fn() { h() })", "&mut fn() Borrow mutable: Copy h"),
        ] {
            assert_eq!(closures(body), [expected], "{body}");
        }
    }

    #[test]
    fn captures_of_owning_closures() {
        for (body, expected) in [
            ("own(fn() { let x = n + k })", "fn() Own: Copy n, Copy k"),
            ("own(fn() { p.look(); })", "fn() Own: Move p"),
            ("own(fn() { let x = p.n })", "fn() Own: Move p"),
            // The closure has a number of its own to change.
            ("own_mut(fn() { n += 1 })", "mut fn() Own mutable: Move n"),
            (
                "own_mut(fn() { p.change() })",
                "mut fn() Own mutable: Move p",
            ),
            ("own_mut(fn() { p.look(); })", "mut fn() Own: Move p"),
            // Bound to a variable, the body says what kind it is.
            ("let c = fn() => n", "fn() -> i64 Own: Copy n"),
            ("let c = fn() { n = 1 }", "mut fn() Own mutable: Move n"),
        ] {
            assert_eq!(closures(body), [expected], "{body}");
        }
    }

    #[test]
    fn what_is_not_a_capture() {
        for (body, expected) in [
            // Parameters, variables and bindings of the body, and functions.
            ("let c = fn(n: int) => n", "fn(i64) -> i64 Own: "),
            ("let c = fn() { var n = 1\n n += 1 }", "fn() Own: "),
            (
                "let c = fn(o: Option[int]) => match o { Some(n) => n, None => 0 }",
                "fn(Option[i64]) -> i64 Own: ",
            ),
            ("let c = fn() { for n in 0..3 { see(&n) } }", "fn() Own: "),
            ("own(fn() => own(main))", "fn() Own: "),
            (
                "let c = fn(_: int, _: int) => k",
                "fn(i64, i64) -> i64 Own: Copy k",
            ),
        ] {
            assert_eq!(closures(body), [expected], "{body}");
        }
        // A variable after the closure with the name of a captured one.
        assert_eq!(
            closures("let c = fn() { let k = k + 1\n see(&k) }"),
            ["fn() Own: Copy k"]
        );
    }

    #[test]
    fn closures_in_closures() {
        // The outer one captures for the inner one, but not what is its own.
        assert_eq!(
            closures("run_mut(fn() { let x = k\n run_mut(fn() { n += x }) })"),
            [
                "&mut fn() Borrow mutable: Copy k, RefMut n",
                "&mut fn() Borrow mutable: Copy x, RefMut n"
            ]
        );
        assert_eq!(
            closures("run(fn() { run(fn() { p.look(); }) })"),
            ["&fn() Borrow: Ref p", "&fn() Borrow: Ref p"]
        );
        // The inner one changes a number that it owns, not the one outside.
        assert_eq!(
            closures("run(fn() { var m = n\n let c = fn() { m += 1 } })"),
            ["&fn() Borrow: Copy n", "mut fn() Own mutable: Move m"]
        );
        assert_eq!(
            closures("let c = fn(a: int) => fn(b: int) => a + b + k"),
            [
                "fn(i64) -> fn(i64) -> i64 Own: Copy k",
                "fn(i64) -> i64 Own: Copy a, Copy k"
            ]
        );
    }

    #[test]
    fn results() {
        for (body, expected) in [
            ("let c = fn() => 1", "fn() -> i64 Own: "),
            ("let c = fn() -> u8 { 1 }", "fn() -> u8 Own: "),
            ("let c = fn() { return \"\" }", "fn() -> String Own: "),
            (
                "let c = fn(b: bool) { if b { return Some(2.5) }\n Some(1.5) }",
                "fn(bool) -> Option[f64] Own: ",
            ),
            // One that never returns is a `fn()`, as is one with no value.
            ("let c = fn() => panic(\"\")", "fn() Own: "),
            ("let c = fn() { 1; }", "fn() Own: "),
            (
                "let c = fn(o: Option[int]) -> Option[int] { Some(o? + 1) }",
                "fn(Option[i64]) -> Option[i64] Own: ",
            ),
            // What is expected decides, for literals too.
            ("let c: fn(u8) -> f32 = fn(x) => 1.0", "fn(u8) -> f32 Own: "),
            // The result says what `U` is, after `x` said what `T` is.
            ("conv(1, fn(x) => x == 2);", "fn(i64) -> bool Own: "),
            ("conv(\"\", fn(s) => s.len());", "fn(String) -> i64 Own: "),
            ("let u: u8 = conv(1.5, fn(x) => 3)", "fn(f64) -> u8 Own: "),
        ] {
            assert_eq!(closures(body), [expected], "{body}");
        }
    }
}
