//! Hints for mechanical fixes (spec §4): a similar name for one that isn't
//! found, `&x` for a value passed where a reference is wanted, a
//! conversion between numeric types, a float literal for an integer one,
//! and the parentheses of a method named like a field.

use ferro_diag::Diagnostic;
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::expr::PlaceMut;
use crate::{BuiltinEnum, ChanMethod, EnumFn, StringMethod, Ty, TyKind, VecFn, VecMethod};

/// The built-in types, by name, as candidates for a misspelt type. `Rc`
/// is so short that it would be suggested for too many names.
const BUILTIN_TYPES: [&str; 19] = [
    "int", "uint", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64", "bool",
    "char", "String", "Vec", "Box", "Option", "Result",
];

/// The functions every program can call.
const BUILTIN_FNS: [&str; 10] = [
    "print",
    "println",
    "eprintln",
    "format",
    "panic",
    "assert",
    "assert_eq",
    "read_line",
    "read_file",
    "chan",
];

/// The number of single-character insertions, deletions and
/// substitutions that turn `a` into `b` (Levenshtein distance, on chars).
pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    // `row[j]`: the distance between the prefix of `a` seen so far and
    // the first `j` chars of `b`.
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let substitute = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// The candidate closest to `name`, if `name` is longer than 2 characters
/// and the candidate is at most 2 edits away, and fewer edits than it has
/// characters (`s` is not a misspelling of `std`). Ties go to the
/// candidate that sorts first, so the choice doesn't depend on hash order.
pub(crate) fn similar_name<'c>(
    name: &str,
    candidates: impl IntoIterator<Item = &'c str>,
) -> Option<&'c str> {
    if name.chars().count() <= 2 {
        return None;
    }
    candidates
        .into_iter()
        .filter(|c| *c != name)
        .map(|c| (edit_distance(name, c), c))
        .filter(|(d, c)| *d <= 2 && *d < c.chars().count())
        .min()
        .map(|(_, c)| c)
}

