//! Aliasing rules: a place borrowed `&mut` is reachable through one name
//! only, and a place borrowed `&` doesn't change while it is borrowed.
//!
//! References live only for one call or one match arm, so the rules need
//! no lifetimes:
//!
//! - E0303: the arguments of one call (including an auto-ref'd receiver)
//!   must not borrow overlapping places in conflicting ways. The operands
//!   of `+` and comparisons that aren't Copy (strings and type parameters)
//!   are borrowed like call arguments, and the left side of a string `+=`
//!   like a `&mut self` receiver. A function value is borrowed while it
//!   runs, like a last argument: `&` for a `fn` or `&fn`, so that nothing
//!   frees it, and `&mut` for a `mut fn` or `&mut fn`, so that it doesn't
//!   run twice at a time;
//!   A closure that is passed to a call, and borrows its captures, may
//!   run at any time until the call returns. So everything that its body
//!   does with variables from outside counts as done by that argument,
//!   for the whole call;
//! - E0304: in an arm whose bindings borrow from the scrutinee, the
//!   scrutinee's place can't be moved, assigned or borrowed `&mut` (nor
//!   borrowed `&`, if the bindings are `&mut`). The same holds for the
//!   vector a `for` loop iterates over, in the whole loop body.
//!
//! What a closure does in its body counts for the arms and loops around it
//! as done where the closure is written. One that owns its captures moves
//! or copies them there instead. Its body is checked like any other, too.
//!
//! Places are compared as *paths*: a root variable and a list of field,
//! deref and element steps. Two paths overlap when one is a prefix of the
//! other. Indices aren't known before the program runs, so an element
//! step stands for every element: `v[0]` and `v[1].x` overlap, as do
//! `v[i]` and `v`.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{ArgUse, CallRes, CaptureBy, ClosureInfo, ClosureMode, LocalId, MethodRes, Res, Ty};

/// One step from a place to a part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Field(Symbol),
    /// A tuple field: `.0`.
    Index(u32),
    Deref,
    /// Some element of a vector: `[i]`, whatever `i` is.
    Elem,
}

/// A place: a variable and the steps from it. `p.a.0` and `r.x` (through
/// `r: &P`, so really `(*r).x`) are paths; `f().x` is not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Path {
    pub(crate) root: LocalId,
    steps: Vec<Step>,
}

impl Path {
    /// Whether one path is a prefix of the other: then a change to one is
    /// a change to (part of) the other. Two element steps may be the same
    /// element, so the paths overlap from there on.
    fn overlaps(&self, other: &Path) -> bool {
        if self.root != other.root {
            return false;
        }
        for (a, b) in self.steps.iter().zip(&other.steps) {
            if a != b {
                return false;
            }
            if *a == Step::Elem {
                return true;
            }
        }
        true
    }

    fn deref(mut self, levels: usize) -> Path {
        self.steps.extend(std::iter::repeat_n(Step::Deref, levels));
        self
    }
}

/// What an expression does with a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    /// Copies the value out.
    Read,
    /// Moves the value out.
    Move,
    /// Assigns to it (`=` or `op=`).
    Assign,
    /// Borrows it with `&`: an explicit `&`, an auto-ref'd `&self`
    /// receiver, a `print` argument, or passing a `&` reference to it.
    Shared,
    /// Borrows it with `&mut`: an explicit `&mut`, an auto-ref'd
    /// `&mut self` receiver, or passing a `&mut` reference to it.
    Mut,
}

impl Access {
    fn is_borrow(self) -> bool {
        matches!(self, Access::Shared | Access::Mut)
    }

    /// Whether the two accesses may not happen to overlapping places in
    /// the same call: `&mut` excludes everything, `&` excludes changes.
    fn conflicts(self, other: Access) -> bool {
        use Access::*;
        matches!(
            (self, other),
            (Mut, _) | (_, Mut) | (Shared, Move | Assign) | (Move | Assign, Shared)
        )
    }
}

/// One access to a place inside an expression.
pub(crate) struct Use {
    pub(crate) path: Path,
    pub(crate) access: Access,
    pub(crate) span: Span,
    /// The place as written, for messages: `p.x`, `*r`.
    pub(crate) text: String,
    /// Whether this is a borrow that the argument passes to the call, so
    /// it lasts until the call returns, or what a closure does that is
    /// passed to it. Other accesses happen while the argument is evaluated:
    /// a borrow inside a nested call ends with that call, since no call
    /// returns a reference.
    lasting: bool,
    /// Whether this is an auto-ref'd receiver (or the left side of a
    /// compound assignment), which is borrowed two-phase.
    receiver: bool,
    /// Whether this is the function that is called.
    callee: bool,
    /// Whether the variable holds a function or a `dyn` value, so that no
    /// hint may say to clone it.
    no_clone: bool,
    by: By,
}

/// Who makes an access, for messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// The code around it.
    Code,
    /// The body of a closure, whenever that runs.
    ClosureBody,
    /// A closure that takes the variable when it is made.
    NewClosure,
}

impl Use {
    /// What the access does to a call that it lasts for: a closure that
    /// reads a variable needs it unchanged all the time, and one that
    /// assigns to it may do so at any time.
    fn in_call(&self) -> Access {
        match self.access {
            Access::Read if self.lasting => Access::Shared,
            Access::Assign if self.lasting => Access::Mut,
            access => access,
        }
    }

    /// `label`, for this access, with who makes it.
    fn label(&self, label: String) -> String {
        let label = if self.receiver {
            format!("{label}, for `self`")
        } else {
            label
        };
        match self.by {
            By::Code => label,
            By::ClosureBody => format!("{label}, inside the closure"),
            By::NewClosure => format!("{label}, into the closure"),
        }
    }
}

