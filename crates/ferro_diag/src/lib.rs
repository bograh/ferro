//! Spans, source files and diagnostics shared by every compiler stage.

mod diagnostic;
mod render;
mod source;
mod span;

pub use diagnostic::{Diagnostic, Diagnostics, Label, Severity};
pub use render::render;
pub use source::SourceFile;
pub use span::Span;