impl Checker<'_> {
    /// `d` with the hint "a similar name exists" if one of `candidates`
    /// is close to `name`.
    pub(crate) fn similar_name_hint<'c>(
        &self,
        d: Diagnostic,
        name: Symbol,
        candidates: impl IntoIterator<Item = &'c str>,
    ) -> Diagnostic {
        match similar_name(self.name(name), candidates) {
            Some(similar) => d.hint(format!("a similar name exists: `{similar}`")),
            None => d,
        }
    }

    /// The names of the variables in scope.
    pub(crate) fn local_names(&self) -> Vec<&str> {
        let syms = self.scopes.iter().flat_map(|s| s.keys());
        syms.map(|&s| self.name(s)).collect()
    }

    /// The names of the functions a call can name.
    pub(crate) fn fn_names(&self) -> Vec<&str> {
        let user = self.names().fns.keys().map(|&s| self.name(s));
        user.chain(BUILTIN_FNS).collect()
    }

    /// The names of the types a program can write.
    pub(crate) fn type_names(&self) -> Vec<&str> {
        let params = self.type_params.iter().map(|(s, _)| s);
        let user = self.names().types.keys().chain(params);
        user.map(|&s| self.name(s)).chain(BUILTIN_TYPES).collect()
    }

    /// The fields of the struct type `ty` that aren't private here.
    pub(crate) fn field_names(&self, ty: Ty) -> Vec<&str> {
        match self.t.tcx.adt_of(ty) {
            Some((_, def)) if !def.is_enum() => {
                let fields = def.fields().iter();
                let fields = fields.filter(|f| self.can_use_field(ty, f));
                fields.map(|f| f.name.as_str()).collect()
            }
            _ => vec![],
        }
    }

    /// The variants of the enum type `ty`.
    pub(crate) fn variant_names(&self, ty: Ty) -> Vec<&str> {
        match self.t.tcx.adt_of(ty) {
            Some((_, def)) => def.variants().iter().map(|v| v.name.as_str()).collect(),
            None => vec![],
        }
    }

    /// The methods (with a `self` receiver) of the user type `ty`, or its
    /// associated functions (without one).
    pub(crate) fn user_method_names(&self, ty: Ty, with_receiver: bool) -> Vec<&str> {
        let decl = self.decl_of(ty);
        let fns = self.methods.iter();
        let fns = fns.filter(|((owner, _), _)| Some(*owner) == decl);
        fns.filter(|(_, id)| self.t.fn_info(**id).receiver.is_some() == with_receiver)
            .filter(|(_, id)| self.can_use(self.fn_home(**id)))
            .map(|((_, sym), _)| self.name(*sym))
            .chain(with_receiver.then_some("clone"))
            .collect()
    }

    /// The number of arguments of the method `sym` of `ty` (after
    /// auto-deref), if `ty` has such a method: for the hint on `v.len`
    /// written without parentheses.
    pub(crate) fn method_arity(&mut self, ty: Ty, sym: Symbol) -> Option<usize> {
        let name = self.name(sym).to_string();
        let name = name.as_str();
        let conversion = name
            .strip_prefix("as_")
            .and_then(crate::check::primitive_type)
            .is_some_and(|target| self.can_convert(ty, target));
        if name == "clone" || conversion {
            return Some(0);
        }
        if ty == Ty::STRING {
            let m = StringMethod::named(name)?;
            return Some(self.string_sig(m).0.len());
        }
        if self.t.tcx.vec_elem(ty).is_some() {
            if VecFn::named(name).is_some() {
                return Some(1);
            }
            let m = VecMethod::named(name)?;
            return Some(self.vec_sig(m, ty).0.len());
        }
        if self.t.tcx.task_result(ty).is_some() {
            return (name == "join").then_some(0);
        }
        if self.t.tcx.mutex_inner(ty).is_some() {
            return (name == "lock").then_some(1);
        }
        if let Some(which) = self.t.tcx.builtin_enum_of(ty) {
            let methods: &[&str] = match which {
                BuiltinEnum::Option => &["is_some", "is_none", "unwrap"],
                BuiltinEnum::Result => &["is_ok", "is_err", "unwrap", "ok", "err"],
            };
            return match name {
                "unwrap_or" => Some(1),
                _ if methods.contains(&name) => Some(0),
                _ if EnumFn::named(which, name).is_some() => Some(1),
                _ => None,
            };
        }
        if let Some((end, _)) = self.t.tcx.chan_of(ty) {
            return match ChanMethod::named(end, name)? {
                ChanMethod::Send => Some(1),
                ChanMethod::Recv => Some(0),
            };
        }
        let id = self.usable_method_of(ty, sym)?;
        let info = self.t.fn_info(id);
        info.receiver?;
        Some(info.sig.params.len() - 1)
    }

    /// The hint for `base.name`, which names no field of `ty`: call the
    /// method of that name, or use a similar field.
    pub(crate) fn unknown_field_hint(
        &mut self,
        d: Diagnostic,
        base: ExprId,
        ty: Ty,
        name: Symbol,
    ) -> Diagnostic {
        let method = self.name(name).to_string();
        if let Some(arity) = self.method_arity(ty, name) {
            let args = if arity == 0 { "" } else { ".." };
            let call = match self.expr_text(base) {
                Some(base) => format!("call it: `{base}.{method}({args})`"),
                None => format!("call it with parentheses: `.{method}({args})`"),
            };
            return d.hint(format!("`{method}` is a method; {call}"));
        }
        self.similar_name_hint(d, name, self.field_names(ty))
    }

    /// `e` as written, if it is a place (`x`, `p.name`, `v[i]`); other
    /// expressions can't be shown in a hint.
    pub(crate) fn expr_text(&self, e: ExprId) -> Option<String> {
        match self.m.expr(e).kind {
            ExprKind::Name(_)
            | ExprKind::Field(..)
            | ExprKind::TupleField(..)
            | ExprKind::Index(..)
            | ExprKind::Deref(_) => Some(self.place_text(e)),
            _ => None,
        }
    }

    /// The hint for passing `e` where `&mut` is wanted when `&mut e`
    /// isn't allowed: what to change first.
    fn mut_borrow_hint(&self, e: ExprId) -> Option<String> {
        let text = self.expr_text(e)?;
        match self.place_mutability(e) {
            PlaceMut::Local(l) if !self.t.local(l).mutable => {
                let name = self.name(self.t.local(l).name);
                Some(match (self.is_param(l), name) {
                    (true, "self") => self.immutable_hint(l),
                    (true, _) => {
                        format!("{}, then borrow it: `&mut {text}`", self.immutable_hint(l))
                    }
                    (false, _) => {
                        format!("declare `{name}` with `var`, then borrow it: `&mut {text}`")
                    }
                })
            }
            PlaceMut::BehindRef(false) => Some(self.read_only(e, None).hint),
            _ => None,
        }
    }

    /// `mismatch_hint` for functions of one signature but another kind:
    /// `None` if that isn't what is wrong, `Some(None)` if there is no
    /// hint.
    fn fn_mismatch_hint(&self, e: ExprId, found: Ty, expected: Ty) -> Option<Option<String>> {
        let tcx = &self.t.tcx;
        let to = tcx.fn_ty(expected)?;
        let from = tcx.fn_ty(tcx.strip_refs(found))?;
        if from.params != to.params || from.ret != to.ret {
            return None;
        }
        let owned = tcx.fn_ty(found).is_some_and(|f| !f.borrowed);
        let may_change = from.mutable && !to.mutable;
        Some(match (to.borrowed, e) {
            (_, _) if may_change => Some(format!(
                "a `{}` may change what it holds each time it is called; what takes it here must be a `{}`",
                self.ty_name(found),
                if to.borrowed { "&mut fn" } else { "mut fn" }
            )),
            (true, e) if owned => {
                let amp = if from.mutable { "&mut " } else { "&" };
                if from.mutable
                    && let Some(hint) = self.mut_borrow_hint(e)
                {
                    return Some(Some(hint));
                }
                Some(match self.expr_text(e) {
                    Some(text) => format!("borrow it: `{amp}{text}`"),
                    None => format!("borrow it with `{}`", amp.trim_end()),
                })
            }
            (false, e) if !owned => Some(match self.m.expr(e).kind {
                ExprKind::Ref(_, a) => match self.expr_text(a) {
                    Some(text) => format!("pass the function itself: `{text}`"),
                    None => "pass the function itself, without the `&`".to_string(),
                },
                _ => "a borrowed function can't be stored or returned; take an owned one, `fn(..)`"
                    .to_string(),
            }),
            _ => None,
        })
    }

    /// The hint for a borrowed function where a reference to an owned one
    /// is expected, by code that may put another function in its place.
    pub(crate) fn borrowed_fn_hint(&self, found: Ty, expected: Ty) -> Option<String> {
        let tcx = &self.t.tcx;
        let (_, mutable) = tcx.pointee(expected)?;
        tcx.fn_ty(found).filter(|f| f.borrowed)?;
        let amp = if mutable { "&mut " } else { "&" };
        Some(format!(
            "this takes a reference to a variable or field, such as one with an owned function: `{amp}x`"
        ))
    }

    /// A mechanical fix for using `e`, of type `found`, where `expected`
    /// is required.
    pub(crate) fn mismatch_hint(&self, e: ExprId, found: Ty, expected: Ty) -> Option<String> {
        let tcx = &self.t.tcx;
        if let Some(hint) = self.borrowed_fn_hint(found, expected) {
            return Some(hint);
        }
        if let Some(hint) = self.fn_mismatch_hint(e, found, expected) {
            return hint;
        }
        if self.mentions_dyn(expected)
            && let Some(hint) = self.dyn_mismatch_hint(self.expr_text(e), found, expected)
        {
            return Some(hint);
        }
        // `f(x)` where `f` takes `&T`: borrow `x`.
        if let TyKind::Ref(mutable, inner) = *tcx.kind(expected)
            && inner == found
        {
            let amp = if mutable { "&mut " } else { "&" };
            // Following `&mut x` must not lead straight into E0302.
            if mutable && let Some(hint) = self.mut_borrow_hint(e) {
                return Some(hint);
            }
            return Some(match self.expr_text(e) {
                Some(text) => format!("borrow it: `{amp}{text}`"),
                None => format!("borrow it with `{}`", amp.trim_end()),
            });
        }
        let numeric = |t: Ty| tcx.is_int(t) || tcx.is_float(t);
        if !numeric(found) || !numeric(expected) {
            return None;
        }
        // `let y: f64 = 1`: an integer literal doesn't become a float.
        if tcx.is_float(expected) {
            let literal = match self.m.expr(e).kind {
                ExprKind::Int(v) => Some(v.to_string()),
                ExprKind::Unary(UnOp::Neg, a) => match self.m.expr(a).kind {
                    ExprKind::Int(v) => Some(format!("-{v}")),
                    _ => None,
                },
                _ => None,
            };
            if let Some(literal) = literal {
                return Some(format!("write it as a float literal: `{literal}.0`"));
            }
        }
        if self.is_number_literal(e) {
            return None;
        }
        let method = format!("as_{}", self.ty_name(expected));
        Some(match self.expr_text(e) {
            Some(text) => format!("convert it: `{text}.{method}()`"),
            None => format!("convert it with `.{method}()`"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distances() {
        assert_eq!(edit_distance("length", "length"), 0);
        assert_eq!(edit_distance("lenght", "length"), 2);
        assert_eq!(edit_distance("alpah", "alpha"), 2);
        assert_eq!(edit_distance("cont", "count"), 1);
        assert_eq!(edit_distance("counts", "count"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("héllo", "hello"), 1);
    }

    #[test]
    fn similar_names() {
        let names = ["length", "width", "len"];
        assert_eq!(similar_name("lenght", names), Some("length"));
        assert_eq!(similar_name("widht", names), Some("width"));
        assert_eq!(similar_name("height", names), None);
        // Short names match too much to be useful.
        assert_eq!(similar_name("ln", names), None);
        assert_eq!(similar_name("std", ["s", "st"]), Some("st"));
        assert_eq!(similar_name("std", ["s", "x"]), None);
        // The closest wins, then the first in order.
        assert_eq!(similar_name("lenn", names), Some("len"));
        assert_eq!(similar_name("abc", ["abd", "abe"]), Some("abd"));
        assert_eq!(similar_name("abc", ["abe", "abd"]), Some("abd"));
    }
}
