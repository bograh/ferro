//! AST + `Tables` -> FIR.
//!
//! Every expression is lowered with `lower_into(dest, expr)`, which writes the
//! expression's value into `dest`. After a diverging terminator (`return`,
//! `break`, `continue`, `panic`) lowering continues in a fresh block that has
//! no predecessors; such dead blocks end in `Unreachable` unless code after
//! them adds a terminator.
//!
//! Reading a place in a *consuming* position (a `let` initializer, an
//! assignment's right side, a call argument, ...) moves it if its type
//! isn't Copy (`Operand::Move`); sema has checked that such a place is a
//! whole variable. `print` arguments, `&` operands, field bases, `&self`
//! receivers and scrutinees are read without moving.

use std::collections::HashMap;

use ferro_diag::Span;
use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
use ferro_syntax::ast::{self, ExprId, ExprKind, Module, ReceiverKind};
use ferro_syntax::{Interner, Symbol};

use crate::fir::*;

mod pat;

pub fn lower_module(m: &Module, t: &Tables, interner: &Interner) -> FirModule {
    let fns = (0..t.fns.len())
        .map(|i| {
            let id = FnId(i as u32);
            let decl = t.fn_info(id).source.decl(m);
            FnLowerer::new(m, t, interner, id).lower(decl)
        })
        .collect();
    let main = t.main_fn.expect("lowering requires a checked `main`").0 as usize;
    FirModule {
        fns,
        main,
        tcx: t.tcx.clone(),
    }
}

struct LoopFrame {
    break_bb: BlockId,
    continue_bb: BlockId,
    /// Where `break value` writes; `None` for `while` loops.
    dest: Option<Place>,
}

struct FnLowerer<'a> {
    m: &'a Module,
    t: &'a Tables,
    interner: &'a Interner,
    id: FnId,
    locals: Vec<LocalDecl>,
    blocks: Vec<BasicBlock>,
    cur: BlockId,
    local_map: HashMap<LocalId, Local>,
    loops: Vec<LoopFrame>,
}

fn return_place() -> Place {
    Place::local(Local(0))
}

impl<'a> FnLowerer<'a> {
    fn new(m: &'a Module, t: &'a Tables, interner: &'a Interner, id: FnId) -> Self {
        FnLowerer {
            m,
            t,
            interner,
            id,
            locals: vec![],
            blocks: vec![],
            cur: BlockId(0),
            local_map: HashMap::new(),
            loops: vec![],
        }
    }

    fn lower(mut self, decl: &ast::FnDecl) -> FirFn {
        let info = &self.t.fns[self.id.0 as usize];
        self.locals.push(LocalDecl {
            ty: info.sig.ret,
            name: None,
        });
        for &p in &info.params {
            let l = self.t.local(p);
            let local = self.new_local(l.ty, Some(self.interner.get(l.name).to_string()));
            self.local_map.insert(p, local);
        }
        self.cur = self.new_block();
        self.lower_block_into(&return_place(), &decl.body);
        self.terminate(Terminator::Return);
        let base = self.interner.get(info.name).to_string();
        let (name, symbol) = match info.owner.and_then(|t| self.t.tcx.adt_of(t)) {
            Some((adt, def)) => (format!("{}.{base}", def.name), format!("m{}_{base}", adt.0)),
            None => (base.clone(), format!("f_{base}")),
        };
        FirFn {
            name,
            symbol,
            param_count: info.params.len(),
            ret_ty: info.sig.ret,
            locals: self.locals,
            blocks: self.blocks,
        }
    }

    // ----- builders ------------------------------------------------------

    fn new_local(&mut self, ty: Ty, name: Option<String>) -> Local {
        self.locals.push(LocalDecl { ty, name });
        Local(self.locals.len() as u32 - 1)
    }

    fn temp(&mut self, ty: Ty) -> Place {
        Place::local(self.new_local(ty, None))
    }

    fn new_block(&mut self) -> BlockId {
        self.blocks.push(BasicBlock {
            stmts: vec![],
            term: Terminator::Unreachable,
        });
        BlockId(self.blocks.len() as u32 - 1)
    }

    fn push(&mut self, kind: StatementKind, span: Span) {
        let stmt = Statement { kind, span };
        self.blocks[self.cur.0 as usize].stmts.push(stmt);
    }

    fn assign(&mut self, place: &Place, rvalue: Rvalue, span: Span) {
        self.push(StatementKind::Assign(place.clone(), rvalue), span);
    }

