//! Finds the tests of a package, for `ferro test`.

use ferro_diag::{Diagnostic, Diagnostics, FileId};
use ferro_syntax::Interner;
use ferro_syntax::ast::Module;

use crate::{FnId, FnSource, Tables, Ty};

/// Fills in `Tables::tests`: the functions in the files that `is_test_file`
/// accepts whose names start with `test_`, in the order of the source.
/// E0507 for those that `ferro test` couldn't call.
pub fn find_tests(
    module: &Module,
    interner: &Interner,
    is_test_file: impl Fn(FileId) -> bool,
    tables: &mut Tables,
    diags: &mut Diagnostics,
) {
    let mut tests = vec![];
    for (i, info) in tables.fns.iter().enumerate() {
        let FnSource::Item(item) = info.source else {
            continue;
        };
        let f = info.source.decl(module);
        let name = interner.get(f.name.sym);
        if !name.starts_with("test_") || !is_test_file(module.origins[item].file) {
            continue;
        }
        let has = [
            (!f.generics.is_empty(), "type parameters"),
            (!f.params.is_empty(), "parameters"),
            (!matches!(info.sig.ret, Ty::UNIT | Ty::ERROR), "a result"),
        ];
        let has: Vec<&str> = has.iter().filter(|(has, _)| *has).map(|h| h.1).collect();
        if !has.is_empty() {
            let message = format!("the test `{name}` can't have {}", has.join(", or "));
            diags.push(
                Diagnostic::error("E0507", message)
                    .primary(f.name.span, format!("`ferro test` calls `{name}()`"))
                    .hint("if it isn't a test, give it a name that doesn't start with `test_`"),
            );
        }
        tests.push((f.name.span.lo, FnId(i as u32)));
    }
    tests.sort_by_key(|t| t.0);
    tables.tests = tests.into_iter().map(|t| t.1).collect();
}
