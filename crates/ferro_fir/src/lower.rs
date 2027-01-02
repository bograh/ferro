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
//! whole variable. `print` arguments, the operands of `+` and of
//! comparisons, `&` operands, field bases, indexed vectors, `&self`
//! receivers and scrutinees are read without moving.
//!
//! In a generic function, all of this is decided for the type parameter
//! `T` as it stands: a `T` is moved and dropped, unless its bounds say
//! that it is Copy, and auto-deref stops at it. `mono` then puts types in
//! place of `T` without looking at these decisions again.
//!
//! `v[i]` is a place with an `Index` projection; its index is computed
//! into a temporary first. Codegen checks the index wherever the place is
//! used, and a bad one panics at the location of the statement using it,
//! so lowering reads an element that is an operand into a temporary
//! right away, with the indexing expression's span.
//!
//! Lowering keeps a stack of *drop scopes*: a function's parameters, the
//! variables of each block, match arm and `if let`/`while let`, and the
//! temporaries of each statement, block tail, condition and guard. Every
//! local whose type needs dropping is recorded in its scope, and every
//! exit from a scope (its end, `break`, `continue`, `return`) drops all
//! of them, innermost first. Most of those drops are of values that were
//! moved away or never assigned on the way there; drop elaboration in
//! `ferro_borrowck` removes those, and guards the uncertain ones with
//! flags.

use std::collections::{HashMap, HashSet};

use ferro_diag::Span;
use ferro_sema::{Builtin, CallRes, Coercion, FnId, LocalId, MethodRes, Res, Tables, TraitItem};
use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PackageId, ReceiverKind};
use ferro_syntax::{Interner, Symbol};

use crate::fir::*;
use closure::Closures;

mod chan;
mod closure;
mod for_loop;
mod go;
mod mutex;
mod option;
mod panic;
mod pat;
mod rc;
mod select;
mod string;
mod vec;

pub fn lower_module(m: &Module, t: &Tables, interner: &Interner) -> FirModule {
    let mut tcx = t.tcx.clone();
    let mut closures = Closures::new(t);
    let mut fns: Vec<FirFn> = (0..t.fns.len())
        .map(|i| {
            let id = FnId(i as u32);
            let decl = t.fn_info(id).source.decl(m);
            FnLowerer::new(m, t, &mut tcx, &mut closures, interner, id).lower(decl)
        })
        .collect();
    let mut n = 0;
    while let Some((e, id)) = closures.get(n) {
        let l = FnLowerer::new(m, t, &mut tcx, &mut closures, interner, id);
        fns.push(l.lower_closure_body(e, n));
        n += 1;
    }
    let main = t.main_fn.map(|id| id.0 as usize);
    FirModule {
        fns,
        main,
        tests: t.tests.iter().map(|id| id.0 as usize).collect(),
        tcx,
        ops: HashMap::new(),
        dyn_fns: HashMap::new(),
        dyn_sigs: HashMap::new(),
    }
}

struct LoopFrame {
    break_bb: BlockId,
    continue_bb: BlockId,
    /// Where `break value` writes; `None` for `while` loops.
    dest: Option<Place>,
    /// The number of drop scopes outside the loop: `break` and `continue`
    /// drop the locals of the scopes above it.
    scope_depth: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    /// Holds variables: a function's parameters, a block's `let`s, or the
    /// bindings of a match arm, `if let` or `while let` (and the
    /// temporaries made directly in it).
    Vars,
    /// Holds only the temporaries of a statement, a block tail, a
    /// condition or a guard.
    Temps,
}

/// The locals that need dropping when control leaves a scope.
struct DropScope {
    kind: ScopeKind,
    /// In declaration order; dropped in reverse.
    locals: Vec<Local>,
    /// Set while a match guard runs: the arm's bindings are bitwise copies
    /// that still belong to the scrutinee, so leaving the arm from inside
    /// the guard must not drop them.
    suspended: bool,
}

struct FnLowerer<'a> {
    m: &'a Module,
    t: &'a Tables,
    /// The types of `t`, and those that lowering makes itself.
    tcx: &'a mut TyCtx,
    closures: &'a mut Closures,
    interner: &'a Interner,
    /// The function that is lowered, or that the closure is in.
    id: FnId,
    locals: Vec<LocalDecl>,
    blocks: Vec<BasicBlock>,
    cur: BlockId,
    /// Where each variable is: a local, or for a capture of the closure, a
    /// place in its environment.
    local_map: HashMap<LocalId, Place>,
    /// The variables that some closure takes. One that is Copy is taken
    /// because the closure changes it.
    taken: HashSet<Local>,
    loops: Vec<LoopFrame>,
    scopes: Vec<DropScope>,
}

fn return_place() -> Place {
    Place::local(Local(0))
}

impl<'a> FnLowerer<'a> {
    fn new(
        m: &'a Module,
        t: &'a Tables,
        tcx: &'a mut TyCtx,
        closures: &'a mut Closures,
        interner: &'a Interner,
        id: FnId,
    ) -> Self {
        FnLowerer {
            m,
            t,
            tcx,
            closures,
            interner,
            id,
            locals: vec![],
            blocks: vec![],
            cur: BlockId(0),
            local_map: HashMap::new(),
            taken: HashSet::new(),
            loops: vec![],
            scopes: vec![],
        }
    }