impl Checker<'_> {
    /// Reports conflicting borrows within one call (E0303) and changes to
    /// a place while a match binding borrows it (E0304).
    pub(crate) fn check_aliasing(&mut self, body: &Block) {
        let mut errors = vec![];
        AliasCheck {
            cx: self,
            errors: &mut errors,
        }
        .block(body);
        // An access inside nested arms can conflict with each of them;
        // report it once.
        let mut seen = vec![];
        for d in errors {
            let key = (d.code, d.primary_span());
            if !seen.contains(&key) {
                seen.push(key);
                self.err(d);
            }
        }
    }

    /// The path of the place expression `e`, if it names part of a
    /// variable. Field access goes through any references on the way.
    fn path_of(&self, e: ExprId) -> Option<Path> {
        // `Shape.area`, a method as a value.
        if self.t.fn_values.contains_key(&e) {
            return None;
        }
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => match self.t.res.get(&e) {
                Some(Res::Local(l)) => Some(Path {
                    root: *l,
                    steps: vec![],
                }),
                Some(Res::Fn(_) | Res::Builtin(_)) | None => None,
            },
            ExprKind::Field(base, name) if !self.t.variant.contains_key(&e) => {
                let mut path = self.auto_deref_path(*base)?;
                path.steps.push(Step::Field(name.sym));
                Some(path)
            }
            ExprKind::TupleField(base, i, _) => {
                let mut path = self.auto_deref_path(*base)?;
                path.steps.push(Step::Index(*i));
                Some(path)
            }
            ExprKind::Deref(base) => Some(self.path_of(*base)?.deref(1)),
            ExprKind::Index(base, _) => {
                let mut path = self.auto_deref_path(*base)?;
                path.steps.push(Step::Elem);
                Some(path)
            }
            _ => None,
        }
    }

    /// The path of the place `e` with every reference and box on it
    /// followed: the place that a field access or a method receiver
    /// really uses.
    fn auto_deref_path(&self, e: ExprId) -> Option<Path> {
        Some(self.path_of(e)?.deref(self.ref_levels(e)))
    }

    /// The text of what the reference or borrowed function `e` lends: `*r`,
    /// or `f`, which can't be dereferenced.
    fn lent_text(&self, e: ExprId) -> String {
        let text = self.place_text(e);
        match self.t.tcx.fn_ty(self.t.ty(e)) {
            Some(_) => text,
            None => format!("*{text}"),
        }
    }

    /// How many references and boxes the type of `e` goes through.
    fn ref_levels(&self, e: ExprId) -> usize {
        self.levels(self.t.ty(e))
    }

    fn levels(&self, mut ty: Ty) -> usize {
        let mut n = 0;
        while let Some(inner) = self.t.tcx.deref_target(ty) {
            ty = inner;
            n += 1;
        }
        n
    }

    /// The first binding of `pat` that holds a reference, if any.
    fn ref_binding(&self, pat: PatId) -> Option<PatId> {
        match &self.m.pat(pat).kind {
            PatKind::Binding(..) => {
                let local = self.t.pat_local.get(&pat)?;
                let ty = self.t.local(*local).ty;
                self.t.tcx.borrow_mutability(ty).is_some().then_some(pat)
            }
            PatKind::Tuple(subs) | PatKind::Or(subs) => {
                subs.iter().find_map(|&s| self.ref_binding(s))
            }
            PatKind::Variant { args, .. } => {
                args.iter().flatten().find_map(|&s| self.ref_binding(s))
            }
            PatKind::Struct { fields, .. } => fields.iter().find_map(|f| self.ref_binding(f.pat)),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => None,
        }
    }

    /// The places that the reference-typed expression `e` may point
    /// into, added to `out`.
    ///
    /// A reference value has only two sources (E0310): `&place` or
    /// `&mut place`, and a reference-typed name (a parameter, a match
    /// binding or a loop variable). So the places are the `&` operands
    /// and the pointees of the reference-typed names in the parts of `e`
    /// whose value can become `e`'s value. Rather than list the forms
    /// that pass a value on (block tails, branches, arms, `break` values),
    /// this descends into every child that holds a reference or breaks
    /// out with one. A child with no reference in its type, such as a
    /// call, owns its value: it points into nothing. Following too many
    /// children only adds places, which is conservative.
    fn ref_sources(&self, e: ExprId, out: &mut Vec<Source>) {
        if let Some(path) = self.path_of(e) {
            out.push(match self.t.tcx.borrow_mutability(self.t.ty(e)) {
                Some(_) => Source {
                    path: path.deref(1),
                    text: self.lent_text(e),
                },
                None => Source {
                    path,
                    text: self.place_text(e),
                },
            });
            return;
        }
        // A named function points into nothing.
        if self.t.fn_values.contains_key(&e) {
            return;
        }
        if let ExprKind::Ref(_, a) = self.m.expr(e).kind {
            self.place_sources(a, out);
            return;
        }
        for c in self.children(e) {
            if self.t.tcx.contains_ref(self.t.ty(c)) || self.breaks_with_ref(c) {
                self.ref_sources(c, out);
            }
        }
    }

    /// The places that the place expression `a` (the operand of `&`, a
    /// receiver, a printed value) may denote, added to `out`. A path is
    /// itself. A place over a non-place, such as `{v}.items` or `*{v}`,
    /// is part of what its reference root points to; the steps after the
    /// root are dropped, which only makes the place bigger. A place in a
    /// temporary (`make().items`) is no variable's.
    fn place_sources(&self, a: ExprId, out: &mut Vec<Source>) {
        if let Some(path) = self.path_of(a) {
            out.push(Source {
                path,
                text: self.place_text(a),
            });
            return;
        }
        if self.t.fn_values.contains_key(&a) {
            return;
        }
        match &self.m.expr(a).kind {
            ExprKind::Field(b, _)
            | ExprKind::TupleField(b, _, _)
            | ExprKind::Index(b, _)
            | ExprKind::Deref(b) => {
                if self.t.tcx.borrow_mutability(self.t.ty(*b)).is_some() {
                    self.ref_sources(*b, out);
                } else {
                    self.place_sources(*b, out);
                }
            }
            _ => {}
        }
    }

    /// The places that a method call or a compound assignment borrows
    /// through the receiver `recv` (with auto-ref): what a reference
    /// points to, or the place itself.
    fn receiver_sources(&self, recv: ExprId, out: &mut Vec<Source>) {
        if self.t.tcx.borrow_mutability(self.t.ty(recv)).is_some() {
            self.ref_sources(recv, out);
        } else {
            self.place_sources(recv, out);
        }
    }

    /// Every expression directly inside `e`, including block statements,
    /// `let` initializers, guards and `break` values.
    fn children(&self, e: ExprId) -> Vec<ExprId> {
        fn block(b: &Block, out: &mut Vec<ExprId>) {
            for stmt in &b.stmts {
                match stmt {
                    Stmt::Let { init, .. } => out.push(*init),
                    Stmt::Expr(e) => out.push(*e),
                }
            }
            out.extend(b.tail);
        }
        let mut out = vec![];
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::TypeArgs(..)
            | ExprKind::Type(_)
            | ExprKind::Error => {}
            // The body runs when the closure is called, not here.
            ExprKind::Closure(_) => {}
            ExprKind::Ref(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _)
            | ExprKind::Unary(_, a)
            | ExprKind::Try(a)
            | ExprKind::Go(a) => out.push(*a),
            ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
                out.extend([*a, *b])
            }
            ExprKind::Call(f, args) | ExprKind::MethodCall(f, _, args) => {
                out.push(*f);
                out.extend(args);
            }
            ExprKind::Tuple(elems) | ExprKind::VecLit(elems) => out.extend(elems),
            ExprKind::StructLit(_, fields) => out.extend(fields.iter().map(|f| f.value)),
            ExprKind::If(cond, then, els) | ExprKind::IfLet(_, cond, then, els) => {
                out.push(*cond);
                block(then, &mut out);
                out.extend(*els);
            }
            ExprKind::While(cond, body) | ExprKind::WhileLet(_, cond, body) => {
                out.push(*cond);
                block(body, &mut out);
            }
            ExprKind::For(_, target, body) => {
                match *target {
                    ForTarget::Range(lo, hi, _) => out.extend([lo, hi]),
                    ForTarget::Expr(t) => out.push(t),
                }
                block(body, &mut out);
            }
            ExprKind::Match(scrut, arms) => {
                out.push(*scrut);
                for arm in arms {
                    out.extend(arm.guard);
                    out.push(arm.body);
                }
            }
            ExprKind::Select(arms) => {
                out.extend(arms.iter().filter_map(|a| a.kind.head()));
                out.extend(arms.iter().map(|a| a.body));
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => block(b, &mut out),
            ExprKind::Break(v) | ExprKind::Return(v) => out.extend(*v),
        }
        out
    }
}

/// One place a reference may point into, and how messages name it.
struct Source {
    path: Path,
    text: String,
}

/// Collects the places an expression accesses, and how. Mirrors the
/// consuming positions of the move check: a place in a consuming
/// position is read if Copy and moved if not.
pub(crate) struct Uses<'c, 'a> {
    cx: &'c Checker<'a>,
    pub(crate) out: Vec<Use>,
    /// Whether the value being visited is the argument's value, so that
    /// a borrow made here is passed to the call. False inside operands,
    /// nested calls, conditions and statements.
    lasting: bool,
}

impl<'c, 'a> Uses<'c, 'a> {
    pub(crate) fn new(cx: &'c Checker<'a>) -> Self {
        Uses {
            cx,
            out: vec![],
            lasting: true,
        }
    }

    fn push(&mut self, path: Path, access: Access, span: Span, text: String) {
        let no_clone = self.cx.t.tcx.never_cloned(self.cx.t.local(path.root).ty);
        self.out.push(Use {
            path,
            access,
            span,
            text,
            lasting: self.lasting && access.is_borrow(),
            receiver: false,
            callee: false,
            no_clone: no_clone.is_some(),
            by: By::Code,
        });
    }

    /// Adds an access to each of `sources`, the places that the
    /// expression at `span` points into. An access that the expression's
    /// parts (visited from `out[start..]`) already made to the same place
    /// is kept, and lasts if this one does: `break v` as a statement is
    /// still the loop's value.
    /// `receiver` marks the accesses as a two-phase receiver's.
    fn push_sources(
        &mut self,
        start: usize,
        sources: Vec<Source>,
        access: Access,
        span: Span,
        receiver: bool,
    ) {
        let lasting = self.lasting && access.is_borrow();
        for s in sources {
            let i = match self.out[start..]
                .iter()
                .position(|u| u.path == s.path && u.access == access)
            {
                Some(i) => start + i,
                None => {
                    self.push(s.path, access, span, s.text);
                    self.out.len() - 1
                }
            };
            let u = &mut self.out[i];
            u.lasting |= lasting;
            u.receiver |= receiver;
        }
    }