    fn assign_unit(&mut self, place: &Place, span: Span) {
        self.assign(place, Rvalue::Use(Operand::unit()), span);
    }

    /// Ends the current block. The caller must `switch_to` a block next.
    fn terminate(&mut self, term: Terminator) {
        self.blocks[self.cur.0 as usize].term = term;
    }

    fn switch_to(&mut self, bb: BlockId) {
        self.cur = bb;
    }

    /// Terminates the current block and continues in a fresh, unreachable one.
    fn diverge(&mut self, term: Terminator) {
        self.terminate(term);
        let dead = self.new_block();
        self.switch_to(dead);
    }

    fn goto(&mut self, target: BlockId) {
        self.terminate(Terminator::Goto(target));
    }

    fn place_is_unit(&self, place: &Place) -> bool {
        place.proj.is_empty() && self.locals[place.local.0 as usize].ty == Ty::UNIT
    }

    // ----- blocks and patterns -------------------------------------------

    fn lower_block_into(&mut self, dest: &Place, b: &ast::Block) {
        for stmt in &b.stmts {
            match stmt {
                ast::Stmt::Let { pat, init, .. } => self.lower_let(*pat, *init),
                ast::Stmt::Expr(e) => {
                    let tmp = self.temp(self.t.ty(*e));
                    self.lower_into(&tmp, *e);
                }
            }
        }
        match b.tail {
            Some(tail) => self.lower_into(dest, tail),
            None => {
                if self.place_is_unit(dest) {
                    self.assign_unit(dest, b.span);
                }
            }
        }
    }

    // ----- operands and places -------------------------------------------

