//! Exhaustiveness and reachability of patterns.
//!
//! This is the *usefulness* algorithm from Maranget, "Warnings for pattern
//! matching" (2007). A pattern vector `v` is useful with respect to a
//! matrix of earlier rows if some value matches `v` but no row. Then:
//!
//! - an arm is unreachable if its pattern isn't useful after the arms
//!   above it (guarded arms don't count as covering anything);
//! - a `match` is exhaustive if `_` isn't useful after all its arms, and
//!   the value that makes `_` useful is the *witness* in the error.
//!
//! Integer and `char` patterns are ranges. Before specializing on them,
//! the type's range is split at every range boundary that appears in the
//! column, so each piece is either fully inside or fully outside every row.

use crate::{FieldDef, Ty, TyCtx, TyKind};

/// The head constructor of a deconstructed pattern.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ctor {
    /// `_` or a binding: matches anything.
    Wild,
    /// The only constructor of a tuple, struct or `()`.
    Single,
    Variant(u32),
    Bool(bool),
    /// Integers, and `char`s as code points. Inclusive.
    Range(i128, i128),
    /// Values no pattern can name (floats, and values of a type
    /// parameter): only a wildcard covers them.
    Opaque,
    /// `p | q`: the alternatives are the fields.
    Or,
}

/// A pattern reduced to a constructor and sub-patterns.
#[derive(Clone, Debug)]
pub(crate) struct DPat {
    pub ctor: Ctor,
    pub fields: Vec<DPat>,
}

impl DPat {
    pub fn wild() -> DPat {
        DPat {
            ctor: Ctor::Wild,
            fields: vec![],
        }
    }

    pub fn new(ctor: Ctor, fields: Vec<DPat>) -> DPat {
        DPat { ctor, fields }
    }
}

/// What checking one `match` found.
#[derive(Debug, Default)]
pub(crate) struct MatchReport {
    /// Up to `MAX_WITNESSES + 1` values no arm matches, already formatted.
    pub missing: Vec<String>,
    /// Indices of arms that can never run.
    pub unreachable: Vec<usize>,
}

/// How many missing patterns an error lists before saying "and more".
pub(crate) const MAX_WITNESSES: usize = 3;

/// Checks the arms of a `match` on a value of type `scrut_ty`. Each arm is
/// its pattern and whether it has a guard.
pub(crate) fn check_match(tcx: &TyCtx, scrut_ty: Ty, arms: &[(DPat, bool)]) -> MatchReport {
    let cx = Cx { tcx };
    let ty = cx.peel(scrut_ty);
    let mut report = MatchReport::default();
    let mut rows: Vec<Vec<DPat>> = vec![];
    for (i, (pat, guarded)) in arms.iter().enumerate() {
        if cx.useful(&rows, std::slice::from_ref(pat), &[ty]).is_none() {
            report.unreachable.push(i);
        }
        if !guarded {
            rows.push(vec![pat.clone()]);
        }
    }
    // Each witness is added as a row, so the next search finds a new one.
    while report.missing.len() <= MAX_WITNESSES {
        let Some(w) = cx.useful(&rows, &[DPat::wild()], &[ty]) else {
            break;
        };
        report.missing.push(cx.show(&w[0], ty));
        rows.push(w);
    }
    report
}

/// True if `pat` matches every value of type `ty`.
pub(crate) fn is_irrefutable(tcx: &TyCtx, ty: Ty, pat: &DPat) -> bool {
    let cx = Cx { tcx };
    let ty = cx.peel(ty);
    cx.useful(&[vec![pat.clone()]], &[DPat::wild()], &[ty])
        .is_none()
}

struct Cx<'a> {
    tcx: &'a TyCtx,
}