    /// Runs `f` on parts of an expression whose borrows end before the
    /// expression's value is ready.
    fn transient(&mut self, f: impl FnOnce(&mut Self)) {
        let lasting = std::mem::replace(&mut self.lasting, false);
        f(self);
        self.lasting = lasting;
    }

    /// The value of `e` is used. A place is read (or moved, if it isn't
    /// Copy); a place holding a reference lends what it points to, with
    /// the reference's mutability, or, for an argument passed as another
    /// reference type, with that one's (`&mut T` passed as `&T` lends
    /// it shared). A `&fn` passed as a `&mut fn` still lends it shared:
    /// that function may run twice at a time.
    pub(crate) fn value(&mut self, e: ExprId) {
        let ty = self.cx.t.ty(e);
        if let Some(mutable) = self.cx.t.tcx.borrow_mutability(ty)
            && !matches!(self.cx.m.expr(e).kind, ExprKind::Ref(..))
        {
            let (mutable, boxes) = match self.cx.t.coercions.get(&e) {
                Some(c) => {
                    let to_mut = self.cx.t.tcx.borrow_mutability(c.to);
                    let to_mut = to_mut.expect("coerced to a reference");
                    (mutable && to_mut, c.boxes as usize)
                }
                None => (mutable, 0),
            };
            let access = if mutable { Access::Mut } else { Access::Shared };
            if let Some(path) = self.cx.path_of(e) {
                let text = self.cx.lent_text(e);
                self.indices(e);
                self.push(path.deref(1 + boxes), access, self.cx.span(e), text);
            } else {
                // A block, branch or loop that yields a reference: it
                // lends what the reference may point to.
                let start = self.out.len();
                self.parts(e);
                let mut sources = vec![];
                self.cx.ref_sources(e, &mut sources);
                self.push_sources(start, sources, access, self.cx.span(e), false);
            }
            return;
        }
        let access = if self.cx.t.tcx.is_copy(ty) {
            Access::Read
        } else {
            Access::Move
        };
        self.place(e, access);
    }

    /// `e` is an operand of a binary operator, or the right side of a
    /// compound assignment. One that isn't Copy (a string or a value of a
    /// type parameter) is borrowed `&` where it is, not moved.
    fn operand(&mut self, e: ExprId) {
        if self.cx.t.tcx.is_copy(self.cx.t.ty(e)) {
            self.value(e);
        } else {
            self.place(e, Access::Shared);
        }
    }

    /// `e` is accessed as a place with `access`; if it isn't a path, its
    /// parts are visited instead.
    fn place(&mut self, e: ExprId, access: Access) {
        self.place_at(e, access, self.cx.span(e));
    }

    /// Like `place`, but reports the access at `span`: for `&x`, the
    /// whole borrow expression.
    fn place_at(&mut self, e: ExprId, access: Access, span: Span) {
        match self.cx.path_of(e) {
            Some(path) => {
                self.indices(e);
                let text = self.cx.place_text(e);
                self.push(path, access, span, text);
            }
            None => {
                let start = self.out.len();
                self.parts(e);
                let mut sources = vec![];
                self.cx.place_sources(e, &mut sources);
                self.push_sources(start, sources, access, span, false);
            }
        }
    }

