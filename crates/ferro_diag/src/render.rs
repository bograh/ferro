use std::fmt::Write;

use crate::{Diagnostic, Label, Severity, SourceFile};

/// Render a diagnostic in rustc style:
///
/// ```text
/// error[E0201]: cannot find value `x` in this scope
///  --> main.fe:2:5
///   |
/// 2 |     x
///   |     ^ not found
/// ```
pub fn render(d: &Diagnostic, file: &SourceFile) -> String {
    let mut out = String::new();
    let severity = match d.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let _ = writeln!(out, "{severity}[{}]: {}", d.code, d.message);

    let mut labels: Vec<&Label> = d.labels.iter().collect();
    labels.sort_by_key(|l| (l.span.lo, !l.primary));
    let max_line = labels
        .iter()
        .map(|l| file.line_col(l.span.lo).0)
        .max()
        .unwrap_or(1);
    let width = max_line.to_string().len();
    let pad = " ".repeat(width);

    if let Some(main) = d.labels.iter().find(|l| l.primary).or(d.labels.first()) {
        let (line, col) = file.line_col(main.span.lo);
        let _ = writeln!(out, "{pad}--> {}:{line}:{col}", file.name);
        let _ = writeln!(out, "{pad} |");
        for label in labels {
            let (line, col) = file.line_col(label.span.lo);
            let text = file.line_text(line);
            let _ = writeln!(out, "{line:>width$} | {text}");
            let (end_line, end_col) = file.line_col(label.span.hi);
            let len = if end_line == line {
                end_col.saturating_sub(col).max(1)
            } else {
                text.chars().count().saturating_sub(col - 1).max(1)
            };
            let marker = if label.primary { "^" } else { "-" }.repeat(len);
            let message = if label.message.is_empty() {
                String::new()
            } else {
                format!(" {}", label.message)
            };
            let _ = writeln!(out, "{pad} | {}{marker}{message}", " ".repeat(col - 1));
        }
    }
    for note in &d.notes {
        let _ = writeln!(out, "{pad} = note: {note}");
    }
    for hint in &d.hints {
        let _ = writeln!(out, "{pad} = hint: {hint}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Span;

    #[test]
    fn renders_primary_and_secondary_labels() {
        let src = "fn main() {\n    let c = 1\n    let d = c\n    println(c)\n}\n";
        let file = SourceFile::new("main.fe", src);
        let moved = src.find("= c").unwrap() as u32 + 2;
        let used = src.find("println(c)").unwrap() as u32 + 8;
        let d = Diagnostic::error("E0301", "use of moved value `c`")
            .primary(Span::new(used, used + 1), "used after move")
            .secondary(Span::new(moved, moved + 1), "value moved here")
            .hint("use `c.clone()` if you need two copies");
        let expected = "\
error[E0301]: use of moved value `c`
 --> main.fe:4:13
  |
3 |     let d = c
  |             - value moved here
4 |     println(c)
  |             ^ used after move
  = hint: use `c.clone()` if you need two copies
";
        assert_eq!(render(&d, &file), expected);
    }

    #[test]
    fn renders_without_labels() {
        let file = SourceFile::new("main.fe", "");
        let d = Diagnostic::error("E0211", "no `main` function").note("every program needs one");
        assert_eq!(
            render(&d, &file),
            "error[E0211]: no `main` function\n  = note: every program needs one\n"
        );
    }
}
