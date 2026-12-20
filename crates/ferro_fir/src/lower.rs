//! AST + `Tables` -> FIR.
//!
//! Every expression is lowered with `lower_into(dest, expr)`, which writes the
//! expression's value into `dest`. After a diverging terminator (`return`,
//! `break`, `continue`, `panic`) lowering continues in a fresh block that has
//! no predecessors; such dead blocks end in `Unreachable` unless code after
//! them adds a terminator.

use std::collections::HashMap;

use ferro_diag::Span;
use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
use ferro_syntax::Interner;
use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatKind};

use crate::fir::*;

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

const RETURN_PLACE: Place = Place { local: Local(0) };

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
        self.lower_block_into(RETURN_PLACE, &decl.body);
        self.terminate(Terminator::Return);
        FirFn {
            name: self.interner.get(info.name).to_string(),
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
        Place {
            local: self.new_local(ty, None),
        }
    }

    fn new_block(&mut self) -> BlockId {
        self.blocks.push(BasicBlock {
            stmts: vec![],
            term: Terminator::Unreachable,
        });
        BlockId(self.blocks.len() as u32 - 1)
    }

    fn assign(&mut self, place: Place, rvalue: Rvalue, span: Span) {
        let stmt = Statement {
            kind: StatementKind::Assign(place, rvalue),
            span,
        };
        self.blocks[self.cur.0 as usize].stmts.push(stmt);
    }

    fn assign_unit(&mut self, place: Place, span: Span) {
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

    // ----- lowering ------------------------------------------------------

    fn lower_block_into(&mut self, dest: Place, b: &ast::Block) {
        for stmt in &b.stmts {
            match stmt {
                ast::Stmt::Let { pat, init, .. } => match &self.m.pat(*pat).kind {
                    PatKind::Binding(name) => {
                        let id = self.t.pat_local[pat];
                        let ty = self.t.local(id).ty;
                        let name = self.interner.get(name.sym).to_string();
                        let local = self.new_local(ty, Some(name));
                        self.local_map.insert(id, local);
                        self.lower_into(Place { local }, *init);
                    }
                    PatKind::Wild => {
                        let tmp = self.temp(self.t.ty(*init));
                        self.lower_into(tmp, *init);
                    }
                },
                ast::Stmt::Expr(e) => {
                    let tmp = self.temp(self.t.ty(*e));
                    self.lower_into(tmp, *e);
                }
            }
        }
        match b.tail {
            Some(tail) => self.lower_into(dest, tail),
            None => {
                if self.locals[dest.local.0 as usize].ty == Ty::UNIT {
                    self.assign_unit(dest, b.span);
                }
            }
        }
    }

    /// Lowers `e` to an operand. Literals become constants and variables
    /// are read in place; everything else is computed into a temporary.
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
                _ => self.operand_via_temp(e),
            },
            ExprKind::Name(_) => Operand::Copy(self.place_of_name(e)),
            _ => self.operand_via_temp(e),
        }
    }

    fn operand_via_temp(&mut self, e: ExprId) -> Operand {
        let tmp = self.temp(self.t.ty(e));
        self.lower_into(tmp, e);
        Operand::Copy(tmp)
    }

    /// Like `operand`, but copies variables into a temporary so the value is
    /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
    fn stable_operand(&mut self, e: ExprId) -> Operand {
        match self.operand(e) {
            Operand::Copy(p) if matches!(self.m.expr(e).kind, ExprKind::Name(_)) => {
                let tmp = self.temp(self.locals[p.local.0 as usize].ty);
                self.assign(tmp, Rvalue::Use(Operand::Copy(p)), self.m.expr(e).span);
                Operand::Copy(tmp)
            }
            op => op,
        }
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

    fn place_of_name(&self, e: ExprId) -> Place {
        match self.t.res.get(&e) {
            Some(Res::Local(id)) => Place {
                local: self.local_map[id],
            },
            other => panic!("name expression {e:?} does not resolve to a local: {other:?}"),
        }
    }

    fn lower_into(&mut self, dest: Place, e: ExprId) {
        let span = self.m.expr(e).span;
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Char(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Name(_) => {
                let op = self.operand(e);
                self.assign(dest, Rvalue::Use(op), span);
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
            ExprKind::MethodCall(recv, _, _) => match self.t.method[&e] {
                MethodRes::Cast(ty) => {
                    let op = self.operand(*recv);
                    self.assign(dest, Rvalue::Cast(op, ty), span);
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
                let place = self.place_of_name(*lhs);
                let value = self.operand(*rhs);
                let rvalue = match op {
                    None => Rvalue::Use(value),
                    Some(op) => Rvalue::Binary(*op, Operand::Copy(place), value),
                };
                self.assign(place, rvalue, span);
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
                self.lower_block_into(tmp, body);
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
                    dest: Some(dest),
                });
                let tmp = self.temp(Ty::UNIT);
                self.lower_block_into(tmp, body);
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
                let (break_bb, loop_dest) = (frame.break_bb, frame.dest);
                match (value, loop_dest) {
                    (Some(v), Some(d)) => self.lower_into(d, *v),
                    (None, Some(d)) if self.locals[d.local.0 as usize].ty == Ty::UNIT => {
                        self.assign_unit(d, span)
                    }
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
                    Some(v) => self.lower_into(RETURN_PLACE, *v),
                    None => self.assign_unit(RETURN_PLACE, span),
                }
                self.diverge(Terminator::Return);
            }
            ExprKind::Str(_) | ExprKind::Field(..) | ExprKind::Error => {
                panic!(
                    "unexpected expression in lowering at {span:?}; type checking should have rejected it"
                )
            }
        }
    }

    /// `a && b` (is_and) or `a || b`, evaluating `b` only when needed.
    fn short_circuit(&mut self, dest: Place, a: ExprId, b: ExprId, is_and: bool) {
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

    fn call(&mut self, dest: Place, call: ExprId, callee: ExprId, args: &[ExprId]) {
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
                    dest,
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
                (callee, self.operands(&args[1..]))
            }
            Res::Local(_) => unreachable!("calling a local is rejected by type checking"),
        };
        let next = self.new_block();
        self.terminate(Terminator::Call {
            callee,
            args,
            dest,
            target: Some(next),
            span,
        });
        self.switch_to(next);
    }
}