    /// The index expressions in the path `e` (`i` in `v[i].x`), which are
    /// read before the place is used.
    fn indices(&mut self, e: ExprId) {
        match &self.cx.m.expr(e).kind {
            ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) | ExprKind::Deref(base) => {
                self.indices(*base)
            }
            ExprKind::Index(base, index) => {
                self.indices(*base);
                self.transient(|u| u.value(*index));
            }
            _ => {}
        }
    }

    /// The receiver of a method that borrows `self`: auto-ref borrows
    /// the place behind every reference on `recv`. A method of a trait can
    /// belong to a box or an `Rc` itself: it borrows the place of the type
    /// `self_ty`.
    fn receiver(&mut self, recv: ExprId, self_ty: Option<Ty>, access: Access) {
        let start = self.out.len();
        match self.cx.path_of(recv) {
            Some(path) => {
                self.indices(recv);
                let levels = match self_ty {
                    Some(ty) => self.cx.ref_levels(recv) - self.cx.levels(ty),
                    None => self.cx.ref_levels(recv),
                };
                let text = self.cx.place_text(recv);
                let text = if levels > 0 { format!("*{text}") } else { text };
                self.push(path.deref(levels), access, self.cx.span(recv), text);
                if let Some(u) = self.out.last_mut() {
                    u.receiver = access.is_borrow();
                }
            }
            None => {
                self.parts(recv);
                let mut sources = vec![];
                self.cx.receiver_sources(recv, &mut sources);
                self.push_sources(
                    start,
                    sources,
                    access,
                    self.cx.span(recv),
                    access.is_borrow(),
                );
            }
        }
    }

    /// The function value that a call reads last and borrows until it
    /// returns, `&mut` if it is `mutable`. For `h.cb(x)`, `callee` is `h`
    /// and `field` is `cb`.
    fn callee(&mut self, callee: ExprId, field: Option<Ident>, mutable: bool, span: Span) {
        let access = if mutable { Access::Mut } else { Access::Shared };
        let start = self.out.len();
        let text = self.cx.callee_text(callee, field);
        match self.cx.auto_deref_path(callee) {
            Some(mut path) => {
                self.indices(callee);
                match field {
                    Some(name) => path.steps.push(Step::Field(name.sym)),
                    // What a borrowed function lends is one step further.
                    None => {
                        let ty = self.cx.t.tcx.auto_deref(self.cx.t.ty(callee));
                        let lent = self.cx.t.tcx.borrow_mutability(ty).is_some();
                        path = path.deref(usize::from(lent));
                    }
                }
                self.push(path, access, span, text);
            }
            None => {
                self.parts(callee);
                let mut sources = vec![];
                self.cx.receiver_sources(callee, &mut sources);
                self.push_sources(start, sources, access, span, false);
            }
        }
        for u in &mut self.out[start..] {
            u.callee = u.lasting && u.span == span;
        }
    }

    /// `callee` for the callee of a `Call`, unless the call is reported
    /// already.
    fn call_callee(&mut self, callee: ExprId) {
        let tcx = &self.cx.t.tcx;
        if let Some(f) = tcx.fn_ty(tcx.auto_deref(self.cx.t.ty(callee))) {
            self.callee(callee, None, f.mutable, self.cx.span(callee));
        }
    }

    /// The scrutinee of `match`, `if let`, `while let` or a destructuring
    /// `let`. `&x` and `&mut x` borrow `x`; a reference lends its pointee;
    /// a place is moved if some pattern binds part of it by value, and
    /// otherwise only inspected.
    fn scrutinee(&mut self, scrut: ExprId, pats: &[PatId]) {
        if let ExprKind::Ref(mutable, a) = self.cx.m.expr(scrut).kind {
            let access = if mutable { Access::Mut } else { Access::Shared };
            self.place_at(a, access, self.cx.span(scrut));
        } else if self
            .cx
            .t
            .tcx
            .borrow_mutability(self.cx.t.ty(scrut))
            .is_some()
        {
            self.value(scrut);
        } else if pats
            .iter()
            .any(|p| self.cx.t.moving_binding(self.cx.m, *p).is_some())
        {
            self.place(scrut, Access::Move);
        } else {
            self.place(scrut, Access::Read);
        }
    }

    /// The scrutinee of `match` or `if let` expression `e`. Its borrow
    /// ends with `e` unless a reference can leave `e`, which may be one
    /// the bindings got from the scrutinee: as `e`'s value
    /// (`match r { x => x }`), or through a `break` out of an enclosing
    /// `loop` (`loop { match r { x => break x } }`).
    fn match_scrutinee(&mut self, e: ExprId, scrut: ExprId, pats: &[PatId]) {
        if self.cx.t.tcx.contains_ref(self.cx.t.ty(e)) || self.cx.breaks_with_ref(e) {
            self.scrutinee(scrut, pats);
        } else {
            self.transient(|u| u.scrutinee(scrut, pats));
        }
    }

    /// A block: its statements are transient; its tail is its value.
    fn block(&mut self, b: &Block) {
        self.transient(|u| {
            for stmt in &b.stmts {
                match stmt {
                    Stmt::Let { pat, init, .. } => {
                        if matches!(u.cx.m.pat(*pat).kind, PatKind::Binding(..)) {
                            u.value(*init);
                        } else {
                            u.scrutinee(*init, &[*pat]);
                        }
                    }
                    Stmt::Expr(e) => u.value(*e),
                }
            }
        });
        if let Some(tail) = b.tail {
            self.value(tail);
        }
    }

    /// Visits the parts of `e`, which is not a path. Only the borrows
    /// that can become `e`'s value (in `&x`, a block tail, a branch or an
    /// arm) keep `lasting`; everything else is used up on the way.
    fn parts(&mut self, e: ExprId) {
        if self.cx.t.fn_values.contains_key(&e) {
            return;
        }
        match &self.cx.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::TypeArgs(..)
            | ExprKind::Type(_)
            | ExprKind::Error => {}
            ExprKind::Closure(c) => self.closure(e, c.body),
            // The goroutine takes the function it calls, too.
            ExprKind::Go(inner) => match &self.cx.m.expr(*inner).kind {
                ExprKind::Call(callee, args) => self.transient(|u| {
                    let res = u.cx.t.call_res(u.cx.m, *inner, *callee);
                    for &a in args {
                        u.arg(a, res.args());
                    }
                    if let Some(callee) = res.operand() {
                        u.value(callee);
                    }
                }),
                _ => self.transient(|u| u.value(*inner)),
            },
            ExprKind::Ref(mutable, a) => {
                let access = if *mutable {
                    Access::Mut
                } else {
                    Access::Shared
                };
                self.place_at(*a, access, self.cx.span(e));
            }
            ExprKind::Deref(a) | ExprKind::Field(a, _) | ExprKind::TupleField(a, _, _) => {
                self.transient(|u| u.place(*a, Access::Read))
            }
            ExprKind::Index(a, index) => self.transient(|u| {
                u.place(*a, Access::Read);
                u.value(*index);
            }),
            ExprKind::Unary(_, a) | ExprKind::Try(a) => self.transient(|u| u.value(*a)),
            ExprKind::Binary(_, a, b) => self.transient(|u| {
                u.operand(*a);
                u.operand(*b);
            }),
            ExprKind::Assign(op, lhs, rhs) => self.transient(|u| {
                if op.is_some() {
                    u.operand(*rhs);
                } else {
                    u.value(*rhs);
                }
                u.place(*lhs, Access::Assign);
            }),
            ExprKind::Call(callee, args) => self.transient(|u| {
                let res = u.cx.t.call_res(u.cx.m, e, *callee);
                for &a in args {
                    u.arg(a, res.args());
                }
                if let Some(callee) = res.operand() {
                    u.call_callee(callee);
                }
            }),
            ExprKind::MethodCall(recv, name, args) => self.transient(|u| {
                u.method_receiver(e, *recv);
                let how = u.cx.method_args(e);
                for &a in args {
                    u.arg(a, how);
                }
                u.field_callee(e, *recv, *name);
            }),
            ExprKind::Tuple(elems) | ExprKind::VecLit(elems) => self.transient(|u| {
                for &el in elems {
                    u.value(el);
                }
            }),
            ExprKind::StructLit(_, fields) => self.transient(|u| {
                for f in fields {
                    u.value(f.value);
                }
            }),
            ExprKind::If(cond, then, els) => {
                self.transient(|u| u.value(*cond));
                self.block(then);
                if let Some(els) = els {
                    self.value(*els);
                }
            }
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.match_scrutinee(e, *scrut, &[*pat]);
                self.block(then);
                if let Some(els) = els {
                    self.value(*els);
                }
            }
            ExprKind::WhileLet(pat, scrut, body) => {
                // The value is `()`, so the borrow ends with the loop.
                self.transient(|u| {
                    u.scrutinee(*scrut, &[*pat]);
                    u.block(body);
                });
            }
            ExprKind::For(_, target, body) => self.transient(|u| {
                match *target {
                    ForTarget::Range(lo, hi, _) => {
                        u.value(lo);
                        u.value(hi);
                    }
                    // A vector or a receiver by value is moved.
                    ForTarget::Expr(t)
                        if u.cx.t.for_targets.get(&t).is_some_and(|k| k.consumes()) =>
                    {
                        u.value(t)
                    }
                    // `&v` borrows `v`; a reference lends its pointee.
                    // The loop variable never moves an element out.
                    ForTarget::Expr(t) => u.scrutinee(t, &[]),
                }
                u.block(body);
            }),
            ExprKind::Match(scrut, arms) => {
                let pats: Vec<PatId> = arms.iter().map(|a| a.pat).collect();
                self.match_scrutinee(e, *scrut, &pats);
                for arm in arms {
                    if let Some(g) = arm.guard {
                        self.transient(|u| u.value(g));
                    }
                    self.value(arm.body);
                }
            }
            ExprKind::Select(arms) => {
                for head in arms.iter().filter_map(|a| a.kind.head()) {
                    self.transient(|u| u.value(head));
                }
                for arm in arms {
                    self.value(arm.body);
                }
            }
            ExprKind::While(cond, body) => self.transient(|u| {
                u.value(*cond);
                u.block(body);
            }),
            ExprKind::Loop(b) | ExprKind::Block(b) => self.block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.value(*v);
                }
            }
        }
    }

    /// What the closure `e` with the body `body` does with the variables
    /// from outside. A closure that owns its captures takes them here, and
    /// what its body does to them later is its own business. For any other
    /// one, it is everything that the body does, which may happen as long as
    /// the closure can be called.
    fn closure(&mut self, e: ExprId, body: ExprId) {
        // Without an entry, it is reported already.
        let Some(info) = self.cx.t.closures.get(&e) else {
            return;
        };
        match info.mode {
            ClosureMode::Own | ClosureMode::Go => self.captures(info),
            ClosureMode::Borrow | ClosureMode::Once => {
                let mut uses = Uses::new(self.cx);
                uses.value(body);
                for mut u in uses.out {
                    if self.cx.t.local(u.path.root).depth >= info.depth {
                        continue;
                    }
                    // What the body moves out is taken when the closure is
                    // made (E0311 if it can run again).
                    u.lasting = self.lasting && u.access != Access::Move;
                    u.receiver = false;
                    u.callee = false;
                    u.by = match u.by {
                        By::Code | By::ClosureBody => By::ClosureBody,
                        By::NewClosure => By::NewClosure,
                    };
                    self.out.push(u);
                }
            }
        }
    }

    /// The captures of a closure that owns them.
    fn captures(&mut self, info: &ClosureInfo) {
        for c in &info.captures {
            let local = self.cx.t.local(c.local);
            let text = self.cx.name(local.name).to_string();
            let path = Path {
                root: c.local,
                steps: vec![],
            };
            let access = match c.by {
                CaptureBy::Copy => Access::Read,
                // Also a variable that is Copy: the closure changes it, so
                // it isn't the variable outside any more (E0301).
                CaptureBy::Move => Access::Move,
                CaptureBy::Ref | CaptureBy::RefMut => {
                    unreachable!("a closure that owns its captures borrows none")
                }
            };
            self.push(path, access, c.span, text);
            if let Some(u) = self.out.last_mut() {
                u.by = By::NewClosure;
            }
        }
    }

    /// `callee` for the method call `call`, if it is `h.cb(x)`.
    fn field_callee(&mut self, call: ExprId, recv: ExprId, name: Ident) {
        if let Some(&MethodRes::Field { mutable, .. }) = self.cx.t.method.get(&call) {
            let span = self.cx.span(recv).to(name.span);
            self.callee(recv, Some(name), mutable, span);
        }
    }

    /// The receiver of the method call `call`, as the method takes it.
    fn method_receiver(&mut self, call: ExprId, recv: ExprId) {
        debug_assert!(matches!(
            self.cx.m.expr(call).kind,
            ExprKind::MethodCall(..)
        ));
        // Nothing for a call that didn't resolve, or a variant.
        let Some(res) = self.cx.t.method.get(&call) else {
            return;
        };
        // Not an argument: see `field_callee`.
        if let MethodRes::Field { .. } = res {
            return;
        }
        let self_ty = self.cx.t.trait_self_ty(call);
        match res.receiver(&self.cx.t) {
            // A Copy value behind references, boxes or `Rc`s is copied out.
            Some(ReceiverKind::Value) if self_ty.is_some_and(|ty| self.cx.t.tcx.is_copy(ty)) => {
                self.receiver(recv, self_ty, Access::Read)
            }
            Some(ReceiverKind::Value) => self.value(recv),
            Some(ReceiverKind::Ref) => self.receiver(recv, self_ty, Access::Shared),
            Some(ReceiverKind::RefMut) => self.receiver(recv, self_ty, Access::Mut),
            None => {}
        }
    }

    /// The argument `a` of a call that takes its arguments as `how` says.
    fn arg(&mut self, a: ExprId, how: ArgUse) {
        match how {
            ArgUse::Borrowed => self.place(a, Access::Shared),
            ArgUse::None | ArgUse::Owned | ArgUse::Params => self.value(a),
        }
    }
}

