//! Closures. The body of a closure becomes a function of its own, and the
//! literal builds the closure's *environment*: a `TyKind::Env` with what it
//! captured.
//!
//! - A closure that borrows its captures has its environment in a local of
//!   the function around it. The value is a `&fn(..)` or `&mut fn(..)` with
//!   a reference to it.
//! - One that owns its captures has it on the heap, owned by the function
//!   value.
//! - One that is called at most once has no value: its environment is an
//!   ordinary value, which moves into the call. So its body can move
//!   captures out, and it is dropped like any other value if no call
//!   happens.
//! - Without captures there is no environment, and the closure is used like
//!   a named function.
//!
//! In the first two, the first parameter of the body is a reference to the
//! environment, and a capture is a place behind it.

use super::*;
use ferro_sema::{Capture, CaptureBy, ClosureInfo, ClosureMode};

/// The closures found so far, which become functions after those of the
/// program. A closure inside another one is found when that one is lowered.
pub(super) struct Closures {
    /// The index of the first one in `FirModule::fns`.
    first: usize,
    /// Each with the function of the program that it is in.
    found: Vec<(ExprId, FnId)>,
    /// The variables that a closure moves its captures from.
    taken: HashSet<LocalId>,
}

impl Closures {
    pub(super) fn new(t: &Tables) -> Closures {
        let captures = t.closures.values().flat_map(|info| &info.captures);
        Closures {
            first: t.fns.len(),
            found: vec![],
            taken: captures
                .filter(|c| c.by == CaptureBy::Move)
                .map(|c| c.local)
                .collect(),
        }
    }

    pub(super) fn takes(&self, l: LocalId) -> bool {
        self.taken.contains(&l)
    }

    pub(super) fn get(&self, n: usize) -> Option<(ExprId, FnId)> {
        self.found.get(n).copied()
    }

    /// The index in `FirModule::fns` of the closure `e` in the function
    /// `id`.
    fn index(&mut self, e: ExprId, id: FnId) -> usize {
        let n = match self.found.iter().position(|&(known, _)| known == e) {
            Some(n) => n,
            None => {
                self.found.push((e, id));
                self.found.len() - 1
            }
        };
        self.first + n
    }
}

/// What a closure literal gives: see `closure_env`.
pub(super) struct NewClosure {
    /// The function with its body, and its type arguments, as in
    /// `Callee::Fn`.
    pub(super) func: usize,
    pub(super) args: Vec<Ty>,
    /// The environment, if it captures anything. Its body takes it as its
    /// first argument.
    pub(super) env: Option<Place>,
    /// Whether its result type is `!`.
    pub(super) never: bool,
}

/// A function that is an argument of a method that calls it at most once.
pub(super) enum CalledOnce {
    Closure(NewClosure),
    /// A borrowed function.
    Value(Place),
}