    /// True for expressions that name a memory location: `x`, `x.0`.
    fn is_place_expr(&self, e: ExprId) -> bool {
        if self.t.variant.contains_key(&e) {
            return false;
        }
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => true,
            ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => {
                self.is_place_expr(*base)
            }
            // What a reference points to is a place, wherever the
            // reference came from.
            ExprKind::Deref(_) => true,
            _ => false,
        }
    }

    /// The place `e` denotes. Expressions that aren't places (`f().0`) are
    /// first evaluated into a temporary.
    fn place_of(&mut self, e: ExprId) -> Place {
        if self.t.variant.contains_key(&e) {
            return self.temp_of(e);
        }
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => match self.t.res.get(&e) {
                Some(Res::Local(id)) => Place::local(self.local_map[id]),
                other => panic!("name expression {e:?} does not resolve to a local: {other:?}"),
            },
            ExprKind::TupleField(base, index, _) => {
                self.deref_place_of(*base).project(Proj::Field(*index))
            }
            ExprKind::Field(base, name) => {
                let base_ty = self.t.ty(*base);
                let index = self.field_index(self.t.tcx.auto_deref(base_ty), name.sym);
                self.deref_place_of(*base).project(Proj::Field(index))
            }
            ExprKind::Deref(base) => self.place_of(*base).project(Proj::Deref),
            _ => self.temp_of(e),
        }
    }

    /// The place of `e`, dereferenced through every reference: fields and
    /// methods are reached through references automatically.
    fn deref_place_of(&mut self, e: ExprId) -> Place {
        let mut place = self.place_of(e);
        let mut ty = self.t.ty(e);
        while let Some((inner, _)) = self.t.tcx.pointee(ty) {
            place = place.project(Proj::Deref);
            ty = inner;
        }
        place
    }

    /// The declaration-order index of field `sym` in struct type `ty`.
    fn field_index(&self, ty: Ty, sym: Symbol) -> u32 {
        let (_, def) = self.t.tcx.adt_of(ty).expect("field access on a struct");
        def.field_index(sym).expect("field checked by sema") as u32
    }

    fn temp_of(&mut self, e: ExprId) -> Place {
        let tmp = self.temp(self.t.ty(e));
        self.lower_into(&tmp, e);
        tmp
    }

    /// Reads all of `place`, of type `ty`, in a consuming position: a copy
    /// for Copy types, a move otherwise.
    fn read(&self, place: Place, ty: Ty) -> Operand {
        if self.t.tcx.is_copy(ty) {
            Operand::Copy(place)
        } else {
            Operand::Move(place)
        }
    }

    /// Lowers `e`, which is in a consuming position, to an operand.
    /// Literals become constants and places are read in place; everything
    /// else is computed into a temporary.
    fn operand(&mut self, e: ExprId) -> Operand {
        let ty = self.t.ty(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(v) => Operand::Const(Const::Int(*v as i128), ty),
            ExprKind::Float(v) => Operand::Const(Const::Float(*v), ty),
            ExprKind::Char(c) => Operand::Const(Const::Char(*c), ty),
            ExprKind::Bool(b) => Operand::Const(Const::Bool(*b), ty),
            ExprKind::Unit => Operand::unit(),
            // `-5` is a single constant, so `-128i8` and `i64::MIN` work.
            ExprKind::Unary(ast::UnOp::Neg, a) => match self.m.expr(*a).kind {
                ExprKind::Int(v) => Operand::Const(Const::Int(-(v as i128)), ty),
                ExprKind::Float(v) => Operand::Const(Const::Float(-v), ty),
                _ => Operand::Copy(self.temp_of(e)),
            },
            _ => {
                let place = self.place_of(e);
                self.read(place, ty)
            }
        }
    }

    /// Like `operand`, but copies places into a temporary so the value is
    /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
    fn stable_operand(&mut self, e: ExprId) -> Operand {
        if self.is_place_expr(e) {
            let ty = self.t.ty(e);
            let place = self.place_of(e);
            let tmp = self.temp(ty);
            let value = self.read(place, ty);
            self.assign(&tmp, Rvalue::Use(value), self.m.expr(e).span);
            return self.read(tmp, ty);
        }
        self.operand(e)
    }

    /// Lowers a list of operands left to right; all but the last are stable.
    fn operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
        let n = es.len();
        es.iter()
            .enumerate()
            .map(|(i, &e)| {
                if i + 1 < n {
                    self.stable_operand(e)
                } else {
                    self.operand(e)
                }
            })
            .collect()
    }

    /// The arguments of `print`/`println`/`eprintln`, left to right. They
    /// are only borrowed: Copy values are read as for `operands`, and other
    /// values are read where they are, without moving.
    fn print_operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
        let n = es.len();
        es.iter()
            .enumerate()
            .map(|(i, &e)| {
                if !self.t.tcx.is_copy(self.t.ty(e)) {
                    Operand::Copy(self.place_of(e))
                } else if i + 1 < n {
                    self.stable_operand(e)
                } else {
                    self.operand(e)
                }
            })
            .collect()
    }

    // ----- expressions ---------------------------------------------------

    fn lower_into(&mut self, dest: &Place, e: ExprId) {
        let span = self.m.expr(e).span;
        if let Some(&(ty, variant)) = self.t.variant.get(&e) {
            let ops = match &self.m.expr(e).kind {
                ExprKind::Call(_, args) | ExprKind::MethodCall(_, _, args) => self.operands(args),
                _ => vec![],
            };
            self.assign(dest, Rvalue::Variant(ty, variant, ops), span);
            return;
        }
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Char(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::TupleField(..)
            | ExprKind::Field(..)
            | ExprKind::Deref(_) => {
                let op = self.operand(e);
                self.assign(dest, Rvalue::Use(op), span);
            }
            ExprKind::Ref(mutable, a) => {
                let place = self.place_of(*a);
                self.assign(dest, Rvalue::Ref(*mutable, place), span);
            }
            ExprKind::Unary(ast::UnOp::Neg, a)
                if matches!(self.m.expr(*a).kind, ExprKind::Int(_) | ExprKind::Float(_)) =>
            {
                let op = self.operand(e);
                self.assign(dest, Rvalue::Use(op), span);
            }
            ExprKind::Unary(op, a) => {
                let a = self.operand(*a);
                self.assign(dest, Rvalue::Unary(*op, a), span);
            }
            ExprKind::Tuple(elems) => {
                let ops = self.operands(elems);
                self.assign(dest, Rvalue::Aggregate(self.t.ty(e), ops), span);
            }
            ExprKind::StructLit(_, fields) => {
                // Evaluate in source order, then build in declaration order.
                let ty = self.t.ty(e);
                let values: Vec<ExprId> = fields.iter().map(|f| f.value).collect();
                let ops = self.operands(&values);
                let mut ordered: Vec<(u32, Operand)> = fields
                    .iter()
                    .zip(ops)
                    .map(|(f, op)| (self.field_index(ty, f.name.sym), op))
                    .collect();
                ordered.sort_by_key(|(i, _)| *i);
                let ops = ordered.into_iter().map(|(_, op)| op).collect();
                self.assign(dest, Rvalue::Aggregate(ty, ops), span);
            }
            ExprKind::MethodCall(recv, _, args) => match self.t.method[&e] {
                MethodRes::Cast(ty) => {
                    let op = self.operand(*recv);
                    self.assign(dest, Rvalue::Cast(op, ty), span);
                }
                MethodRes::Method(id) => {
                    let mut ops = vec![self.receiver(id, *recv)];
                    ops.extend(self.operands(args));
                    self.call_fn(dest, id, ops, span);
                }
                MethodRes::Assoc(id) => {
                    let ops = self.operands(args);
                    self.call_fn(dest, id, ops, span);
                }
                MethodRes::Clone => {
                    let place = self.deref_place_of(*recv);
                    self.assign(dest, Rvalue::Clone(place), span);
                }
            },
            ExprKind::Binary(ast::BinOp::And, a, b) => self.short_circuit(dest, *a, *b, true),
            ExprKind::Binary(ast::BinOp::Or, a, b) => self.short_circuit(dest, *a, *b, false),
            ExprKind::Binary(op, a, b) => {
                let ops = self.operands(&[*a, *b]);
                let [l, r] = <[Operand; 2]>::try_from(ops).unwrap();
                self.assign(dest, Rvalue::Binary(*op, l, r), span);
            }
            ExprKind::Assign(op, lhs, rhs) => {
                let place = self.place_of(*lhs);
                let value = self.operand(*rhs);
                let rvalue = match op {
                    None => Rvalue::Use(value),
                    Some(op) => Rvalue::Binary(*op, Operand::Copy(place.clone()), value),
                };
                self.assign(&place, rvalue, span);
                self.assign_unit(dest, span);
            }
            ExprKind::Call(callee, args) => self.call(dest, e, *callee, args),
            ExprKind::If(cond, then, els) => {
                let cond = self.operand(*cond);
                let then_bb = self.new_block();
                let else_bb = self.new_block();
                let join = self.new_block();
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb,
                    else_bb,
                });
                self.switch_to(then_bb);
                self.lower_block_into(dest, then);
                self.goto(join);
                self.switch_to(else_bb);
                match els {
                    Some(els) => self.lower_into(dest, *els),
                    None => self.assign_unit(dest, span),
                }
                self.goto(join);
                self.switch_to(join);
            }
            ExprKind::Match(scrut, arms) => self.lower_match(dest, *scrut, arms),
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.lower_if_let(dest, *pat, *scrut, then, *els)
            }
            ExprKind::WhileLet(pat, scrut, body) => {
                self.lower_while_let(dest, span, *pat, *scrut, body)
            }
            ExprKind::While(cond, body) => {
                let head = self.new_block();
                let body_bb = self.new_block();
                let exit = self.new_block();
                self.goto(head);
                self.switch_to(head);
                let cond = self.operand(*cond);
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb: body_bb,
                    else_bb: exit,
                });
                self.switch_to(body_bb);
                self.loops.push(LoopFrame {
                    break_bb: exit,
                    continue_bb: head,
                    dest: None,
                });
                let tmp = self.temp(Ty::UNIT);
                self.lower_block_into(&tmp, body);
                self.loops.pop();
                self.goto(head);
                self.switch_to(exit);
                self.assign_unit(dest, span);
            }
            ExprKind::Loop(body) => {
                let body_bb = self.new_block();
                let exit = self.new_block();
                self.goto(body_bb);
                self.switch_to(body_bb);
                self.loops.push(LoopFrame {
                    break_bb: exit,
                    continue_bb: body_bb,
                    dest: Some(dest.clone()),
                });
                let tmp = self.temp(Ty::UNIT);
                self.lower_block_into(&tmp, body);
                self.loops.pop();
                self.goto(body_bb);
                self.switch_to(exit);
            }
            ExprKind::Block(b) => self.lower_block_into(dest, b),
            ExprKind::Break(value) => {
                let frame = self
                    .loops
                    .last()
                    .expect("`break` outside loop after type checking");
                let (break_bb, loop_dest) = (frame.break_bb, frame.dest.clone());
                match (value, loop_dest) {
                    (Some(v), Some(d)) => self.lower_into(&d, *v),
                    (None, Some(d)) if self.place_is_unit(&d) => self.assign_unit(&d, span),
                    (Some(_), None) => {
                        unreachable!("break with a value outside `loop` after type checking")
                    }
                    // `break` without a value: nothing to store.
                    (None, _) => {}
                }
                self.diverge(Terminator::Goto(break_bb));
            }
            ExprKind::Continue => {
                let target = self
                    .loops
                    .last()
                    .expect("`continue` outside loop after type checking")
                    .continue_bb;
                self.diverge(Terminator::Goto(target));
            }
            ExprKind::Return(value) => {
                match value {
                    Some(v) => self.lower_into(&return_place(), *v),
                    None => self.assign_unit(&return_place(), span),
                }
                self.diverge(Terminator::Return);
            }
            ExprKind::Str(_) | ExprKind::Error => {
                panic!(
                    "unexpected expression in lowering at {span:?}; type checking should have rejected it"
                )
            }
        }
    }

    /// `a && b` (is_and) or `a || b`, evaluating `b` only when needed.
    fn short_circuit(&mut self, dest: &Place, a: ExprId, b: ExprId, is_and: bool) {
        let span = self.m.expr(b).span;
        let cond = self.operand(a);
        let rhs_bb = self.new_block();
        let short_bb = self.new_block();
        let join = self.new_block();
        let (then_bb, else_bb) = if is_and {
            (rhs_bb, short_bb)
        } else {
            (short_bb, rhs_bb)
        };
        self.terminate(Terminator::Branch {
            cond,
            then_bb,
            else_bb,
        });
        self.switch_to(rhs_bb);
        self.lower_into(dest, b);
        self.goto(join);
        self.switch_to(short_bb);
        self.assign(dest, Rvalue::Use(Operand::bool(!is_and)), span);
        self.goto(join);
        self.switch_to(join);
    }

    /// The receiver argument for method `id`: the value for `self`, or a
    /// reference to the receiver for `&self` / `&mut self` (taken
    /// automatically, as in Rust). A receiver that is a reference is
    /// dereferenced as far as needed.
    fn receiver(&mut self, id: FnId, recv: ExprId) -> Operand {
        let info = self.t.fn_info(id);
        let param_ty = info.sig.params[0];
        let recv_ty = self.t.ty(recv);
        let span = self.m.expr(recv).span;
        let kind = info.receiver.expect("method has a receiver");
        match kind {
            // Already a reference of the right kind (`self` inside another
            // method): pass it on.
            ReceiverKind::Ref | ReceiverKind::RefMut if recv_ty == param_ty => self.operand(recv),
            // Borrow the value, reborrowing through references
            // (`&*self` for a `&mut self` calling a `&self` method).
            ReceiverKind::Ref | ReceiverKind::RefMut => {
                let place = self.deref_place_of(recv);
                let tmp = self.temp(param_ty);
                let wanted_mut = kind == ReceiverKind::RefMut;
                self.assign(&tmp, Rvalue::Ref(wanted_mut, place), span);
                Operand::Copy(tmp)
            }
            // A value receiver is moved before the arguments are evaluated
            // (`b.sum(b.bump())`). It is never a reference: sema rejects
            // moving out of one (E0305).
            ReceiverKind::Value => self.stable_operand(recv),
        }
    }

    /// A call to a user function whose arguments are already lowered.
    fn call_fn(&mut self, dest: &Place, id: FnId, args: Vec<Operand>, span: Span) {
        let next = self.new_block();
        self.terminate(Terminator::Call {
            callee: Callee::Fn(id.0 as usize),
            args,
            dest: dest.clone(),
            target: Some(next),
            span,
        });
        self.switch_to(next);
    }

    fn call(&mut self, dest: &Place, call: ExprId, callee: ExprId, args: &[ExprId]) {
        let span = self.m.expr(call).span;
        let (callee, args) = match self.t.res[&callee] {
            Res::Fn(id) => (Callee::Fn(id.0 as usize), self.operands(args)),
            Res::Builtin(Builtin::Panic) => {
                let ExprKind::Str(message) = &self.m.expr(args[0]).kind else {
                    unreachable!("panic argument checked to be a string literal")
                };
                let callee = Callee::Panic {
                    message: message.clone(),
                };
                self.diverge(Terminator::Call {
                    callee,
                    args: vec![],
                    dest: dest.clone(),
                    target: None,
                    span,
                });
                return;
            }
            Res::Builtin(b) => {
                let pieces = self.t.fmt[&call].clone();
                let callee = Callee::Print {
                    pieces,
                    newline: b != Builtin::Print,
                    stderr: b == Builtin::Eprintln,
                };
                (callee, self.print_operands(&args[1..]))
            }
            Res::Local(_) => unreachable!("calling a local is rejected by type checking"),
        };
        let next = self.new_block();
        self.terminate(Terminator::Call {
            callee,
            args,
            dest: dest.clone(),
            target: Some(next),
            span,
        });
        self.switch_to(next);
    }
}