impl Checker<'_> {
    /// How messages write the callee of a call: `f`, `v[i]`, or `h.cb` with
    /// the `field` `cb`.
    pub(crate) fn callee_text(&self, callee: ExprId, field: Option<Ident>) -> String {
        match field {
            Some(name) => format!("{}.{}", self.base_text(callee), self.name(name.sym)),
            None => self.place_text(callee),
        }
    }

    /// Whether `e` contains a `break` with a value that holds a reference
    /// and leaves `e`: one that isn't inside a loop body within `e`.
    fn breaks_with_ref(&self, e: ExprId) -> bool {
        let block = |b: &Block| {
            b.stmts.iter().any(|s| match s {
                Stmt::Let { init, .. } => self.breaks_with_ref(*init),
                Stmt::Expr(e) => self.breaks_with_ref(*e),
            }) || b.tail.is_some_and(|t| self.breaks_with_ref(t))
        };
        let any = |es: &[ExprId]| es.iter().any(|e| self.breaks_with_ref(*e));
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::TypeArgs(..)
            | ExprKind::Type(_)
            | ExprKind::Error => false,
            ExprKind::Break(Some(v)) => {
                self.t.tcx.contains_ref(self.t.ty(*v)) || self.breaks_with_ref(*v)
            }
            ExprKind::Break(None) => false,
            // No `break` leaves a closure.
            ExprKind::Closure(_) => false,
            ExprKind::Return(v) => v.is_some_and(|v| self.breaks_with_ref(v)),
            ExprKind::Ref(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _)
            | ExprKind::Unary(_, a)
            | ExprKind::Try(a)
            | ExprKind::Go(a) => self.breaks_with_ref(*a),
            ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
                any(&[*a, *b])
            }
            ExprKind::Call(callee, args) => self.breaks_with_ref(*callee) || any(args),
            ExprKind::MethodCall(recv, _, args) => self.breaks_with_ref(*recv) || any(args),
            ExprKind::Tuple(elems) | ExprKind::VecLit(elems) => any(elems),
            ExprKind::StructLit(_, fields) => fields.iter().any(|f| self.breaks_with_ref(f.value)),
            ExprKind::If(cond, then, els) => {
                self.breaks_with_ref(*cond)
                    || block(then)
                    || els.is_some_and(|e| self.breaks_with_ref(e))
            }
            ExprKind::IfLet(_, scrut, then, els) => {
                self.breaks_with_ref(*scrut)
                    || block(then)
                    || els.is_some_and(|e| self.breaks_with_ref(e))
            }
            ExprKind::Match(scrut, arms) => {
                self.breaks_with_ref(*scrut)
                    || arms.iter().any(|a| {
                        a.guard.is_some_and(|g| self.breaks_with_ref(g))
                            || self.breaks_with_ref(a.body)
                    })
            }
            ExprKind::Select(arms) => arms.iter().any(|a| {
                a.kind.head().is_some_and(|h| self.breaks_with_ref(h))
                    || self.breaks_with_ref(a.body)
            }),
            // A `break` in a loop body leaves that loop only.
            ExprKind::While(cond, _) => self.breaks_with_ref(*cond),
            ExprKind::WhileLet(_, scrut, _) => self.breaks_with_ref(*scrut),
            ExprKind::For(_, ForTarget::Range(lo, hi, _), _) => any(&[*lo, *hi]),
            ExprKind::For(_, ForTarget::Expr(t), _) => self.breaks_with_ref(*t),
            ExprKind::Loop(_) => false,
            ExprKind::Block(b) => block(b),
        }
    }
}

/// A place that the bindings of a match arm, or a `for` loop variable,
/// borrow from.
struct Held {
    /// The places the scrutinee or the vector may be (more than one for
    /// a reference that comes out of a branch), with their text as
    /// written: `p`, `*r`.
    sources: Vec<Source>,
    mutable: bool,
    /// Whether the borrowed value is inside an `Rc`: then the handle must
    /// stay, and a `&mut` to the value is no alternative.
    in_rc: bool,
    /// The binding that holds the borrow (for a loop, its pattern), and
    /// how messages name it: `` `x` `` or `` the loop variable `x` ``.
    binding: Span,
    holder: String,
    /// `match`, `if let`, `while let` or `for`.
    construct: &'static str,
}

/// Visits every expression of a body, checking each call (E0303) and
/// each arm that borrows its scrutinee (E0304).
struct AliasCheck<'c, 'a> {
    cx: &'c Checker<'a>,
    errors: &'c mut Vec<Diagnostic>,
}

impl AliasCheck<'_, '_> {
    fn block(&mut self, b: &Block) {
        for stmt in &b.stmts {
            match stmt {
                Stmt::Let { init, .. } => self.expr(*init),
                Stmt::Expr(e) => self.expr(*e),
            }
        }
        if let Some(tail) = b.tail {
            self.expr(tail);
        }
    }

