//! The operations that a function applies to values and that a type of the
//! program can define itself (see `Op`): cloning, dropping, comparing,
//! hashing and printing. The growth check and specialization both need to
//! know which functions of the program those run, and the backends which
//! types to generate them for.

use ferro_diag::Span;

use crate::fir::*;

/// Every operation that `f` does on a value, with the type of the value.
/// What an operation does in turn to the parts of the value isn't listed
/// (see `TyCtx::op_parts`).
pub fn ops_of(tcx: &TyCtx, f: &FirFn) -> Vec<(Op, Ty, Span)> {
    let mut ops = vec![];
    for bb in &f.blocks {
        for s in &bb.stmts {
            let found = match &s.kind {
                StatementKind::Assign(_, Rvalue::Dyn(op, ty)) => dyn_ops(tcx, f, op, *ty),
                StatementKind::Assign(_, rv) => rvalue_op(tcx, f, rv).into_iter().collect(),
                StatementKind::Consume(_) => vec![],
                StatementKind::Drop { place, .. } => {
                    let ty = f.place_ty(tcx, place);
                    let drop = tcx.needs_drop(ty).then_some((Op::Drop, ty));
                    drop.into_iter().collect()
                }
            };
            ops.extend(found.into_iter().map(|(op, ty)| (op, ty, s.span)));
        }
        match &bb.term {
            Terminator::Call {
                callee,
                args,
                dest,
                span,
                ..
            } => {
                let found = callee_ops(tcx, f, callee, args, dest).into_iter();
                ops.extend(found.map(|(op, ty)| (op, ty, *span)));
            }
            Terminator::Goto(_)
            | Terminator::Branch { .. }
            | Terminator::Return
            | Terminator::Unreachable => {}
        }
    }
    ops
}

fn rvalue_op(tcx: &TyCtx, f: &FirFn, rv: &Rvalue) -> Option<(Op, Ty)> {
    match rv {
        Rvalue::Clone(place) => Some((Op::Clone, f.place_ty(tcx, place))),
        Rvalue::Binary(op, a, _) => {
            let op = match op {
                BinOp::Eq | BinOp::Ne => Op::Eq,
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => Op::Ord,
                BinOp::Add
                | BinOp::Sub
                | BinOp::Mul
                | BinOp::Div
                | BinOp::Rem
                | BinOp::And
                | BinOp::Or
                | BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor
                | BinOp::Shl
                | BinOp::Shr => return None,
            };
            Some((op, f.operand_ty(tcx, a)))
        }
        // An owned function takes its environment, which is dropped with
        // it. The type of the function doesn't say what is in there.
        Rvalue::Closure { env, .. } => {
            let env = f.operand_ty(tcx, env);
            tcx.needs_drop(env).then_some((Op::Drop, env))
        }
        Rvalue::Use(_)
        | Rvalue::Unary(..)
        | Rvalue::Cast(..)
        | Rvalue::Aggregate(..)
        | Rvalue::Variant(..)
        | Rvalue::Ref(..)
        | Rvalue::FnValue { .. }
        | Rvalue::FnRef(..)
        // See `dyn_ops`.
        | Rvalue::Dyn(..)
        | Rvalue::Discriminant(_)
        | Rvalue::BoxNew(_)
        | Rvalue::BoxInner(_)
        | Rvalue::Str(_)
        | Rvalue::Vec(..) => None,
    }
}

/// What the table of a new value of the type `ty`, which holds a `dyn` type,
/// can do with the value: any code that has it may use all of that.
fn dyn_ops(tcx: &TyCtx, f: &FirFn, value: &Operand, ty: Ty) -> Vec<(Op, Ty)> {
    let held = tcx.deref_target(f.operand_ty(tcx, value));
    let held = held.expect("a pointer becomes a `dyn` type");
    let bound = tcx.dyn_inside(ty).and_then(|d| tcx.dyn_of(d));
    let mut ops = vec![];
    if tcx.needs_drop(held) {
        ops.push((Op::Drop, held));
    }
    match bound.expect("the type holds a `dyn` type") {
        Bound::Display => ops.push((Op::Display, held)),
        Bound::Hash => ops.push((Op::Hash, held)),
        // Its methods are functions (see `FirModule::dyn_fns`).
        Bound::User(_) => {}
        Bound::Copy | Bound::Clone | Bound::Eq | Bound::Ord | Bound::Drop => {
            unreachable!("a trait that can't be used with `dyn`")
        }
    }
    ops
}