    fn lower(mut self, decl: &ast::FnDecl) -> FirFn {
        let info = &self.t.fns[self.id.0 as usize];
        self.locals.push(LocalDecl {
            ty: info.sig.ret,
            name: None,
        });
        self.push_scope(ScopeKind::Vars);
        for &p in &info.params {
            self.variable(p);
        }
        self.cur = self.new_block();
        if let Some(body) = &decl.body {
            self.lower_block_into(&return_place(), body);
            self.pop_scope(body.span);
            self.terminate(Terminator::Return);
        }
        let base = self.interner.get(info.name);
        let (symbol, trait_method) = match (info.trait_item, info.owner) {
            (Some(TraitItem::Decl(t, n)), _) => (format!("t{}_{base}", t.0), Some((t, n))),
            // Two traits can have a method with the same name.
            (Some(TraitItem::Impl(id)), _) => (format!("i{}_{base}", id.0), None),
            (None, Some(owner)) => {
                let (adt, _) = self.tcx.adt_of(owner).expect("a struct or enum");
                (format!("m{}_{base}", adt.0), None)
            }
            // Two packages can have a function with the same name.
            (None, None) => match self.m.origins[info.source.item()].package {
                PackageId::ROOT => (format!("f_{base}"), None),
                PackageId(p) => (format!("f{p}_{base}"), None),
            },
        };
        FirFn {
            name: self.fn_name(self.id),
            symbol,
            package: self.m.origins[info.source.item()].package,
            span: decl.name.span,
            generics: info.generics.clone(),
            trait_method,
            type_args: vec![],
            param_count: info.params.len(),
            ret_ty: info.sig.ret,
            locals: self.locals,
            blocks: self.blocks,
        }
    }

    /// The name of a function of the program: `area`, or `Rect.area`.
    fn fn_name(&self, id: FnId) -> String {
        let info = self.t.fn_info(id);
        let base = self.interner.get(info.name);
        match (info.trait_item, info.owner) {
            (Some(TraitItem::Decl(t, _)), _) => {
                format!("{}.{base}", self.tcx.trait_def(t).name)
            }
            (_, Some(owner)) => format!("{}.{base}", self.owner_name(owner)),
            (_, None) => base.to_string(),
        }
    }

    /// The type of an `impl` block in the name of its functions: without
    /// type arguments, which `FirFn::full_name` adds.
    fn owner_name(&self, ty: Ty) -> String {
        match self.tcx.kind(ty) {
            TyKind::Adt(id) => self.tcx.adt(*id).name.clone(),
            TyKind::Vec(_) => "Vec".to_string(),
            TyKind::Box(_) => "Box".to_string(),
            TyKind::Rc(_) => "Rc".to_string(),
            _ => self.tcx.display(ty),
        }
    }

    // ----- builders ------------------------------------------------------

    /// A new local for the variable `id`, dropped at the end of the
    /// innermost variable scope.
    fn variable(&mut self, id: LocalId) -> Place {
        let info = self.t.local(id);
        let name = self.interner.get(info.name).to_string();
        let local = self.new_local(info.ty, Some(name));
        self.register(local, ScopeKind::Vars);
        if self.closures.takes(id) {
            self.taken.insert(local);
        }
        let place = Place::local(local);
        self.local_map.insert(id, place.clone());
        place
    }

    fn new_local(&mut self, ty: Ty, name: Option<String>) -> Local {
        self.locals.push(LocalDecl { ty, name });
        Local(self.locals.len() as u32 - 1)
    }