    fn expr(&mut self, e: ExprId) {
        match &self.cx.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::TypeArgs(..)
            | ExprKind::Type(_)
            | ExprKind::Error => {}
            ExprKind::Closure(c) => self.expr(c.body),
            ExprKind::Ref(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _)
            | ExprKind::Unary(_, a)
            | ExprKind::Try(a)
            | ExprKind::Go(a) => self.expr(*a),
            ExprKind::Binary(op, a, b) => {
                self.binary(*op, *a, *b);
                self.expr(*a);
                self.expr(*b);
            }
            ExprKind::Assign(op, a, b) => {
                if let Some(op) = op {
                    self.compound_assign(*op, *a, *b);
                }
                self.expr(*a);
                self.expr(*b);
            }
            ExprKind::Index(a, b) => {
                self.expr(*a);
                self.expr(*b);
            }
            ExprKind::Call(callee, args) => {
                let res = self.cx.t.call_res(self.cx.m, e, *callee);
                self.call(res, *callee, args);
                for &a in args {
                    self.expr(a);
                }
                if let Some(callee) = res.operand() {
                    self.expr(callee);
                }
            }
            ExprKind::MethodCall(recv, _, args) => {
                self.method_call(e, *recv, args);
                self.expr(*recv);
                for &a in args {
                    self.expr(a);
                }
            }
            ExprKind::Tuple(elems) | ExprKind::VecLit(elems) => {
                for &el in elems {
                    self.expr(el);
                }
            }
            ExprKind::StructLit(_, fields) => {
                for f in fields {
                    self.expr(f.value);
                }
            }
            ExprKind::If(cond, then, els) => {
                self.expr(*cond);
                self.block(then);
                if let Some(els) = els {
                    self.expr(*els);
                }
            }
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.expr(*scrut);
                if let Some(held) = self.held(*scrut, *pat, "if let") {
                    let mut uses = Uses::new(self.cx);
                    uses.block(then);
                    self.check_arm(&held, uses.out);
                }
                self.block(then);
                if let Some(els) = els {
                    self.expr(*els);
                }
            }
            ExprKind::WhileLet(pat, scrut, body) => {
                self.expr(*scrut);
                if let Some(held) = self.held(*scrut, *pat, "while let") {
                    let mut uses = Uses::new(self.cx);
                    uses.block(body);
                    self.check_arm(&held, uses.out);
                }
                self.block(body);
            }
            ExprKind::For(pat, target, body) => {
                match *target {
                    ForTarget::Range(lo, hi, _) => {
                        self.expr(lo);
                        self.expr(hi);
                    }
                    ForTarget::Expr(t) => {
                        self.expr(t);
                        if let Some(held) = self.loop_held(t, *pat) {
                            let mut uses = Uses::new(self.cx);
                            uses.block(body);
                            self.check_arm(&held, uses.out);
                        }
                    }
                }
                self.block(body);
            }
            ExprKind::Match(scrut, arms) => {
                self.expr(*scrut);
                let matched = self.matched_place(*scrut);
                for arm in arms {
                    // E0308 for changes to the matched place in the guard;
                    // the rest of the guard is checked with the arm.
                    let mut guard_uses = vec![];
                    if let Some(g) = arm.guard {
                        let mut uses = Uses::new(self.cx);
                        uses.value(g);
                        guard_uses = uses.out;
                        guard_uses.retain(|u| {
                            let changes =
                                matches!(u.access, Access::Move | Access::Assign | Access::Mut);
                            match matched.iter().find(|s| changes && u.path.overlaps(&s.path)) {
                                Some(s) => {
                                    self.errors
                                        .push(guard_conflict(self.cx, *scrut, &s.text, u));
                                    false
                                }
                                None => true,
                            }
                        });
                    }
                    if let Some(held) = self.held(*scrut, arm.pat, "match") {
                        let mut uses = Uses::new(self.cx);
                        uses.out = guard_uses;
                        uses.value(arm.body);
                        self.check_arm(&held, uses.out);
                    }
                    if let Some(g) = arm.guard {
                        self.expr(g);
                    }
                    self.expr(arm.body);
                }
            }
            ExprKind::Select(arms) => {
                self.select(arms);
                for head in arms.iter().filter_map(|a| a.kind.head()) {
                    self.expr(head);
                }
                for arm in arms {
                    self.expr(arm.body);
                }
            }
            ExprKind::While(cond, body) => {
                self.expr(*cond);
                self.block(body);
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.expr(*v);
                }
            }
        }
    }

    /// A `select` borrows each of its receivers from when it is worked
    /// out until the `select` has picked an arm, as a call borrows its
    /// arguments: worked out in order, they must not conflict.
    fn select(&mut self, arms: &[SelectArm]) {
        let mut per_arg = vec![];
        for arm in arms {
            if let SelectArmKind::Recv(_, call) = arm.kind
                && let ExprKind::MethodCall(recv, _, _) = self.cx.m.expr(call).kind
                && self.cx.t.method.contains_key(&call)
            {
                let mut uses = Uses::new(self.cx);
                uses.method_receiver(call, recv);
                per_arg.push(uses.out);
            }
        }
        self.check_call("select", per_arg);
    }

    /// The places a `match` may look at: `x` for `match &x` and
    /// `match x`, `*r` for a reference `r` (and every place a reference
    /// that comes out of a block or branch may point to). Empty for a
    /// temporary.
    fn matched_place(&self, scrut: ExprId) -> Vec<Source> {
        let mut sources = vec![];
        let ty = self.cx.t.ty(scrut);
        match self.cx.m.expr(scrut).kind {
            ExprKind::Ref(_, a) => self.cx.place_sources(a, &mut sources),
            _ if self.cx.t.tcx.borrow_mutability(ty).is_some() => {
                self.cx.ref_sources(scrut, &mut sources)
            }
            _ => self.cx.place_sources(scrut, &mut sources),
        }
        sources
    }

    // ----- E0303 ---------------------------------------------------------

    fn call(&mut self, res: CallRes, callee: ExprId, args: &[ExprId]) {
        match res {
            CallRes::Fn(_) | CallRes::Builtin(_) => {}
            // Variants hold no references, so their arguments can't
            // conflict.
            CallRes::Variant(..) => return,
            // Reported already.
            CallRes::Unresolved => return,
            CallRes::Expr(callee) if self.cx.t.ty(callee) == Ty::ERROR => return,
            CallRes::Expr(_) => {}
        }
        let mut per_arg: Vec<Vec<Use>> = self.arg_uses(args, res.args()).collect();
        // A function value is read after the arguments, and borrowed until
        // it returns.
        if let Some(callee) = res.operand() {
            let mut uses = Uses::new(self.cx);
            uses.call_callee(callee);
            per_arg.push(uses.out);
        }
        let name = self.cx.place_text(callee);
        self.check_call(&name, per_arg);
    }

    /// What each of the arguments of a call that takes them as `how` says
    /// does.
    fn arg_uses(&self, args: &[ExprId], how: ArgUse) -> impl Iterator<Item = Vec<Use>> {
        args.iter().map(move |&a| {
            let mut uses = Uses::new(self.cx);
            uses.arg(a, how);
            uses.out
        })
    }

    fn method_call(&mut self, e: ExprId, recv: ExprId, args: &[ExprId]) {
        let ExprKind::MethodCall(_, name, _) = &self.cx.m.expr(e).kind else {
            unreachable!("method_call is called on method calls")
        };
        // A variant, or a call that didn't resolve.
        let Some(res) = self.cx.t.method.get(&e) else {
            return;
        };
        match res.args() {
            // The receiver has nothing to conflict with.
            ArgUse::None => return,
            ArgUse::Owned | ArgUse::Borrowed | ArgUse::Params => {}
        }
        let mut per_arg = vec![];
        // The receiver is the first argument, if there is one.
        if res.receiver(&self.cx.t).is_some() {
            let mut uses = Uses::new(self.cx);
            uses.method_receiver(e, recv);
            per_arg.push(uses.out);
        }
        per_arg.extend(self.arg_uses(args, res.args()));
        let mut uses = Uses::new(self.cx);
        uses.field_callee(e, recv, *name);
        per_arg.push(uses.out);
        let callee = self.cx.name(name.sym);
        // Only for the message.
        let callee = match res {
            MethodRes::MemSwap
            | MethodRes::MemReplace
            | MethodRes::MemTake
            | MethodRes::MemDrop => {
                format!("std.mem.{callee}")
            }
            MethodRes::Field { .. } => self.cx.callee_text(recv, Some(*name)),
            _ => callee.to_string(),
        };
        self.check_call(&callee, per_arg);
    }

    /// `a op b` on values that aren't Copy borrows both operands until the result is
    /// made, like the arguments of a call: neither may be changed while
    /// the other is evaluated (`s + { s = t; u }`).
    fn binary(&mut self, op: BinOp, a: ExprId, b: ExprId) {
        if self.cx.t.tcx.is_copy(self.cx.t.ty(a)) {
            return;
        }
        let per_arg = [a, b]
            .iter()
            .map(|&x| {
                let mut uses = Uses::new(self.cx);
                uses.operand(x);
                uses.out
            })
            .collect();
        self.check_call(op.as_str(), per_arg);
    }

    /// `a op= b` on strings borrows `a` mutably, as the receiver of a
    /// `&mut self` method would be, while `b` is evaluated: the address
    /// of `a` is taken first. Like such a receiver, the borrow is
    /// two-phase, so `b` may read `a` (`s += s`) but not change it, or
    /// the vector or box that holds it.
    fn compound_assign(&mut self, op: BinOp, a: ExprId, b: ExprId) {
        if self.cx.t.tcx.is_copy(self.cx.t.ty(a)) {
            return;
        }
        let mut lhs = Uses::new(self.cx);
        lhs.receiver(a, None, Access::Mut);
        let mut rhs = Uses::new(self.cx);
        rhs.lasting = false;
        rhs.operand(b);
        self.check_call(&format!("{}=", op.as_str()), vec![lhs.out, rhs.out]);
    }

    /// Reports the first pair of conflicting accesses made by different
    /// arguments of `callee`, which are evaluated in order.
    fn check_call(&mut self, callee: &str, per_arg: Vec<Vec<Use>>) {
        for (j, later) in per_arg.iter().enumerate() {
            for earlier in &per_arg[..j] {
                for b in later {
                    for a in earlier {
                        if a.path.overlaps(&b.path) && call_conflicts(a, b) {
                            self.errors.push(call_conflict(callee, a, b));
                            return;
                        }
                    }
                }
            }
        }
    }

    // ----- E0304 ---------------------------------------------------------

    /// The place that the bindings of an arm with pattern `pat` borrow
    /// from, if the scrutinee is a reference to a place and the pattern
    /// binds a reference.
    fn held(&self, scrut: ExprId, pat: PatId, construct: &'static str) -> Option<Held> {
        let binding = self.cx.ref_binding(pat)?;
        let mut sources = vec![];
        let mutable = match self.cx.m.expr(scrut).kind {
            ExprKind::Ref(mutable, a) => {
                self.cx.place_sources(a, &mut sources);
                mutable
            }
            _ => {
                let mutable = self.cx.t.tcx.borrow_mutability(self.cx.t.ty(scrut))?;
                self.cx.ref_sources(scrut, &mut sources);
                mutable
            }
        };
        if sources.is_empty() {
            return None;
        }
        let holder = match &self.cx.m.pat(binding).kind {
            PatKind::Binding(name, _) => format!("`{}`", self.cx.name(name.sym)),
            _ => unreachable!("ref_binding returns bindings"),
        };
        let in_rc = match self.cx.m.expr(scrut).kind {
            ExprKind::Ref(_, a) => self.cx.around_rc(a).is_some(),
            _ => false,
        };
        Some(Held {
            sources,
            mutable,
            in_rc,
            binding: self.cx.m.pat(binding).span,
            holder,
            construct,
        })
    }

    /// The vector that a `for` loop over `target`, with loop variable
    /// pattern `pat`, borrows for its whole body, if it is a place: `v`
    /// for `&v` and `&mut v`, `*r` for a reference `r`. Unlike a match
    /// arm, the loop holds the borrow even if `pat` binds nothing: the
    /// loop reads the vector's elements while it runs.
    fn loop_held(&self, target: ExprId, pat: PatId) -> Option<Held> {
        let tcx = &self.cx.t.tcx;
        let ty = self.cx.t.ty(target);
        tcx.pointee(ty)?;
        tcx.vec_elem(tcx.auto_deref(ty))?;
        let mutable = tcx.deref_mutability(ty) == Some(true);
        let mut sources = vec![];
        match self.cx.m.expr(target).kind {
            ExprKind::Ref(_, a) => self.cx.place_sources(a, &mut sources),
            _ => self.cx.ref_sources(target, &mut sources),
        }
        // A reference to a temporary (`&s.chars()`) borrows no variable.
        if sources.is_empty() {
            return None;
        }
        let holder = match &self.cx.m.pat(pat).kind {
            PatKind::Binding(name, _) => {
                format!("the loop variable `{}`", self.cx.name(name.sym))
            }
            _ => "the loop variable".to_string(),
        };
        let in_rc = match self.cx.m.expr(target).kind {
            ExprKind::Ref(_, a) => self.cx.around_rc_deref(a).is_some(),
            _ => self.cx.around_rc_deref(target).is_some(),
        };
        Some(Held {
            sources,
            mutable,
            in_rc,
            binding: self.cx.m.pat(pat).span,
            holder,
            construct: "for",
        })
    }

    /// E0304 for each access in an arm that would change, move or
    /// (for a `&mut` borrow) borrow the place its bindings borrow from.
    fn check_arm(&mut self, held: &Held, uses: Vec<Use>) {
        for u in uses {
            let conflict = match u.access {
                Access::Move | Access::Assign | Access::Mut => true,
                Access::Shared => held.mutable,
                Access::Read => false,
            };
            if !conflict {
                continue;
            }
            if let Some(s) = held.sources.iter().find(|s| u.path.overlaps(&s.path)) {
                self.errors.push(arm_conflict(held, &s.text, &u));
            }
        }
    }
}

