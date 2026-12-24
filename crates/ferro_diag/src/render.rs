use std::fmt::Write;

use crate::{Diagnostic, Label, Severity, SourceFile};

/// ANSI SGR styles for the parts of a rendered diagnostic. Every styled
/// span is closed with `reset`; the plain palette's strings are all empty, so
/// plain and coloured output share one layout and can't drift apart.
struct Palette {
    error: &'static str,
    warning: &'static str,
    /// The message after the header, and the words `note` and `hint`.
    bold: &'static str,
    /// `-->`, the gutter, line numbers, `=` and secondary labels.
    accent: &'static str,
    reset: &'static str,
}

const PLAIN: Palette = Palette {
    error: "",
    warning: "",
    bold: "",
    accent: "",
    reset: "",
};

/// The colours rustc uses.
const COLOR: Palette = Palette {
    error: "\x1b[1;31m",
    warning: "\x1b[1;33m",
    bold: "\x1b[1m",
    accent: "\x1b[1;34m",
    reset: "\x1b[0m",
};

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
    render_with(d, file, &PLAIN)
}

/// Render a diagnostic like [`render`], with ANSI colour escapes for a
/// terminal. Stripping the escapes gives exactly the output of `render`.
pub fn render_color(d: &Diagnostic, file: &SourceFile) -> String {
    render_with(d, file, &COLOR)
}

fn render_with(d: &Diagnostic, file: &SourceFile, p: &Palette) -> String {
    let Palette {
        bold,
        accent,
        reset,
        ..
    } = p;
    let mut out = String::new();
    let (severity, sev) = match d.severity {
        Severity::Error => ("error", p.error),
        Severity::Warning => ("warning", p.warning),
    };
    let _ = writeln!(
        out,
        "{sev}{severity}[{}]{reset}{bold}: {}{reset}",
        d.code, d.message
    );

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
        let _ = writeln!(out, "{pad}{accent}-->{reset} {}:{line}:{col}", file.name);
        let _ = writeln!(out, "{pad} {accent}|{reset}");
        for label in labels {
            let (line, col) = file.line_col(label.span.lo);
            let text = file.line_text(line);
            let _ = writeln!(out, "{accent}{line:>width$} |{reset} {text}");
            let (end_line, end_col) = file.line_col(label.span.hi);
            let len = if end_line == line {
                end_col.saturating_sub(col).max(1)
            } else {
                text.chars().count().saturating_sub(col - 1).max(1)
            };
            let (marker, style) = if label.primary {
                ("^", sev)
            } else {
                ("-", *accent)
            };
            let marker = marker.repeat(len);
            let message = if label.message.is_empty() {
                String::new()
            } else {
                format!(" {}", label.message)
            };
            let _ = writeln!(
                out,
                "{pad} {accent}|{reset} {}{style}{marker}{message}{reset}",
                " ".repeat(col - 1)
            );
        }
    }
    for note in &d.notes {
        let _ = writeln!(out, "{pad} {accent}={reset} {bold}note{reset}: {note}");
    }
    for hint in &d.hints {
        let _ = writeln!(out, "{pad} {accent}={reset} {bold}hint{reset}: {hint}");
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

    /// The use-after-move example from `renders_primary_and_secondary_labels`,
    /// with a note added.
    fn moved_value() -> (Diagnostic, SourceFile) {
        let src = "fn main() {\n    let c = 1\n    let d = c\n    println(c)\n}\n";
        let file = SourceFile::new("main.fe", src);
        let moved = src.find("= c").unwrap() as u32 + 2;
        let used = src.find("println(c)").unwrap() as u32 + 8;
        let d = Diagnostic::error("E0301", "use of moved value `c`")
            .primary(Span::new(used, used + 1), "used after move")
            .secondary(Span::new(moved, moved + 1), "value moved here")
            .note("`c` has a type that is moved, not copied")
            .hint("use `c.clone()` if you need two copies");
        (d, file)
    }

    fn unreachable_arm() -> (Diagnostic, SourceFile) {
        let src = "fn f(n: int) {\n    match n {\n        _ => {}\n        1 => {}\n    }\n}\n";
        let file = SourceFile::new("main.fe", src);
        let one = src.find("1 =>").unwrap() as u32;
        let d = Diagnostic::warning("W0402", "unreachable pattern")
            .primary(Span::new(one, one + 1), "this arm can never run")
            .note("the arms above it already match every value it matches");
        (d, file)
    }

    /// Removes ANSI SGR escapes (`ESC [ ... m`).
    fn strip_escapes(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                assert_eq!(chars.next(), Some('['));
                for c in chars.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn renders_error_in_color() {
        let (d, file) = moved_value();
        let expected = "\
\x1b[1;31merror[E0301]\x1b[0m\x1b[1m: use of moved value `c`\x1b[0m
 \x1b[1;34m-->\x1b[0m main.fe:4:13
  \x1b[1;34m|\x1b[0m
\x1b[1;34m3 |\x1b[0m     let d = c
  \x1b[1;34m|\x1b[0m             \x1b[1;34m- value moved here\x1b[0m
\x1b[1;34m4 |\x1b[0m     println(c)
  \x1b[1;34m|\x1b[0m             \x1b[1;31m^ used after move\x1b[0m
  \x1b[1;34m=\x1b[0m \x1b[1mnote\x1b[0m: `c` has a type that is moved, not copied
  \x1b[1;34m=\x1b[0m \x1b[1mhint\x1b[0m: use `c.clone()` if you need two copies
";
        assert_eq!(render_color(&d, &file), expected);
    }

    #[test]
    fn renders_warning_in_color() {
        let (d, file) = unreachable_arm();
        let expected = "\
\x1b[1;33mwarning[W0402]\x1b[0m\x1b[1m: unreachable pattern\x1b[0m
 \x1b[1;34m-->\x1b[0m main.fe:4:9
  \x1b[1;34m|\x1b[0m
\x1b[1;34m4 |\x1b[0m         1 => {}
  \x1b[1;34m|\x1b[0m         \x1b[1;33m^ this arm can never run\x1b[0m
  \x1b[1;34m=\x1b[0m \x1b[1mnote\x1b[0m: the arms above it already match every value it matches
";
        assert_eq!(render_color(&d, &file), expected);
    }

    #[test]
    fn color_without_escapes_is_plain() {
        let empty = SourceFile::new("main.fe", "");
        let no_labels =
            Diagnostic::error("E0211", "no `main` function").note("every program needs one");
        let src = "fn f() {\n    1 +\n        2\n}\n";
        let multi_line = SourceFile::new("multi.fe", src);
        let lo = src.find('1').unwrap() as u32;
        let hi = src.find('2').unwrap() as u32 + 1;
        let spanning = Diagnostic::error("E0202", "mismatched types")
            .primary(Span::new(lo, hi), "expected `()`, found `int`");
        let cases = [
            moved_value(),
            unreachable_arm(),
            (no_labels, empty),
            (spanning, multi_line),
        ];
        for (d, file) in &cases {
            let colored = render_color(d, file);
            assert!(colored.contains('\x1b'));
            assert_eq!(strip_escapes(&colored), render(d, file));
        }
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
