//! Flow-sensitive ownership checks on FIR. Runs after lowering, and only
//! on programs that type-checked without errors.
//!
//! - `init`: which locals may be initialized, uninitialized or moved at
//!   each point of a function (a forward dataflow analysis).
//! - `check`: use of a moved value (E0301).
//! - `drops`: drop elaboration, which removes the drops of values that
//!   were moved away and guards uncertain ones with drop flags.
//!
//! The rules that need no dataflow (where references may go, what may be
//! moved at all) are checked earlier, by `ferro_sema`.

mod check;
mod drops;
pub mod init;

pub use check::check;
pub use drops::elaborate_drops;