/// Whether `a`, made by an earlier argument, conflicts with `b`, made by
/// a later one, given that their places overlap.
///
/// A lasting borrow is live from when its argument is evaluated until the
/// call returns, so it conflicts with what the later arguments do: `&mut`
/// with any use, `&` with a change. Before it starts, only a move matters:
/// the borrow would see a moved value. An auto-ref'd `&mut self` receiver
/// is like Rust's two-phase borrow: it is only reserved while the other
/// arguments are evaluated, so they may still read the receiver
/// (`p.set(p.x + 1)`), as long as they don't pass it on.
fn call_conflicts(a: &Use, b: &Use) -> bool {
    use Access::*;
    match (a.lasting, b.lasting) {
        (true, true) => a.in_call().conflicts(b.in_call()),
        (true, false) if a.receiver && a.access == Mut => {
            matches!(b.access, Mut | Move | Assign)
        }
        (true, false) => a.in_call().conflicts(b.access),
        (false, true) => a.access == Move,
        (false, false) => false,
    }
}

fn kind(access: Access) -> &'static str {
    match access {
        Access::Mut | Access::Assign => "mutable",
        Access::Shared | Access::Read | Access::Move => "shared",
    }
}

/// E0303 for the conflicting accesses `a` and `b` (in argument order) in
/// a call to `callee`. The primary label is on the later one, `b`.
fn call_conflict(callee: &str, a: &Use, b: &Use) -> Diagnostic {
    let (at, bt) = (&a.text, &b.text);
    // `a += b` is checked as a call to `+=` with `a` as its receiver.
    let compound = callee.ends_with('=') && !matches!(callee, "==" | "!=");
    let same_call = if compound {
        format!("in the same `{callee}`")
    } else {
        "in the same call".to_string()
    };
    let (msg, label) = match (a.access, b.access) {
        (Access::Move, _) => (
            format!("cannot borrow `{bt}` after `{at}` is moved {same_call}"),
            format!("{} borrow here, after the move", kind(b.access)),
        ),
        (Access::Mut, Access::Mut) => (
            format!("cannot borrow `{bt}` as mutable more than once {same_call}"),
            "second mutable borrow here".to_string(),
        ),
        (_, Access::Mut | Access::Shared) => (
            format!(
                "cannot borrow `{bt}` as {} because it is also borrowed as {} {same_call}",
                kind(b.access),
                kind(a.access)
            ),
            format!("{} borrow here", kind(b.access)),
        ),
        (_, Access::Read) => (
            format!("cannot use `{bt}` because it is borrowed as mutable {same_call}"),
            format!("`{bt}` is read here"),
        ),
        (_, Access::Move) => (
            format!("cannot move out of `{bt}` because it is borrowed {same_call}"),
            format!("`{bt}` is moved here"),
        ),
        (_, Access::Assign) => (
            format!("cannot assign to `{bt}` because it is borrowed {same_call}"),
            format!("`{bt}` is assigned here"),
        ),
    };
    let first_label = match (a.access, a.receiver) {
        (Access::Move, _) => a.label(format!("`{at}` is moved here")),
        (Access::Read, _) => a.label(format!("`{at}` is read here")),
        (Access::Assign, _) => a.label(format!("`{at}` is assigned here")),
        (_, true) if compound => format!(
            "`{callee}` borrows `{at}` as {} while the right side is evaluated",
            kind(a.access)
        ),
        (_, true) => format!("`{callee}` borrows `{at}` as {} for `self`", kind(a.access)),
        (Access::Mut, false) if b.access == Access::Mut && at == bt => {
            a.label("first mutable borrow here".to_string())
        }
        _ => a.label(format!("{} borrow of `{at}` here", kind(a.access))),
    };
    let label = match b.by {
        _ if b.callee => format!("calling it borrows it as {}", kind(b.access)),
        // The receiver of a method is an argument like any other here.
        By::Code => label,
        By::ClosureBody | By::NewClosure => b.label(label),
    };
    let d = Diagnostic::error("E0303", msg)
        .primary(b.span, label)
        .secondary(a.span, first_label);
    if b.callee {
        return d.note(if b.access == Access::Mut {
            format!("a function that changes what it holds, like `{callee}`, must not be reachable through its own arguments")
        } else {
            format!("the call could change or free `{callee}` while it runs")
        });
    }
    if compound && a.receiver {
        return d
            .note(format!(
                "`{callee}` changes its left side after the right side is evaluated, so the right side may read it but not change it, nor the vector or box that holds it"
            ))
            .hint(format!(
                "compute the right side into a variable first: `let x = ...`, then `{at} {callee} x`"
            ));
    }
    let callee = if callee.starts_with("this value") {
        // The function has no name: `make()(&x)`.
        "the function".to_string()
    } else {
        format!("`{callee}`")
    };
    let d = d.note(if by_closure(a) || by_closure(b) {
        format!("{callee} may run the closure at any time until it returns")
    } else {
        format!("the borrows passed to {callee} last until it returns")
    });
    let copies = |h: &String| h.contains("copy") && (a.no_clone || b.no_clone);
    match call_hint(a, b) {
        Some(h) if !copies(&h) => d.hint(h),
        Some(_) | None => d,
    }
}