    /// A new temporary, dropped at the end of the innermost scope.
    fn temp(&mut self, ty: Ty) -> Place {
        let local = self.new_local(ty, None);
        self.register(local, ScopeKind::Temps);
        Place::local(local)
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

    // ----- drop scopes ---------------------------------------------------

    fn push_scope(&mut self, kind: ScopeKind) {
        self.scopes.push(DropScope {
            kind,
            locals: vec![],
            suspended: false,
        });
    }

    /// Records `local` for dropping: a variable in the innermost `Vars`
    /// scope, a temporary in the innermost scope.
    fn register(&mut self, local: Local, kind: ScopeKind) {
        if !self.tcx.needs_drop(self.locals[local.0 as usize].ty) {
            return;
        }
        let scope = self
            .scopes
            .iter_mut()
            .rev()
            .find(|s| kind == ScopeKind::Temps || s.kind == kind)
            .expect("the function scope holds variables");
        scope.locals.push(local);
    }

    /// Ends the innermost scope, dropping its locals.
    fn pop_scope(&mut self, span: Span) {
        let depth = self.scopes.len() - 1;
        self.drop_scopes_from(depth, span);
        self.scopes.pop();
    }

    /// Drops the locals of every scope from `depth` up, innermost first,
    /// for leaving them all.
    fn drop_scopes_from(&mut self, depth: usize, span: Span) {
        let locals: Vec<Local> = self.scopes[depth..]
            .iter()
            .rev()
            .filter(|s| !s.suspended)
            .flat_map(|s| s.locals.iter().rev().copied())
            .collect();
        for local in locals {
            self.drop_place(Place::local(local), span);
        }
    }

    fn drop_place(&mut self, place: Place, span: Span) {
        self.push(StatementKind::Drop { place, flag: None }, span);
    }

    /// Lowers `e` to an operand in a scope of its own, so that its
    /// temporaries are dropped before the operand is used: a condition or
    /// a guard, which is Copy.
    fn scoped_operand(&mut self, e: ExprId) -> Operand {
        self.push_scope(ScopeKind::Temps);
        let mut op = self.spanned_operand(e);
        let has_drops = !self.scopes.last().unwrap().locals.is_empty();
        if has_drops && let Operand::Copy(_) = op {
            // The place may be inside a temporary about to be dropped.
            let tmp = self.temp(self.t.value_ty(e));
            self.assign(&tmp, Rvalue::Use(op), self.m.expr(e).span);
            op = Operand::Copy(tmp);
        }
        self.pop_scope(self.m.expr(e).span);
        op
    }

    /// Lowers `e` into `dest` in a scope of its own: a statement, a block
    /// tail or an arm body, whose temporaries are dropped at its end.
    fn lower_scoped(&mut self, dest: &Place, e: ExprId) {
        self.push_scope(ScopeKind::Temps);
        self.lower_into(dest, e);
        self.pop_scope(self.m.expr(e).span);
    }

    fn place_is_unit(&self, place: &Place) -> bool {
        place.proj.is_empty() && self.locals[place.local.0 as usize].ty == Ty::UNIT
    }

    // ----- blocks and patterns -------------------------------------------

    fn lower_block_into(&mut self, dest: &Place, b: &ast::Block) {
        self.push_scope(ScopeKind::Vars);
        for stmt in &b.stmts {
            self.push_scope(ScopeKind::Temps);
            let span = match stmt {
                ast::Stmt::Let {
                    pat, init, span, ..
                } => {
                    self.lower_let(*pat, *init);
                    if self.is_for_never(*pat) {
                        // What follows may use its variables.
                        self.pop_scope(*span);
                        self.pop_scope(b.span);
                        return;
                    }
                    *span
                }
                ast::Stmt::Expr(e) => {
                    // The value is discarded at the end of the statement.
                    let tmp = self.temp(self.t.value_ty(*e));
                    self.lower_into(&tmp, *e);
                    self.m.expr(*e).span
                }
            };
            self.pop_scope(span);
        }
        match b.tail {
            Some(tail) if self.t.stmt_tails.contains(&tail) => {
                // A statement: its value, such as the task of a `go`, is
                // dropped at its end.
                self.push_scope(ScopeKind::Temps);
                let tmp = self.temp(self.t.value_ty(tail));
                self.lower_into(&tmp, tail);
                self.pop_scope(self.m.expr(tail).span);
                if self.place_is_unit(dest) {
                    self.assign_unit(dest, b.span);
                }
            }
            Some(tail) => self.lower_scoped(dest, tail),
            None => {
                if self.place_is_unit(dest) {
                    self.assign_unit(dest, b.span);
                }
            }
        }
        self.pop_scope(b.span);
    }

    // ----- operands and places -------------------------------------------

    /// True for expressions that name a memory location: `x`, `x.0`,
    /// `v[i]`.
    fn is_place_expr(&self, e: ExprId) -> bool {
        if self.t.variant.contains_key(&e)
            || self.t.fn_values.contains_key(&e)
            || self.t.dyn_values.contains_key(&e)
        {
            return false;
        }
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => true,
            ExprKind::TupleField(base, _, _)
            | ExprKind::Field(base, _)
            | ExprKind::Index(base, _) => self.is_place_expr(*base),
            // What a reference points to is a place, wherever the
            // reference came from.
            ExprKind::Deref(_) => true,
            _ => false,
        }
    }

    /// The place `e` denotes. Expressions that aren't places (`f().0`) are
    /// first evaluated into a temporary.
    fn place_of(&mut self, e: ExprId) -> Place {
        if self.t.dyn_values.contains_key(&e) {
            return self.temp_of(e);
        }
        self.unconverted_place(e)
    }

