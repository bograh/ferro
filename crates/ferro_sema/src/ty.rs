/// Semantic types. `Never` is the type of `return`, `break`, `continue` and
/// `panic(...)`; it coerces to every type. `Error` marks an expression whose
/// type could not be determined (an error was already reported).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Int,
    Bool,
    Unit,
    Never,
    Error,
}

impl Ty {
    pub fn name(self) -> &'static str {
        match self {
            Ty::Int => "i64",
            Ty::Bool => "bool",
            Ty::Unit => "()",
            Ty::Never => "!",
            Ty::Error => "{error}",
        }
    }
}