impl Cx<'_> {
    /// Patterns look through references, so columns hold the referent type.
    fn peel(&self, mut ty: Ty) -> Ty {
        while let TyKind::Ref(_, inner) = self.tcx.kind(ty) {
            ty = *inner;
        }
        ty
    }

    /// The types of the fields of constructor `c` of type `ty`.
    fn ctor_fields(&self, c: &Ctor, ty: Ty) -> Vec<Ty> {
        let tys: Vec<Ty> = match (c, self.tcx.kind(ty)) {
            (Ctor::Single, TyKind::Tuple(elems)) => elems.clone(),
            (Ctor::Single, TyKind::Adt(id)) => {
                self.tcx.adt(*id).fields().iter().map(|f| f.ty).collect()
            }
            (Ctor::Variant(v), TyKind::Adt(id)) => self.tcx.adt(*id).variants()[*v as usize]
                .fields
                .iter()
                .map(|f| f.ty)
                .collect(),
            _ => vec![],
        };
        tys.into_iter().map(|t| self.peel(t)).collect()
    }

    /// Every constructor of `ty`. Empty for types with no values.
    fn all_ctors(&self, ty: Ty) -> Vec<Ctor> {
        match self.tcx.kind(ty) {
            TyKind::Bool => vec![Ctor::Bool(false), Ctor::Bool(true)],
            TyKind::Int(it) => vec![Ctor::Range(it.min(), it.max())],
            // Code points, without the surrogates.
            TyKind::Char => vec![Ctor::Range(0, 0xD7FF), Ctor::Range(0xE000, 0x10FFFF)],
            TyKind::Adt(id) if self.tcx.adt(*id).is_enum() => {
                (0..self.tcx.adt(*id).variants().len())
                    .map(|v| Ctor::Variant(v as u32))
                    .collect()
            }
            TyKind::Adt(_) | TyKind::Tuple(_) | TyKind::Unit => vec![Ctor::Single],
            TyKind::Never => vec![],
            // Patterns don't look into boxes, `Rc`s, strings or vectors, and
            // nothing is known about a parameter: only `_` and bindings
            // match one.
            TyKind::Float(_)
            | TyKind::Ref(..)
            | TyKind::Box(_)
            | TyKind::String
            | TyKind::Vec(_)
            | TyKind::Rc(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Dyn(_)
            | TyKind::Param(_)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Env(_)
            | TyKind::Error => {
                vec![Ctor::Opaque]
            }
        }
    }

    /// Is `v` useful with respect to `rows`? If so, returns a witness: a
    /// pattern vector matching values that `v` matches but no row does.
    /// `tys` are the column types.
    fn useful(&self, rows: &[Vec<DPat>], v: &[DPat], tys: &[Ty]) -> Option<Vec<DPat>> {
        let Some((head, rest)) = v.split_first() else {
            return rows.is_empty().then(Vec::new);
        };
        if head.ctor == Ctor::Or {
            return head.fields.iter().find_map(|alt| {
                let mut v = vec![alt.clone()];
                v.extend_from_slice(rest);
                self.useful(rows, &v, tys)
            });
        }
        let rows = expand_or_heads(rows);
        let ty = tys[0];
        let heads: Vec<&Ctor> = rows
            .iter()
            .map(|r| &r[0].ctor)
            .filter(|c| **c != Ctor::Wild)
            .collect();
        let candidates = match &head.ctor {
            Ctor::Wild => self.all_ctors(ty),
            c => vec![c.clone()],
        };
        let pieces = split(candidates, &heads);
        if head.ctor == Ctor::Wild {
            // If the rows' constructors leave some constructor out, only
            // the rows starting with a wildcard can match it.
            let missing = pieces.iter().find(|c| !heads.iter().any(|h| covers(h, c)));
            if let Some(missing) = missing {
                let default: Vec<Vec<DPat>> = rows
                    .iter()
                    .filter(|r| r[0].ctor == Ctor::Wild)
                    .map(|r| r[1..].to_vec())
                    .collect();
                let w = self.useful(&default, rest, &tys[1..])?;
                let head_w = if heads.is_empty() {
                    DPat::wild()
                } else {
                    let n = self.ctor_fields(missing, ty).len();
                    DPat::new(missing.clone(), vec![DPat::wild(); n])
                };
                return Some(prepend(head_w, w));
            }
        }
        for c in &pieces {
            let field_tys = self.ctor_fields(c, ty);
            let n = field_tys.len();
            let spec: Vec<Vec<DPat>> = rows.iter().filter_map(|r| specialize(r, c, n)).collect();
            let mut v2 = if head.ctor == Ctor::Wild {
                vec![DPat::wild(); n]
            } else {
                head.fields.clone()
            };
            v2.extend_from_slice(rest);
            let mut tys2 = field_tys;
            tys2.extend_from_slice(&tys[1..]);
            if let Some(w) = self.useful(&spec, &v2, &tys2) {
                let (fields, rest_w) = w.split_at(n);
                return Some(prepend(
                    DPat::new(c.clone(), fields.to_vec()),
                    rest_w.to_vec(),
                ));
            }
        }
        None
    }

    /// Formats a witness pattern of type `ty` in Ferro syntax.
    fn show(&self, p: &DPat, ty: Ty) -> String {
        let fields = |c: &Ctor| -> Vec<String> {
            let tys = self.ctor_fields(c, ty);
            p.fields
                .iter()
                .zip(tys)
                .map(|(f, t)| self.show(f, t))
                .collect()
        };
        match (&p.ctor, self.tcx.kind(ty)) {
            (Ctor::Variant(v), TyKind::Adt(id)) => {
                let name = self.tcx.variant_path(self.tcx.adt(*id), *v);
                let fs = fields(&p.ctor);
                if fs.is_empty() {
                    name
                } else {
                    format!("{name}({})", fs.join(", "))
                }
            }
            (Ctor::Single, TyKind::Tuple(_)) => {
                let fs = fields(&p.ctor);
                if fs.len() == 1 {
                    format!("({},)", fs[0])
                } else {
                    format!("({})", fs.join(", "))
                }
            }
            (Ctor::Single, TyKind::Adt(id)) => {
                let def = self.tcx.adt(*id);
                let name = self.tcx.adt_name(def);
                let fs = fields(&p.ctor);
                if fs.iter().all(|f| f == "_") {
                    return format!("{name} {{ .. }}");
                }
                let known = |fd: &FieldDef| fd.public || self.tcx.is_near(def.home);
                let mut parts: Vec<String> = def
                    .fields()
                    .iter()
                    .zip(fs)
                    .filter(|(fd, _)| known(fd))
                    .map(|(fd, f)| format!("{}: {f}", fd.name))
                    .collect();
                if !def.fields().iter().all(known) {
                    parts.push("..".to_string());
                }
                format!("{name} {{ {} }}", parts.join(", "))
            }
            (Ctor::Single, _) => "()".to_string(),
            (Ctor::Bool(b), _) => b.to_string(),
            (Ctor::Range(lo, hi), TyKind::Char) => {
                let ch = |v: i128| format!("{:?}", char::from_u32(v.max(0) as u32).unwrap_or('?'));
                if lo == hi {
                    ch(*lo)
                } else {
                    format!("{}..={}", ch(*lo), ch(*hi))
                }
            }
            (Ctor::Range(lo, hi), TyKind::Int(it)) => {
                // Ranges are written closed, so they can be pasted into a
                // new arm as they are.
                match (*lo == it.min(), *hi == it.max()) {
                    _ if lo == hi => lo.to_string(),
                    (true, true) => "_".to_string(),
                    _ => format!("{lo}..={hi}"),
                }
            }
            _ => "_".to_string(),
        }
    }
}

