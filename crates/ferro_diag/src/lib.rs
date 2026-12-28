//! Spans, source files and diagnostics shared by every compiler stage.

mod diagnostic;
mod render;
mod source;
mod span;

pub use diagnostic::{Diagnostic, Diagnostics, Label, Severity};
pub use render::{render, render_color};
pub use source::{FileId, SourceFile, SourceMap, SourceTooLarge};
pub use span::Span;