/// Whether the body of a closure that is passed to a call makes the access.
fn by_closure(u: &Use) -> bool {
    u.lasting && u.by == By::ClosureBody
}

/// The hint for an E0303 conflict, if there is a mechanical fix.
fn call_hint(a: &Use, b: &Use) -> Option<String> {
    let (at, bt) = (&a.text, &b.text);
    let elems = [a, b].iter().all(|u| u.path.steps.contains(&Step::Elem));
    if elems && a.access != Access::Move {
        return Some(
            "an index is only known when the program runs, so two elements of one vector count as the same place: use them in separate calls, or exchange them with the vector's `swap(i, j)`"
                .to_string(),
        );
    }
    // `.clone()` sees through references: `*r` is copied as `r.clone()`.
    let copy = |t: &str| format!("{}.clone()", t.strip_prefix('*').unwrap_or(t));
    if by_closure(a) || by_closure(b) {
        return match (a.in_call(), b.in_call()) {
            (Access::Shared, Access::Mut) if !by_closure(a) => {
                let and = if a.receiver { "" } else { "&" };
                Some(format!(
                    "make the change after the call, or let the call use a copy: `{and}{}`",
                    copy(at)
                ))
            }
            (Access::Mut, Access::Mut) if a.path != b.path => Some(
                "different fields don't overlap: borrow and use only the fields that are needed"
                    .to_string(),
            ),
            (Access::Mut, Access::Shared) if by_closure(b) => Some(format!(
                "copy what the closure needs into a variable before the call: `let x = {}`",
                if b.access == Access::Read {
                    bt.to_string()
                } else {
                    copy(bt)
                }
            )),
            _ => None,
        };
    }
    match (a.access, b.access) {
        (Access::Move, _) => Some(format!("move a copy instead: `{}`", copy(at))),
        (Access::Mut, Access::Mut) if a.receiver => None,
        (Access::Mut, Access::Mut) if a.path == b.path => at
            .strip_prefix('*')
            .map(|r| format!("`{r}` is a `&mut` reference: it can be passed only once per call")),
        (Access::Mut, Access::Mut) => Some(
            "borrows of different fields don't overlap: borrow only the fields the call needs"
                .to_string(),
        ),
        (_, Access::Read) => Some(format!(
            "copy the value into a variable before the call: `let v = {bt}`"
        )),
        (_, Access::Move) => Some(format!("pass a copy instead: `{}`", copy(bt))),
        (_, Access::Assign) => Some(format!(
            "assign to `{bt}` before the call, not inside an argument"
        )),
        (Access::Shared, Access::Mut) => Some(format!(
            "if the call needs the old value too, pass a copy: `&{}`",
            copy(at)
        )),
        (Access::Mut, Access::Shared) => Some(format!(
            "if the call needs the old value too, pass a copy: `&{}`",
            copy(bt)
        )),
        _ => None,
    }
}

/// E0308 for the access `u`, in a guard, which changes `matched`, the
/// place (written `text`) that the `match` on `scrut` looks at.
fn guard_conflict(cx: &Checker<'_>, scrut: ExprId, text: &str, u: &Use) -> Diagnostic {
    let ut = &u.text;
    let (msg, label) = match u.access {
        Access::Move => (
            format!("cannot move out of `{ut}` in a match guard"),
            format!("`{ut}` is moved here"),
        ),
        Access::Assign => (
            format!("cannot assign to `{ut}` in a match guard"),
            format!("`{ut}` is assigned here"),
        ),
        _ => (
            format!("cannot borrow `{ut}` as mutable in a match guard"),
            "mutable borrow here".to_string(),
        ),
    };
    Diagnostic::error("E0308", msg)
        .primary(u.span, u.label(label))
        .secondary(cx.span(scrut), format!("the `match` looks at `{text}`"))
        .note("a guard runs after the arm's bindings are made, and if it fails, the next arms match the same value: it must not change")
        .hint("make the change in the arm's body, or before the `match`")
}

/// E0304 for the access `u` inside an arm or a loop body that borrows
/// `held`.
fn arm_conflict(held: &Held, text: &str, u: &Use) -> Diagnostic {
    let (ut, b, c) = (&u.text, &held.holder, held.construct);
    let (msg, label) = match u.access {
        Access::Move => (
            format!("cannot move out of `{ut}` while {b} borrows it"),
            format!("`{ut}` is moved here"),
        ),
        Access::Assign => (
            format!("cannot assign to `{ut}` while {b} borrows it"),
            format!("`{ut}` is assigned here"),
        ),
        Access::Mut => (
            format!("cannot borrow `{ut}` as mutable while {b} borrows it"),
            "mutable borrow here".to_string(),
        ),
        Access::Shared | Access::Read => (
            format!("cannot borrow `{ut}` while {b} borrows it as mutable"),
            "shared borrow here".to_string(),
        ),
    };
    let label = u.label(label);
    let scope = match c {
        "match" => "the arm",
        "if let" => "the block",
        "for" => "the loop",
        _ => "the loop body",
    };
    let how = if held.mutable {
        "mutably borrows"
    } else {
        "borrows"
    };
    let borrows = format!("{b} {how} from `{}` until the end of {scope}", text);
    let copy = ut.strip_prefix('*').unwrap_or(ut);
    let (note, hint) = if c == "for" {
        let note = format!(
            "the loop variable is a reference to each element of `{}` in turn, so the loop borrows all of it",
            text
        );
        let hint = match u.access {
            Access::Move if held.mutable => "move it after the loop".to_string(),
            Access::Move => format!("move it after the loop, or move a copy: `{copy}.clone()`"),
            Access::Mut | Access::Assign if held.mutable => {
                "change the elements through the loop variable, or make the change after the loop"
                    .to_string()
            }
            Access::Mut | Access::Assign => {
                "make the change after the loop, or loop over a `&mut` reference and change the elements through the loop variable"
                    .to_string()
            }
            Access::Shared | Access::Read => {
                "use the loop variable, or read what you need before or after the loop".to_string()
            }
        };
        (note, hint)
    } else {
        let note = format!(
            "matching on a reference makes the bindings borrow from `{}`",
            text
        );
        let hint = match u.access {
            Access::Move if held.mutable => format!("move it after the `{c}`"),
            Access::Move => format!("move it after the `{c}`, or move a copy: `{copy}.clone()`"),
            Access::Mut | Access::Assign if held.mutable => {
                format!("change it through the bindings, or after the `{c}`")
            }
            Access::Mut | Access::Assign => format!(
                "do this after the `{c}`, or match on a `&mut` reference and change the value through the bindings"
            ),
            Access::Shared | Access::Read => {
                format!("read it through the bindings, or after the `{c}`")
            }
        };
        (note, hint)
    };
    let hint = match hint.split_once(", or move a copy") {
        Some((rest, _)) if u.no_clone => rest.to_string(),
        _ => hint,
    };
    let hint = match u.access {
        Access::Mut | Access::Assign if held.in_rc => {
            let after = if c == "for" {
                "loop"
            } else {
                &format!("`{c}`")
            };
            format!(
                "do this after the {after}: this `Rc` keeps the value alive while {b} borrows from it"
            )
        }
        _ => hint,
    };
    Diagnostic::error("E0304", msg)
        .primary(u.span, label)
        .secondary(held.binding, borrows)
        .note(note)
        .hint(hint)
}
