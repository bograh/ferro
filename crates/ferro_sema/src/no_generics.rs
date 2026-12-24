//! A stand-in until the type checker knows generics: it rejects every use
//! of their syntax. Delete this file when it does.

use ferro_diag::{Diagnostic, Diagnostics, Span};
use ferro_syntax::ast::*;

/// Reports E0101 for each parameter list and each list of type arguments.
/// Returns true if there were any; the checker can't handle such a module.
///
/// `f[int](x)` isn't reported here: it parses as an index, and is an error
/// for the checker as it was before.
pub(crate) fn reject(m: &Module, diags: &mut Diagnostics) -> bool {
    let mut spans: Vec<Span> = vec![];
    let mut params = |generics: &[GenericParam]| {
        if let (Some(first), Some(last)) = (generics.first(), generics.last()) {
            let end = last.bounds.last().unwrap_or(&last.name);
            spans.push(first.name.span.to(end.span));
        }
    };
    for item in &m.items {
        match item {
            Item::Fn(f) => params(&f.generics),
            Item::Struct(s) => params(&s.generics),
            Item::Enum(e) => params(&e.generics),
            Item::Impl(imp) => {
                params(&imp.generics);
                for f in &imp.fns {
                    params(&f.generics);
                }
            }
        }
    }
    for item in &m.items {
        if let Item::Impl(imp) = item
            && imp.generics.is_empty()
            && !matches!(imp.ty.kind, TypeExprKind::Named(_))
        {
            spans.push(imp.ty.span);
        }
    }
    for e in &m.exprs {
        match &e.kind {
            ExprKind::TypeArgs(..) | ExprKind::Type(_) => spans.push(e.span),
            ExprKind::StructLit(name, _) if matches!(m.expr(*name).kind, ExprKind::Index(..)) => {
                spans.push(m.expr(*name).span)
            }
            _ => {}
        }
    }
    for &span in &spans {
        diags.push(Diagnostic::error("E0101", "generics are not supported yet").primary(span, ""));
    }
    !spans.is_empty()
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    #[test]
    fn each_use_is_reported_once() {
        for src in [
            "fn f[T: Copy](x: T) -> T { x }",
            "type S[T] struct { x: T }",
            "type E[T] enum { A(x: T) }",
            "type S struct {}\nimpl[T] S[T] {}",
            "impl Vec[int] { fn f(&self) {} }",
            "type S struct {}\nimpl S { fn f[T](&self, x: T) {} }",
            "fn f() { g[int, bool](1) }",
            "fn f() { let s = S[int] { x: 1 } }",
            "fn f() { let s = S[int, bool] { x: 1 } }",
        ] {
            let mut interner = Interner::new();
            let mut diags = Diagnostics::new();
            let m = parse(&SourceFile::new("test.fe", src), &mut interner, &mut diags);
            assert!(!diags.has_errors(), "{src}");
            crate::check(&m, &interner, &mut diags);
            let messages: Vec<&str> = diags.iter().map(|d| d.message.as_str()).collect();
            assert_eq!(messages, ["generics are not supported yet"], "{src}");
        }
    }
}
