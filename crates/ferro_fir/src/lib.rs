//! FIR (Ferro IR): a control-flow graph per function with explicit places,
//! operands and terminators. Every backend consumes FIR.

mod fir;
pub mod growth;
mod lower;
pub mod mono;
pub mod pretty;
mod validate;

pub use fir::*;
pub use lower::lower_module;
pub use pretty::pretty_fn;
pub use validate::validate;