fn prepend(head: DPat, mut rest: Vec<DPat>) -> Vec<DPat> {
    rest.insert(0, head);
    rest
}

/// Replaces each row whose first pattern is `p | q` by one row per
/// alternative.
fn expand_or_heads(rows: &[Vec<DPat>]) -> Vec<Vec<DPat>> {
    let mut out = vec![];
    for row in rows {
        if row[0].ctor == Ctor::Or {
            let alts: Vec<Vec<DPat>> = row[0]
                .fields
                .iter()
                .map(|alt| prepend(alt.clone(), row[1..].to_vec()))
                .collect();
            out.extend(expand_or_heads(&alts));
        } else {
            out.push(row.clone());
        }
    }
    out
}

/// Splits each range in `ctors` at the boundaries of the ranges in
/// `heads`, so every piece is inside or outside each head range.
fn split(ctors: Vec<Ctor>, heads: &[&Ctor]) -> Vec<Ctor> {
    let mut out = vec![];
    for c in ctors {
        let Ctor::Range(lo, hi) = c else {
            out.push(c);
            continue;
        };
        let mut bounds = vec![lo, hi + 1];
        for h in heads {
            if let Ctor::Range(a, b) = h {
                for x in [*a, *b + 1] {
                    if x > lo && x <= hi {
                        bounds.push(x);
                    }
                }
            }
        }
        bounds.sort_unstable();
        bounds.dedup();
        out.extend(bounds.windows(2).map(|w| Ctor::Range(w[0], w[1] - 1)));
    }
    out
}

/// Does a pattern with head constructor `h` match every value of the
/// (already split) constructor `c`?
fn covers(h: &Ctor, c: &Ctor) -> bool {
    match (h, c) {
        (Ctor::Wild, _) => true,
        (Ctor::Single, Ctor::Single) => true,
        (Ctor::Variant(a), Ctor::Variant(b)) => a == b,
        (Ctor::Bool(a), Ctor::Bool(b)) => a == b,
        (Ctor::Range(l, h), Ctor::Range(a, b)) => l <= a && b <= h,
        _ => false,
    }
}

