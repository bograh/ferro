use std::fmt::Write;

use crate::{Diagnostic, Label, Severity, SourceMap};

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
///
/// The file of the primary label comes first, and the labels in each other
/// file after a `::: other.fe:4:6`.
pub fn render(d: &Diagnostic, sources: &SourceMap) -> String {
    render_with(d, sources, &PLAIN)
}

/// Render a diagnostic like [`render`], with ANSI colour escapes for a
/// terminal. Stripping the escapes gives exactly the output of `render`.
pub fn render_color(d: &Diagnostic, sources: &SourceMap) -> String {
    render_with(d, sources, &COLOR)
}

fn render_with(d: &Diagnostic, sources: &SourceMap, p: &Palette) -> String {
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

    let main = d.labels.iter().find(|l| l.primary).or(d.labels.first());
    let main_file = main.map(|l| sources.file_at(l.span.lo).id());
    let mut labels: Vec<&Label> = d.labels.iter().collect();
    labels.sort_by_key(|l| {
        let other_file = Some(sources.file_at(l.span.lo).id()) != main_file;
        (other_file, l.span.lo, !l.primary)
    });
    let line_of = |l: &Label| sources.file_at(l.span.lo).line_col(l.span.lo).0;
    let max_line = labels.iter().map(|l| line_of(l)).max().unwrap_or(1);
    let width = max_line.to_string().len();
    let pad = " ".repeat(width);

    if let Some(main) = main {
        let at = sources.location(main.span.lo);
        let _ = writeln!(out, "{pad}{accent}-->{reset} {at}");
        let _ = writeln!(out, "{pad} {accent}|{reset}");
    }
    let mut last_file = main_file;
    for label in labels {
        let file = sources.file_at(label.span.lo);
        if last_file != Some(file.id()) {
            last_file = Some(file.id());
            let at = file.location(label.span.lo);
            let _ = writeln!(out, "{pad} {accent}|{reset}");
            let _ = writeln!(out, "{pad}{accent}:::{reset} {at}");
            let _ = writeln!(out, "{pad} {accent}|{reset}");
        }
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
    use crate::{SourceFile, Span};

    #[test]
    fn renders_primary_and_secondary_labels() {
        let src = "fn main() {\n    let c = 1\n    let d = c\n    println(c)\n}\n";
        let file: SourceMap = SourceFile::new("main.fe", src).into();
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
    fn moved_value() -> (Diagnostic, SourceMap) {
        let src = "fn main() {\n    let c = 1\n    let d = c\n    println(c)\n}\n";
        let file: SourceMap = SourceFile::new("main.fe", src).into();
        let moved = src.find("= c").unwrap() as u32 + 2;
        let used = src.find("println(c)").unwrap() as u32 + 8;
        let d = Diagnostic::error("E0301", "use of moved value `c`")
            .primary(Span::new(used, used + 1), "used after move")
            .secondary(Span::new(moved, moved + 1), "value moved here")
            .note("`c` has a type that is moved, not copied")
            .hint("use `c.clone()` if you need two copies");
        (d, file)
    }

    fn unreachable_arm() -> (Diagnostic, SourceMap) {
        let src = "fn f(n: int) {\n    match n {\n        _ => {}\n        1 => {}\n    }\n}\n";
        let file: SourceMap = SourceFile::new("main.fe", src).into();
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
        let empty: SourceMap = SourceFile::new("main.fe", "").into();
        let no_labels =
            Diagnostic::error("E0211", "no `main` function").note("every program needs one");
        let src = "fn f() {\n    1 +\n        2\n}\n";
        let multi_line: SourceMap = SourceFile::new("multi.fe", src).into();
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

    /// `A` in b.fe, declared for the second time on line 10, and before that
    /// in a.fe, with a mention in each file that comes later.
    fn labels_in_other_files() -> (Diagnostic, SourceMap) {
        let mut sources = SourceMap::new();
        let mut spans = vec![];
        for (name, before) in [("a.fe", "\n"), ("b.fe", &"\n".repeat(9)), ("c.fe", "")] {
            let file = SourceFile::new(name, format!("{before}type A enum {{ X }}\n"));
            let id = sources.add(file).unwrap();
            let lo = sources.file(id).start() + before.len() as u32 + 5;
            spans.push(Span::new(lo, lo + 1));
        }
        let d = Diagnostic::error("E0212", "the type `A` is defined multiple times")
            .primary(spans[1], "redefined here")
            .secondary(spans[2], "")
            .secondary(spans[0], "first defined here")
            .hint("rename one");
        (d, sources)
    }

    #[test]
    fn renders_labels_in_other_files() {
        let (d, sources) = labels_in_other_files();
        let expected = "\
error[E0212]: the type `A` is defined multiple times
  --> b.fe:10:6
   |
10 | type A enum { X }
   |      ^ redefined here
   |
  ::: a.fe:2:6
   |
 2 | type A enum { X }
   |      - first defined here
   |
  ::: c.fe:1:6
   |
 1 | type A enum { X }
   |      -
   = hint: rename one
";
        assert_eq!(render(&d, &sources), expected);
        let colored = render_color(&d, &sources);
        assert!(colored.contains("\n  \x1b[1;34m:::\x1b[0m a.fe:2:6\n"));
        assert_eq!(strip_escapes(&colored), expected);
    }

    #[test]
    fn renders_without_labels() {
        let file: SourceMap = SourceFile::new("main.fe", "").into();
        let d = Diagnostic::error("E0211", "no `main` function").note("every program needs one");
        assert_eq!(
            render(&d, &file),
            "error[E0211]: no `main` function\n  = note: every program needs one\n"
        );
    }
}