impl FnLowerer<'_> {
    /// The function that the argument `a` gives.
    pub(super) fn called_once(&mut self, a: ExprId) -> CalledOnce {
        let info = self.t.closures.get(&a);
        if info.is_some_and(|info| info.mode == ClosureMode::Once) {
            return CalledOnce::Closure(self.closure_env(a));
        }
        let place = self.operands(&[a]).pop().and_then(|op| match op {
            Operand::Copy(place) | Operand::Move(place) => Some(place),
            Operand::Const(..) => None,
        });
        CalledOnce::Value(place.expect("a function isn't a constant"))
    }

    pub(super) fn call_once(
        &mut self,
        dest: &Place,
        f: CalledOnce,
        mut args: Vec<Operand>,
        span: Span,
    ) {
        match f {
            CalledOnce::Closure(c) => {
                args.splice(0..0, c.env.map(Operand::Move));
                self.emit_call_to(dest, Callee::Fn(c.func, c.args), args, span, c.never);
            }
            CalledOnce::Value(place) => self.emit_call(dest, Callee::Value(place), args, span),
        }
    }

    /// The value of the closure `e`, written into `dest`.
    pub(super) fn lower_closure(&mut self, dest: &Place, e: ExprId, span: Span) {
        let info = &self.t.closures[&e];
        let (ty, mutable, mode) = (self.t.ty(e), info.mutable, info.mode);
        let NewClosure {
            func, args, env, ..
        } = self.closure_env(e);
        let Some(env) = env else {
            self.assign(dest, Rvalue::FnValue { func, args, ty }, span);
            return;
        };
        let env = match mode {
            ClosureMode::Own => Operand::Move(env),
            ClosureMode::Borrow => {
                let env_ty = self.place_ty(&env);
                let ref_ty = self.tcx.intern(TyKind::Ref(mutable, env_ty));
                let r = self.temp(ref_ty);
                self.assign(&r, Rvalue::Ref(mutable, env), span);
                Operand::Copy(r)
            }
            ClosureMode::Once | ClosureMode::Go => {
                unreachable!("the method or `go` that is given it calls `closure_env`")
            }
        };
        let value = Rvalue::Closure {
            func,
            args,
            env,
            ty,
        };
        self.assign(dest, value, span);
    }

    /// Makes the environment of the closure `e` in a new temporary: takes
    /// or borrows its captures. A method that calls a closure at most once
    /// calls its body with it as `Callee::Fn`.
    pub(super) fn closure_env(&mut self, e: ExprId) -> NewClosure {
        let never = self
            .tcx
            .fn_ty(self.t.ty(e))
            .is_some_and(|f| f.ret == Ty::NEVER);
        let info = &self.t.closures[&e];
        let func = self.closures.index(e, self.id);
        let generics = &self.t.fn_info(self.id).generics;
        let args = generics.iter().map(|&p| self.tcx.param_ty(p)).collect();
        if info.captures.is_empty() {
            return NewClosure {
                func,
                args,
                env: None,
                never,
            };
        }
        let ops = info.captures.iter().map(|&c| self.capture(c)).collect();
        let env_ty = self.env_ty(info);
        let env = self.temp(env_ty);
        let span = self.m.expr(e).span;
        self.assign(&env, Rvalue::Aggregate(env_ty, ops), span);
        NewClosure {
            func,
            args,
            env: Some(env),
            never,
        }
    }

    /// The type of the environment of a closure. A capture that is borrowed
    /// is a reference in it.
    fn env_ty(&mut self, info: &ClosureInfo) -> Ty {
        let captures = info.captures.iter().map(|c| self.capture_ty(c)).collect();
        self.tcx.intern(TyKind::Env(captures))
    }

    fn capture_ty(&mut self, c: &Capture) -> Ty {
        let ty = self.t.local(c.local).ty;
        match c.by {
            CaptureBy::Copy | CaptureBy::Move => ty,
            CaptureBy::Ref => self.tcx.intern(TyKind::Ref(false, ty)),
            CaptureBy::RefMut => self.tcx.intern(TyKind::Ref(true, ty)),
        }
    }

    /// What the capture `c` puts into the environment. It is read into a
    /// temporary of its own, so that E0301 points at the variable.
    fn capture(&mut self, c: Capture) -> Operand {
        let place = self.local_map[&c.local].clone();
        let ty = self.capture_ty(&c);
        let tmp = self.temp(ty);
        let value = match c.by {
            CaptureBy::Copy => Rvalue::Use(Operand::Copy(place)),
            // Also a variable that is Copy, if the closure changes it: then
            // it isn't the variable outside any more.
            CaptureBy::Move => Rvalue::Use(Operand::Move(place)),
            CaptureBy::Ref => Rvalue::Ref(false, place),
            CaptureBy::RefMut => Rvalue::Ref(true, place),
        };
        self.assign(&tmp, value, c.span);
        self.read(tmp, ty)
    }

    /// The function with the body of the closure `e`, the `n`th of the
    /// program.
    pub(super) fn lower_closure_body(mut self, e: ExprId, n: usize) -> FirFn {
        let ExprKind::Closure(c) = &self.m.expr(e).kind else {
            unreachable!("not a closure");
        };
        let info = &self.t.closures[&e];
        self.locals.push(LocalDecl {
            ty: info.ret,
            name: None,
        });
        self.push_scope(ScopeKind::Vars);
        let env = (!info.captures.is_empty()).then(|| {
            let env_ty = self.env_ty(info);
            let ty = match info.mode {
                ClosureMode::Borrow | ClosureMode::Own => {
                    self.tcx.intern(TyKind::Ref(info.mutable, env_ty))
                }
                ClosureMode::Once | ClosureMode::Go => env_ty,
            };
            let env = self.new_local(ty, None);
            self.register(env, ScopeKind::Vars);
            Place::local(env)
        });
        for &p in &info.params {
            self.variable(p);
        }
        let param_count = self.locals.len() - 1;
        self.cur = self.new_block();
        if let Some(env) = env {
            self.bind_captures(info, env);
        }
        self.lower_scoped(&return_place(), c.body);
        self.pop_scope(self.m.expr(c.body).span);
        self.terminate(Terminator::Return);
        let parent = self.t.fn_info(self.id);
        FirFn {
            name: format!("{}.closure", self.fn_name(self.id)),
            symbol: format!("c{n}_{}", self.interner.get(parent.name)),
            package: self.m.origins[parent.source.item()].package,
            span: Span::new(self.m.expr(e).span.lo, self.m.expr(e).span.lo + 2),
            trait_method: None,
            generics: parent.generics.clone(),
            type_args: vec![],
            param_count,
            ret_ty: info.ret,
            locals: self.locals,
            blocks: self.blocks,
        }
    }

    /// Says where the body finds what it captured. If it takes its
    /// environment by value, the captures become variables of its own, which
    /// can be moved out one by one.
    fn bind_captures(&mut self, info: &ClosureInfo, env: Place) {
        for (i, c) in info.captures.iter().enumerate() {
            let field = Proj::Field(i as u32);
            let place = match info.mode {
                ClosureMode::Borrow | ClosureMode::Own => env.project(Proj::Deref).project(field),
                ClosureMode::Once | ClosureMode::Go => {
                    let ty = self.capture_ty(c);
                    let name = self.interner.get(self.t.local(c.local).name).to_string();
                    let own = self.new_local(ty, Some(name));
                    self.register(own, ScopeKind::Vars);
                    let own = Place::local(own);
                    let value = Rvalue::Use(Operand::Copy(env.project(field)));
                    self.assign(&own, value, c.span);
                    own
                }
            };
            let place = match c.by {
                CaptureBy::Copy | CaptureBy::Move => place,
                CaptureBy::Ref | CaptureBy::RefMut => place.project(Proj::Deref),
            };
            self.local_map.insert(c.local, place);
        }
        match info.mode {
            ClosureMode::Borrow | ClosureMode::Own => {}
            ClosureMode::Once | ClosureMode::Go => {
                self.push(StatementKind::Consume(env), Span::default())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    /// The environment of a closure that is called at most once moves into
    /// the call, or is dropped without one. The body takes it apart, and
    /// drops what it took.
    #[test]
    fn called_once() {
        let src = "fn main() {}
fn f(o: Option[String], name: String, n: int) -> String { o.unwrap_or_else(fn() { println(\"{}\", n); name }) }";
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&SourceFile::new("t.fe", src), &mut interner, &mut diags);
        let t = ferro_sema::check(&m, &interner, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        let m = crate::lower_module(&m, &t, &interner);
        crate::validate(&m).unwrap();
        let text: Vec<String> = [1, 2].map(|i| crate::pretty_fn(&m, &m.fns[i])).into();
        assert_eq!(
            text.join("\n"),
            "fn f(_1: Option[String], _2: String, _3: i64) -> String {
    let _4: Option[String]
    let _5: i64
    let _6: String
    let _7: captures(i64, String)
    let _8: u32
    let _9: bool
  bb0:
    _4 = move _1
    _5 = _3
    _6 = move _2
    _7 = captures(i64, String) { _5, move _6 }
    _8 = discriminant(_4)
    _9 = _8 == 0
    branch _9 -> bb1, bb2
  bb1:
    consume _4
    _0 = f.closure(move _7) -> bb4
  bb2:
    _0 = _4.v1.0
    consume _4
    goto bb3
  bb3:
    drop _7
    drop _6
    drop _4
    drop _2
    drop _1
    return
  bb4:
    goto bb3
}

fn f.closure(_1: captures(i64, String)) -> String {
    let _2: i64 // n
    let _3: String // name
    let _4: ()
  bb0:
    _2 = _1.0
    _3 = _1.1
    consume _1
    _4 = println[1 pieces](_2) -> bb1
  bb1:
    _0 = move _3
    drop _3
    drop _1
    return
}
"
        );
    }
}