/// The row with its head replaced by the head's fields, if the head
/// matches constructor `c` (which has `n` fields); `None` otherwise.
fn specialize(row: &[DPat], c: &Ctor, n: usize) -> Option<Vec<DPat>> {
    let head = &row[0];
    let mut out = match head.ctor {
        Ctor::Wild => vec![DPat::wild(); n],
        _ if covers(&head.ctor, c) => head.fields.clone(),
        _ => return None,
    };
    out.extend_from_slice(&row[1..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(lo: i128, hi: i128) -> DPat {
        DPat::new(Ctor::Range(lo, hi), vec![])
    }

    fn b(v: bool) -> DPat {
        DPat::new(Ctor::Bool(v), vec![])
    }

    fn tuple(fields: Vec<DPat>) -> DPat {
        DPat::new(Ctor::Single, fields)
    }

    #[test]
    fn integer_ranges() {
        let tcx = TyCtx::new();
        let arms = |pats: Vec<DPat>| pats.into_iter().map(|p| (p, false)).collect::<Vec<_>>();
        // u8 fully covered by three ranges.
        let r = check_match(
            &tcx,
            Ty::U8,
            &arms(vec![range(0, 9), range(10, 200), range(201, 255)]),
        );
        assert!(r.missing.is_empty() && r.unreachable.is_empty());
        // A gap is reported as the missing range.
        let r = check_match(&tcx, Ty::U8, &arms(vec![range(0, 9), range(20, 255)]));
        assert_eq!(r.missing, vec!["10..=19"]);
        let r = check_match(&tcx, Ty::U8, &arms(vec![range(1, 9)]));
        assert_eq!(r.missing, vec!["0", "10..=255"]);
        // A range covered by earlier ranges is unreachable.
        let r = check_match(
            &tcx,
            Ty::U8,
            &arms(vec![range(0, 100), range(50, 255), range(60, 70)]),
        );
        assert_eq!(r.unreachable, vec![2]);
        // i64 with no catch-all.
        let r = check_match(&tcx, Ty::I64, &arms(vec![range(0, 0)]));
        assert_eq!(
            r.missing,
            vec!["-9223372036854775808..=-1", "1..=9223372036854775807"]
        );
    }

    #[test]
    fn tuples_of_bools() {
        let mut tcx = TyCtx::new();
        let ty = tcx.intern(TyKind::Tuple(vec![Ty::BOOL, Ty::BOOL]));
        let arms = vec![
            (tuple(vec![b(true), DPat::wild()]), false),
            (tuple(vec![DPat::wild(), b(true)]), false),
        ];
        let r = check_match(&tcx, ty, &arms);
        assert_eq!(r.missing, vec!["(false, false)"]);
        // A guarded arm doesn't count towards exhaustiveness.
        let arms = vec![(DPat::wild(), true)];
        let r = check_match(&tcx, ty, &arms);
        assert_eq!(r.missing, vec!["_"]);
        assert!(is_irrefutable(
            &tcx,
            ty,
            &tuple(vec![DPat::wild(), DPat::wild()])
        ));
        assert!(!is_irrefutable(
            &tcx,
            ty,
            &tuple(vec![b(true), DPat::wild()])
        ));
        // `(true, _) | (false, _)` covers everything.
        let or = DPat::new(
            Ctor::Or,
            vec![
                tuple(vec![b(true), DPat::wild()]),
                tuple(vec![b(false), DPat::wild()]),
            ],
        );
        assert!(is_irrefutable(&tcx, ty, &or));
    }

    #[test]
    fn chars_skip_surrogates() {
        let tcx = TyCtx::new();
        let arms = vec![(range(0, 0xD7FF), false), (range(0xE000, 0x10FFFF), false)];
        assert!(check_match(&tcx, Ty::CHAR, &arms).missing.is_empty());
        let arms = vec![(range('a' as i128, 'z' as i128), false)];
        let r = check_match(&tcx, Ty::CHAR, &arms);
        assert_eq!(r.missing[0], "'\\0'..='`'");
    }

    /// Only `_` or a name covers a value of a parameter's type, also
    /// inside an enum.
    #[test]
    fn parameters_are_opaque() {
        let mut tcx = TyCtx::new();
        let t = tcx.add_param(crate::ParamDef {
            name: "T".into(),
            span: Default::default(),
            bounds: vec![],
        });
        let t = tcx.param_ty(t);
        let r = check_match(&tcx, t, &[]);
        assert_eq!(r.missing, vec!["_"]);
        let r = check_match(&tcx, t, &[(DPat::wild(), true)]);
        assert_eq!(r.missing, vec!["_"]);
        let r = check_match(&tcx, t, &[(DPat::wild(), false), (DPat::wild(), false)]);
        assert!(r.missing.is_empty());
        assert_eq!(r.unreachable, vec![1]);
        assert!(is_irrefutable(&tcx, t, &DPat::wild()));

        let opt = tcx.option(t);
        let some = DPat::new(Ctor::Variant(1), vec![DPat::wild()]);
        let none = DPat::new(Ctor::Variant(0), vec![]);
        let r = check_match(&tcx, opt, &[(some.clone(), false)]);
        assert_eq!(r.missing, vec!["None"]);
        let r = check_match(&tcx, opt, &[(none.clone(), false)]);
        assert_eq!(r.missing, vec!["Some(_)"]);
        let r = check_match(&tcx, opt, &[(some, false), (none, false)]);
        assert!(r.missing.is_empty() && r.unreachable.is_empty());
    }
}