fn callee_ops(
    tcx: &TyCtx,
    f: &FirFn,
    callee: &Callee,
    args: &[Operand],
    dest: &Place,
) -> Vec<(Op, Ty)> {
    match callee {
        Callee::Op(op, ty) => vec![(*op, *ty)],
        // A result that nobody joins is dropped where the goroutine ends.
        Callee::Go(_) => {
            let result = tcx.task_result(f.place_ty(tcx, dest));
            let result = result.expect("`go` gives a task");
            let drop = tcx.needs_drop(result).then_some((Op::Drop, result));
            drop.into_iter().collect()
        }
        Callee::Print { pieces, .. }
        | Callee::Format { pieces }
        | Callee::Panic {
            message: PanicMessage::Format(pieces),
        } => {
            let placeholders = pieces.iter().filter_map(|p| match p {
                FmtPiece::Lit(_) => None,
                FmtPiece::Arg { debug } => Some(*debug),
            });
            // `{:?}` shows what a value is made of, whatever its type
            // defines.
            placeholders
                .zip(args)
                .filter(|(debug, _)| !debug)
                .map(|(_, a)| (Op::Display, f.operand_ty(tcx, a)))
                .collect()
        }
        Callee::Vec(m) => {
            let op = match m {
                VecMethod::Clear => Op::Drop,
                VecMethod::Contains => Op::Eq,
                VecMethod::Len
                | VecMethod::IsEmpty
                | VecMethod::Push
                | VecMethod::Pop
                | VecMethod::Insert
                | VecMethod::Remove
                | VecMethod::Swap
                | VecMethod::Reverse => return vec![],
            };
            let vec = tcx.deref_target(f.operand_ty(tcx, &args[0]));
            let elem = vec.and_then(|v| tcx.vec_elem(v));
            vec![(op, elem.expect("the receiver is a reference to a vector"))]
        }
        // The channel drops the values that are left in it.
        Callee::ChanNew => match tcx.kind(f.place_ty(tcx, dest)) {
            TyKind::Tuple(ends) => tcx
                .chan_of(ends[0])
                .map(|(_, t)| (Op::Drop, t))
                .into_iter()
                .collect(),
            _ => unreachable!("`chan` makes a pair of handles"),
        },
        Callee::VecFn(m) => match m {
            // Both drop the elements that they don't keep.
            VecFn::Filter | VecFn::Retain => {
                let vec = tcx.auto_deref(f.operand_ty(tcx, &args[0]));
                let elem = tcx.vec_elem(vec).expect("the receiver is a vector");
                vec![(Op::Drop, elem)]
            }
            VecFn::Map | VecFn::SortBy => vec![],
        },
        // What `std.mem` does to the value moves it. The functions of `Rc`
        // move the value or leave it alone; dropping a handle is a
        // statement like any other drop.
        // A function value is called like one of the program, which does its
        // operations itself.
        Callee::Fn(..)
        | Callee::Dyn(..)
        | Callee::Value(_)
        | Callee::Panic {
            message: PanicMessage::Assert(_),
        }
        | Callee::MemSwap
        | Callee::MemReplace
        | Callee::MemTake
        | Callee::String(_)
        | Callee::Rc(_)
        | Callee::Chan(..)
        | Callee::Mutex(..)
        | Callee::Select { .. }
        | Callee::ReadLine
        | Callee::ReadFile
        | Callee::TaskJoin
        | Callee::Time(_)
        | Callee::Process(_) => vec![],
    }
}
