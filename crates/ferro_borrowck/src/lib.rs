//! Flow-sensitive ownership checks on FIR. Runs after lowering, and only
//! on programs that type-checked without errors.
//!
//! - `init`: which locals may be initialized, uninitialized or moved at
//!   each point of a function (a forward dataflow analysis).
//! - `check`: use of a moved value (E0301).
//!
//! The rules that need no dataflow (where references may go, what may be
//! moved at all) are checked earlier, by `ferro_sema`.

mod check;
pub mod init;

pub use check::check;