    /// `place_of` for the value before it becomes a `dyn` type.
    fn unconverted_place(&mut self, e: ExprId) -> Place {
        if self.t.variant.contains_key(&e) || self.t.fn_values.contains_key(&e) {
            return self.temp_of(e);
        }
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => match self.t.res.get(&e) {
                Some(Res::Local(id)) => self.local_map[id].clone(),
                other => panic!("name expression {e:?} does not resolve to a local: {other:?}"),
            },
            ExprKind::TupleField(base, index, _) => {
                self.deref_place_of(*base).project(Proj::Field(*index))
            }
            ExprKind::Field(base, name) => {
                let base_ty = self.t.value_ty(*base);
                let index = self.field_index(self.tcx.auto_deref(base_ty), name.sym);
                self.deref_place_of(*base).project(Proj::Field(index))
            }
            ExprKind::Deref(base) => self.place_of(*base).project(Proj::Deref),
            ExprKind::Index(base, index) => {
                let vec = self.deref_place_of(*base);
                let i = self.temp(Ty::I64);
                self.lower_into(&i, *index);
                vec.project(Proj::Index(i.local))
            }
            _ => self.temp_of(e),
        }
    }

    /// The span for a statement that uses `place`, the place of `e`, from
    /// an expression with span `span`: `e`'s own, if the place has an
    /// index, so that a bad index panics at the indexing expression
    /// (`&v[9]` at `v[9]`, not at the `&`).
    fn place_span(&self, place: &Place, e: ExprId, span: Span) -> Span {
        if place.index_locals().next().is_some() {
            self.m.expr(e).span
        } else {
            span
        }
    }

    /// The place of `e`, dereferenced through every reference, box and
    /// `Rc`: fields and methods are reached through them automatically.
    fn deref_place_of(&mut self, e: ExprId) -> Place {
        let mut place = self.place_of(e);
        let mut ty = self.t.value_ty(e);
        while let Some(inner) = self.tcx.deref_target(ty) {
            place = place.project(Proj::Deref);
            ty = inner;
        }
        place
    }

    /// The place of `e`, dereferenced through every reference but not
    /// through boxes or `Rc`s: what `.clone()` copies.
    fn strip_refs_place_of(&mut self, e: ExprId) -> Place {
        let mut place = self.place_of(e);
        let mut ty = self.t.value_ty(e);
        while let Some((inner, _)) = self.tcx.pointee(ty) {
            place = place.project(Proj::Deref);
            ty = inner;
        }
        place
    }

    /// The declaration-order index of field `sym` in struct type `ty`.
    fn field_index(&self, ty: Ty, sym: Symbol) -> u32 {
        let (_, def) = self.tcx.adt_of(ty).expect("field access on a struct");
        def.field_index(sym).expect("field checked by sema") as u32
    }

    fn temp_of(&mut self, e: ExprId) -> Place {
        let tmp = self.temp(self.t.value_ty(e));
        self.lower_into(&tmp, e);
        tmp
    }

    /// Reads all of `place`, of type `ty`, in a consuming position: a copy
    /// for Copy types, a move otherwise.
    fn read(&self, place: Place, ty: Ty) -> Operand {
        if self.tcx.is_copy(ty) {
            Operand::Copy(place)
        } else {
            Operand::Move(place)
        }
    }

    /// Lowers `e`, which is in a consuming position, to an operand.
    /// Literals become constants and places are read in place; everything
    /// else is computed into a temporary.
    fn operand(&mut self, e: ExprId) -> Operand {
        let ty = self.t.value_ty(e);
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
                if self.tcx.is_copy(ty) && place.index_locals().next().is_some() {
                    // Read the element now, so a bad index panics here.
                    let tmp = self.temp(ty);
                    let span = self.m.expr(e).span;
                    self.assign(&tmp, Rvalue::Use(Operand::Copy(place)), span);
                    return Operand::Copy(tmp);
                }
                self.read(place, ty)
            }
        }
    }

    /// True if `place` is part of a local that can be moved: one whose
    /// type isn't Copy (`s`, `c.name`, `c.age`), or a number that a closure
    /// takes.
    fn in_movable_local(&self, place: &Place) -> bool {
        !self.tcx.is_copy(self.locals[place.local.0 as usize].ty)
            || self.taken.contains(&place.local)
    }

    /// Like `operand`, but a place in a local that can be moved is read
    /// into a temporary first, with `e`'s span. A call, aggregate or
    /// branch that read the place itself would be the only statement
    /// using the local, so E0301 for a moved local would point at the
    /// whole call (`take(c)`) instead of at the operand (`c`).
    fn spanned_operand(&mut self, e: ExprId) -> Operand {
        let op = self.operand(e);
        match &op {
            Operand::Copy(p) | Operand::Move(p)
                if self.is_place_expr(e) && self.in_movable_local(p) =>
            {
                let ty = self.t.value_ty(e);
                let tmp = self.temp(ty);
                self.assign(&tmp, Rvalue::Use(op), self.m.expr(e).span);
                self.read(tmp, ty)
            }
            _ => op,
        }
    }

    /// Like `operand`, but copies places into a temporary so the value is
    /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
    fn stable_operand(&mut self, e: ExprId) -> Operand {
        if self.is_place_expr(e) {
            let ty = self.t.value_ty(e);
            let place = self.place_of(e);
            let tmp = self.temp(ty);
            let value = self.read(place, ty);
            self.assign(&tmp, Rvalue::Use(value), self.m.expr(e).span);
            return self.read(tmp, ty);
        }
        self.operand(e)
    }

    /// Lowers a list of operands left to right; all but the last are
    /// stable, and the last is spanned. A call argument that sema
    /// converts to another reference type is passed as a reborrow (see
    /// `reborrow`).
    fn operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
        let n = es.len();
        es.iter()
            .enumerate()
            .map(|(i, &e)| {
                if let Some(&c) = self.t.coercions.get(&e) {
                    self.reborrow(e, c)
                } else if i + 1 < n {
                    self.stable_operand(e)
                } else {
                    self.spanned_operand(e)
                }
            })
            .collect()
    }

    /// The reference argument `e` converted to the parameter type
    /// `c.to`: a new borrow of the place `e` points to, looking through
    /// `c.boxes` boxes and `Rc`s. `r` becomes `&*r` (or `&mut *r`), `l: &Box[T]`
    /// becomes `&**l`, and `&b` with `b: Box[T]` becomes `&*b`. A
    /// reference to a function becomes the function, borrowed. If `c.to` is
    /// a reference to a `dyn` type, what the place holds may still have to
    /// become one.
    fn reborrow(&mut self, e: ExprId, c: Coercion) -> Operand {
        let span = self.m.expr(e).span;
        let place = match self.m.expr(e).kind {
            ExprKind::Ref(_, a) => self.place_of(a),
            _ => self.place_of(e).project(Proj::Deref),
        };
        let span = match self.m.expr(e).kind {
            ExprKind::Ref(_, a) => self.place_span(&place, a, span),
            _ => span,
        };
        let place = (0..c.boxes).fold(place, |p, _| p.project(Proj::Deref));
        if let Some((to, mutable)) = self.tcx.pointee(c.to)
            && self.tcx.dyn_of(to).is_some()
            && self.place_ty(&place) != to
        {
            let ty = self.place_ty(&place);
            let ty = self.tcx.intern(TyKind::Ref(mutable, ty));
            let borrowed = self.temp(ty);
            self.assign(&borrowed, Rvalue::Ref(mutable, place), span);
            let tmp = self.temp(c.to);
            let value = Rvalue::Dyn(Operand::Copy(borrowed), c.to);
            self.assign(&tmp, value, span);
            return Operand::Copy(tmp);
        }
        let tmp = self.temp(c.to);
        let borrow = if let Some(f) = self.tcx.fn_ty(c.to) {
            Rvalue::FnRef(f.mutable, place)
        } else {
            let (_, mutable) = self.tcx.pointee(c.to).expect("coerced to a reference");
            Rvalue::Ref(mutable, place)
        };
        self.assign(&tmp, borrow, span);
        Operand::Copy(tmp)
    }

    /// Operands that are only borrowed, left to right: the arguments of
    /// `print`/`println`/`eprintln`/`format`/`panic` and the operands of `+`
    /// and of comparisons that aren't Copy. Copy values are read as for
    /// `operands`, and other values are read where they are, without
    /// moving. An element of a vector is borrowed right away, so that a bad
    /// index panics at the indexing expression, before the later operands
    /// are evaluated; so is a place in a local that can be moved, so that
    /// E0301 points at the operand (see `spanned_operand`).
    fn borrowed_operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
        let n = es.len();
        es.iter()
            .enumerate()
            .map(|(i, &e)| {
                let ty = self.t.value_ty(e);
                if !self.tcx.is_copy(ty) {
                    let place = self.place_of(e);
                    let borrow = place.index_locals().next().is_some()
                        || (self.is_place_expr(e) && self.in_movable_local(&place));
                    if !borrow {
                        return Operand::Copy(place);
                    }
                    let ref_ty = self.tcx.intern(TyKind::Ref(false, ty));
                    let r = self.temp(ref_ty);
                    self.assign(&r, Rvalue::Ref(false, place), self.m.expr(e).span);
                    Operand::Copy(r.project(Proj::Deref))
                } else if i + 1 < n {
                    self.stable_operand(e)
                } else {
                    self.spanned_operand(e)
                }
            })
            .collect()
    }

    /// The operands of a binary operator. Strings, and values of a type
    /// parameter, are compared and joined where they are.
    fn compared_operands(&mut self, a: ExprId, b: ExprId) -> [Operand; 2] {
        let is_copy = |e| self.tcx.is_copy(self.t.value_ty(e));
        let ops = if is_copy(a) && is_copy(b) {
            self.operands(&[a, b])
        } else {
            self.borrowed_operands(&[a, b])
        };
        <[Operand; 2]>::try_from(ops).unwrap()
    }

    // ----- expressions ---------------------------------------------------

    /// Writes the value of `e` into `dest`.
    fn lower_into(&mut self, dest: &Place, e: ExprId) {
        let Some(&ty) = self.t.dyn_values.get(&e) else {
            self.lower_unconverted(dest, e);
            return;
        };
        // The value as it is, and then with its table.
        let tmp = self.temp(self.t.ty(e));
        self.lower_unconverted(&tmp, e);
        let span = self.m.expr(e).span;
        self.assign(dest, Rvalue::Dyn(Operand::Move(tmp), ty), span);
    }

    /// `lower_into` for the value before it becomes a `dyn` type.
    fn lower_unconverted(&mut self, dest: &Place, e: ExprId) {
        let span = self.m.expr(e).span;
        if let Some(&(ty, variant)) = self.t.variant.get(&e) {
            let ops = match &self.m.expr(e).kind {
                ExprKind::Call(_, args) | ExprKind::MethodCall(_, _, args) => self.operands(args),
                _ => vec![],
            };
            self.assign(dest, Rvalue::Variant(ty, variant, ops), span);
            return;
        }
        if let Some(&id) = self.t.fn_values.get(&e) {
            let value = Rvalue::FnValue {
                func: id.0 as usize,
                args: self.type_args(e),
                ty: self.t.ty(e),
            };
            self.assign(dest, value, span);
            return;
        }
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Char(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit => {
                let op = self.operand(e);
                self.assign(dest, Rvalue::Use(op), span);
            }
            ExprKind::Name(_)
            | ExprKind::TupleField(..)
            | ExprKind::Field(..)
            | ExprKind::Deref(_)
            | ExprKind::Index(..) => {
                let place = self.unconverted_place(e);
                let op = self.read(place, self.t.ty(e));
                self.assign(dest, Rvalue::Use(op), span);
            }
            ExprKind::Ref(mutable, a) => {
                let place = self.place_of(*a);
                // `&(return 1)` never makes a reference.
                if self.t.ty(e) != Ty::NEVER {
                    let span = self.place_span(&place, *a, span);
                    self.assign(dest, Rvalue::Ref(*mutable, place), span);
                }
            }
            ExprKind::VecLit(elems) => {
                let ops = self.operands(elems);
                let ty = self.t.ty(e);
                // `vec[return 1]` never makes a vector.
                if ty != Ty::NEVER {
                    self.assign(dest, Rvalue::Vec(ty, ops), span);
                }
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
            ExprKind::MethodCall(recv, name, args) => match self.t.method[&e] {
                MethodRes::Cast(ty) => {
                    let op = self.operand(*recv);
                    self.assign(dest, Rvalue::Cast(op, ty), span);
                }
                MethodRes::Method(id) => {
                    let mut ops = vec![self.receiver(e, id, *recv)];
                    ops.extend(self.operands(args));
                    self.call_fn(dest, e, id, ops, span);
                }
                MethodRes::Assoc(id) => {
                    let ops = self.operands(args);
                    self.call_fn(dest, e, id, ops, span);
                }
                MethodRes::Op(op, ty) => {
                    let sig = self.tcx.op_sig(op, ty);
                    let mut ops = vec![self.borrowed_receiver(*recv, sig.params[0])];
                    ops.extend(self.operands(args));
                    self.emit_call(dest, Callee::Op(op, ty), ops, span);
                }
                MethodRes::OpFn(op, ty) => {
                    let ops = self.operands(args);
                    self.emit_call(dest, Callee::Op(op, ty), ops, span);
                }
                MethodRes::Clone => {
                    let place = self.strip_refs_place_of(*recv);
                    self.assign(dest, Rvalue::Clone(place), span);
                }
                MethodRes::BoxNew => {
                    if self.t.value_ty(args[0]) == Ty::NEVER {
                        // `Box.new(return 3)`: nothing to box.
                        self.temp_of(args[0]);
                        return;
                    }
                    let mut op = self.operand(args[0]);
                    // A `fn` in a `Box[mut fn(..)]` is one before it is
                    // boxed: the box has the type of its contents.
                    let inner = self.tcx.box_inner(self.t.ty(e)).expect("a box");
                    if self.t.value_ty(args[0]) != inner {
                        let tmp = self.temp(inner);
                        self.assign(&tmp, Rvalue::Use(op), span);
                        op = self.read(tmp, inner);
                    }
                    self.assign(dest, Rvalue::BoxNew(op), span);
                }
                MethodRes::MemSwap => self.call_mem(dest, Callee::MemSwap, args, span),
                MethodRes::MemReplace => self.call_mem(dest, Callee::MemReplace, args, span),
                MethodRes::MemTake => self.call_mem(dest, Callee::MemTake, args, span),
                MethodRes::MemDrop => {
                    let ty = self.t.value_ty(args[0]);
                    if ty == Ty::NEVER {
                        // `std.mem.drop(return)`: nothing to drop.
                        self.temp_of(args[0]);
                        return;
                    }
                    // Moved to a temporary of its own, which is dropped
                    // here and not again at the end of the statement.
                    let op = self.operand(args[0]);
                    let tmp = self.temp(ty);
                    self.assign(&tmp, Rvalue::Use(op), span);
                    if self.tcx.needs_drop(ty) {
                        self.drop_place(tmp, span);
                    }
                    self.assign_unit(dest, span);
                }
                MethodRes::TaskJoin => self.lower_join(dest, *recv, span),
                MethodRes::Time(f) => self.lower_time(dest, f, args, span),
                MethodRes::Process(f) => {
                    let ops = self.operands(args);
                    let never = f == ProcessFn::Exit;
                    self.emit_call_to(dest, Callee::Process(f), ops, span, never);
                }
                MethodRes::StringNew => self.assign(dest, Rvalue::Str(String::new()), span),
                MethodRes::String(m) => self.lower_string_method(dest, m, *recv, args, span),
                MethodRes::Rc(f) => self.lower_rc_fn(dest, f, args, span),
                MethodRes::Chan(m) => self.lower_chan_method(dest, m, *recv, args, span),
                MethodRes::Mutex(f) => self.lower_mutex_fn(dest, f, e, *recv, args, span),
                MethodRes::VecNew => self.assign(dest, Rvalue::Vec(self.t.ty(e), vec![]), span),
                MethodRes::Vec(m) => self.lower_vec_method(dest, m, *recv, args, span),
                MethodRes::BoxInner => {
                    if self.tcx.box_inner(self.t.value_ty(args[0])).is_none() {
                        // `Box.into_inner(return)`: nothing to unbox.
                        self.temp_of(args[0]);
                        return;
                    }
                    let op = self.operand(args[0]);
                    self.assign(dest, Rvalue::BoxInner(op), span);
                }
                MethodRes::IsVariant(vi) => self.lower_is_variant(dest, *recv, vi, span),
                MethodRes::Unwrap => self.lower_unwrap(dest, e, *recv),
                MethodRes::UnwrapOr => self.lower_unwrap_or(dest, *recv, args[0], span),
                MethodRes::VariantToOption(vi) => self.lower_variant_to_option(dest, e, *recv, vi),
                MethodRes::EnumFn(m) => self.lower_enum_fn(dest, m, e, *recv, args[0]),
                MethodRes::VecFn(m) => self.lower_vec_fn(dest, m, *recv, args, span),
                MethodRes::Field { index, .. } => {
                    let args = self.stable_operands(args);
                    let function = self.deref_place_of(*recv).project(Proj::Field(index));
                    let at = self.m.expr(*recv).span.to(name.span);
                    self.call_value(dest, function, at, args, span);
                }
            },
            ExprKind::Binary(ast::BinOp::And, a, b) => self.short_circuit(dest, *a, *b, true),
            ExprKind::Binary(ast::BinOp::Or, a, b) => self.short_circuit(dest, *a, *b, false),
            ExprKind::Binary(op, a, b) => {
                let [l, r] = self.compared_operands(*a, *b);
                self.assign(dest, Rvalue::Binary(*op, l, r), span);
            }
            ExprKind::Assign(Some(_), lhs, rhs) if self.t.value_ty(*lhs) == Ty::STRING => {
                self.lower_string_append(*lhs, *rhs, span);
                self.assign_unit(dest, span);
            }
            ExprKind::Assign(op, lhs, rhs) => {
                let place = self.place_of(*lhs);
                let mut value = self.operand(*rhs);
                let ty = self.t.value_ty(*lhs);
                if op.is_none() && self.tcx.needs_drop(ty) {
                    // The old value is dropped after the new one is
                    // computed. A new value read from the variable being
                    // assigned (`p = p`) is moved out of it first.
                    if let Operand::Copy(p) | Operand::Move(p) = &value
                        && p.local == place.local
                    {
                        let tmp = self.temp(ty);
                        let read = self.read(p.clone(), ty);
                        self.assign(&tmp, Rvalue::Use(read), span);
                        value = Operand::Move(tmp);
                    }
                    self.drop_place(place.clone(), span);
                }
                let rvalue = match op {
                    None => Rvalue::Use(value),
                    Some(op) => Rvalue::Binary(*op, Operand::Copy(place.clone()), value),
                };
                self.assign(&place, rvalue, span);
                self.assign_unit(dest, span);
            }
            ExprKind::Call(callee, args) => self.call(dest, e, *callee, args),
            ExprKind::Go(inner) => self.lower_go(dest, e, *inner, span),
            ExprKind::Try(a) => self.lower_try(dest, *a, span),
            ExprKind::If(cond, then, els) => {
                let cond = self.scoped_operand(*cond);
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
            ExprKind::Select(arms) => self.lower_select(dest, arms, span),
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.lower_if_let(dest, *pat, *scrut, then, *els)
            }
            ExprKind::WhileLet(pat, scrut, body) => {
                self.lower_while_let(dest, span, *pat, *scrut, body)
            }
            ExprKind::For(pat, target, body) => self.lower_for(dest, span, *pat, *target, body),
            ExprKind::While(cond, body) => {
                let head = self.new_block();
                let body_bb = self.new_block();
                let exit = self.new_block();
                self.goto(head);
                self.switch_to(head);
                let cond = self.scoped_operand(*cond);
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
                    scope_depth: self.scopes.len(),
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
                    scope_depth: self.scopes.len(),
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
                let (break_bb, loop_dest, depth) =
                    (frame.break_bb, frame.dest.clone(), frame.scope_depth);
                match (value, loop_dest) {
                    (Some(v), Some(d)) => self.lower_into(&d, *v),
                    (None, Some(d)) if self.place_is_unit(&d) => self.assign_unit(&d, span),
                    (Some(_), None) => {
                        unreachable!("break with a value outside `loop` after type checking")
                    }
                    // `break` without a value: nothing to store.
                    (None, _) => {}
                }
                self.drop_scopes_from(depth, span);
                self.diverge(Terminator::Goto(break_bb));
            }
            ExprKind::Continue => {
                let frame = self
                    .loops
                    .last()
                    .expect("`continue` outside loop after type checking");
                let (target, depth) = (frame.continue_bb, frame.scope_depth);
                self.drop_scopes_from(depth, span);
                self.diverge(Terminator::Goto(target));
            }
            ExprKind::Return(value) => {
                match value {
                    Some(v) => self.lower_into(&return_place(), *v),
                    None => self.assign_unit(&return_place(), span),
                }
                self.drop_scopes_from(0, span);
                self.diverge(Terminator::Return);
            }
            ExprKind::Str(text) => self.assign(dest, Rvalue::Str(text.clone()), span),
            ExprKind::Closure(_) => self.lower_closure(dest, e, span),
            ExprKind::TypeArgs(..) | ExprKind::Type(_) | ExprKind::Error => {
                panic!(
                    "unexpected expression in lowering at {span:?}; type checking should have rejected it"
                )
            }
        }
    }

    /// `a && b` (is_and) or `a || b`, evaluating `b` only when needed.
    fn short_circuit(&mut self, dest: &Place, a: ExprId, b: ExprId, is_and: bool) {
        let span = self.m.expr(b).span;
        let cond = self.spanned_operand(a);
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
        self.lower_scoped(dest, b);
        self.goto(join);
        self.switch_to(short_bb);
        self.assign(dest, Rvalue::Use(Operand::bool(!is_and)), span);
        self.goto(join);
        self.switch_to(join);
    }

    /// The receiver argument for method `id`, called by `call`: the value
    /// for `self`, or a reference to the receiver for `&self` / `&mut self`
    /// (taken automatically, as in Rust). A receiver that is a reference is
    /// dereferenced as far as needed.
    fn receiver(&mut self, call: ExprId, id: FnId, recv: ExprId) -> Operand {
        let info = self.t.fn_info(id);
        // `&Stack[T]` in the declaration is `&Stack[int]` in this call.
        let type_args = self.type_args(call);
        let map = info.generics.iter().copied().zip(type_args).collect();
        let param_ty = self.tcx.subst(info.sig.params[0], &map);
        match info.receiver.expect("method has a receiver") {
            ReceiverKind::Ref | ReceiverKind::RefMut => self.borrowed_receiver(recv, param_ty),
            // A value receiver is moved before the arguments are evaluated
            // (`b.sum(b.bump())`). Behind a reference or in a box it is a
            // copy: sema rejects moving out of one (E0305, E0306).
            ReceiverKind::Value if self.t.value_ty(recv) == param_ty => self.stable_operand(recv),
            ReceiverKind::Value => {
                let place = self.place_down_to(recv, param_ty);
                let tmp = self.temp(param_ty);
                let copy = Rvalue::Use(Operand::Copy(place));
                self.assign(&tmp, copy, self.m.expr(recv).span);
                Operand::Copy(tmp)
            }
        }
    }

    /// The place of `e`, dereferenced until its type is `ty`: a method can
    /// belong to a `Box[T]` or to the `T` in it.
    fn place_down_to(&mut self, e: ExprId, ty: Ty) -> Place {
        let mut place = self.place_of(e);
        let mut at = self.t.value_ty(e);
        while at != ty
            && let Some(inner) = self.tcx.deref_target(at)
        {
            place = place.project(Proj::Deref);
            at = inner;
        }
        place
    }

    /// The receiver `recv` of a method that takes `&self` or `&mut self`,
    /// as the reference type `param_ty`.
    fn borrowed_receiver(&mut self, recv: ExprId, param_ty: Ty) -> Operand {
        // Already a reference of the right kind (`self` inside another
        // method): pass it on.
        if self.t.value_ty(recv) == param_ty {
            return self.operand(recv);
        }
        // Borrow the value, reborrowing through references (`&*self` for
        // a `&mut self` calling a `&self` method).
        let (self_ty, mutable) = self.tcx.pointee(param_ty).expect("a reference receiver");
        let place = self.place_down_to(recv, self_ty);
        let tmp = self.temp(param_ty);
        self.assign(&tmp, Rvalue::Ref(mutable, place), self.m.expr(recv).span);
        Operand::Copy(tmp)
    }

    /// A call to a user function whose arguments are already lowered.
    fn call_fn(&mut self, dest: &Place, call: ExprId, id: FnId, args: Vec<Operand>, span: Span) {
        let type_args = self.type_args(call);
        self.emit_call(dest, Callee::Fn(id.0 as usize, type_args), args, span);
    }

    /// A call to `callee`, a function of `std.mem`.
    fn call_mem(&mut self, dest: &Place, callee: Callee, args: &[ExprId], span: Span) {
        let ops = self.operands(args);
        self.emit_call(dest, callee, ops, span);
    }

    /// The type arguments of `call`; none unless it calls a generic
    /// function.
    fn type_args(&self, call: ExprId) -> Vec<Ty> {
        self.t.type_args.get(&call).cloned().unwrap_or_default()
    }

    /// A call, continuing in a new block if it returns. A call of a
    /// function that returns `!` ends the path, as `panic` does.
    fn emit_call(&mut self, dest: &Place, callee: Callee, args: Vec<Operand>, span: Span) {
        let never = self.never_returns(&callee);
        self.emit_call_to(dest, callee, args, span, never);
    }

    /// `emit_call`, where the caller says whether `callee` never returns.
    fn emit_call_to(
        &mut self,
        dest: &Place,
        callee: Callee,
        args: Vec<Operand>,
        span: Span,
        never: bool,
    ) {
        if never {
            self.diverge(Terminator::Call {
                callee,
                args,
                dest: dest.clone(),
                target: None,
                span,
            });
            return;
        }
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

    /// Whether `callee` is a function, or a function value, whose result
    /// type is `!`. The closures, which are numbered after the functions,
    /// are called through `call_once`, which knows.
    fn never_returns(&self, callee: &Callee) -> bool {
        let ret = match callee {
            Callee::Fn(id, _) => match self.t.fns.get(*id) {
                Some(f) => f.sig.ret,
                None => return false,
            },
            Callee::Value(place) => match self.tcx.fn_ty(self.place_ty(place)) {
                Some(f) => f.ret,
                None => return false,
            },
            _ => return false,
        };
        ret == Ty::NEVER
    }

    /// Like `operands`, but all are stable: for arguments with something
    /// left to evaluate after them.
    fn stable_operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
        es.iter()
            .map(|&e| match self.t.coercions.get(&e) {
                Some(&c) => self.reborrow(e, c),
                None => self.stable_operand(e),
            })
            .collect()
    }

    /// Calls the function value at `function`, which the source names at
    /// `at`, looking through references and boxes. It is borrowed for the
    /// call, after the arguments are evaluated, by a statement of its own:
    /// so a moved function and a bad index are reported at `at`, not at
    /// the whole call.
    fn call_value(
        &mut self,
        dest: &Place,
        function: Place,
        at: Span,
        args: Vec<Operand>,
        span: Span,
    ) {
        let (mut place, mut ty) = (function.clone(), self.place_ty(&function));
        while let Some(inner) = self.tcx.deref_target(ty) {
            place = place.project(Proj::Deref);
            ty = inner;
        }
        let mut f = self.tcx.fn_ty(ty).expect("a function");
        let callee = if f.borrowed {
            place
        } else {
            let mutable = f.mutable;
            f.borrowed = true;
            let borrowed = self.tcx.intern_fn(f);
            let tmp = self.temp(borrowed);
            self.assign(&tmp, Rvalue::FnRef(mutable, place), at);
            tmp
        };
        self.emit_call(dest, Callee::Value(callee), args, span);
    }

    fn call(&mut self, dest: &Place, call: ExprId, callee: ExprId, args: &[ExprId]) {
        let span = self.m.expr(call).span;
        let (callee, args) = match self.t.call_res(self.m, call, callee) {
            CallRes::Expr(f) => {
                let args = self.stable_operands(args);
                let function = self.place_of(f);
                let at = self.m.expr(f).span;
                self.call_value(dest, function, at, args, span);
                return;
            }
            CallRes::Fn(id) => {
                let callee = Callee::Fn(id.0 as usize, self.type_args(call));
                (callee, self.operands(args))
            }
            CallRes::Builtin(Builtin::Panic) => {
                let message = PanicMessage::Format(self.t.fmt[&call].clone());
                let args = self.borrowed_operands(&args[1..]);
                self.diverge(panic::panic_call(dest, message, args, span));
                return;
            }
            CallRes::Builtin(Builtin::Assert) => {
                let written = Span::new(self.m.expr(callee).span.hi, span.hi);
                self.lower_assert(dest, args[0], written, span);
                return;
            }
            CallRes::Builtin(Builtin::AssertEq) => {
                self.lower_assert_eq(dest, args[0], args[1], span);
                return;
            }
            CallRes::Builtin(Builtin::ReadLine) => (Callee::ReadLine, vec![]),
            CallRes::Builtin(Builtin::ReadFile) => (Callee::ReadFile, self.operands(args)),
            CallRes::Builtin(Builtin::Chan) => (Callee::ChanNew, self.operands(args)),
            CallRes::Builtin(b @ (Builtin::Print | Builtin::Println | Builtin::Eprintln)) => {
                let pieces = self.t.fmt[&call].clone();
                let callee = Callee::Print {
                    pieces,
                    newline: b != Builtin::Print,
                    stderr: b == Builtin::Eprintln,
                };
                (callee, self.borrowed_operands(&args[1..]))
            }
            CallRes::Builtin(Builtin::Format) => {
                let pieces = self.t.fmt[&call].clone();
                (
                    Callee::Format { pieces },
                    self.borrowed_operands(&args[1..]),
                )
            }
            CallRes::Variant(..) => unreachable!("`lower_into` builds variants"),
            CallRes::Unresolved => {
                unreachable!("only functions can be called after type checking")
            }
        };
        self.emit_call(dest, callee, args, span);
    }
}
