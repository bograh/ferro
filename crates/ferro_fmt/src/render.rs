//! Writes the lines out: the spaces between tokens, and the comments after
//! code.

use crate::lines::Line;
use crate::words::{Kind, Words};

const INDENT: &str = "    ";

pub fn render(words: &Words, lines: &[Line]) -> String {
    let mut out = String::with_capacity(words.src.len() + words.src.len() / 8);
    // Neighbouring lines with a comment after the code, whose comments line
    // up. Each is written up to its comment.
    let mut group: Vec<(String, usize, &str)> = vec![];
    for (i, line) in lines.iter().enumerate() {
        let comment = line.comment.map(|c| words.comment(c));
        let has_code = line.first < line.end;
        let in_group = has_code && comment.is_some();
        // A line that opens a block doesn't belong with the ones inside.
        let joins = in_group
            && !line.blank
            && !words.list[line.first].kind.is_closer()
            && i > 0
            && !words.list[lines[i - 1].end.max(1) - 1].kind.is_opener();
        if !joins {
            flush(&mut group, &mut out);
        }
        if line.blank {
            out.push('\n');
        }
        let mut code = String::new();
        let to = if in_group { &mut code } else { &mut out };
        for _ in 0..line.indent {
            to.push_str(INDENT);
        }
        for i in line.first..line.end {
            if i > line.first && space_before(words, i) {
                to.push(' ');
            }
            to.push_str(words.text(&words.list[i]));
        }
        match comment {
            Some(text) if in_group => {
                // A string can have line breaks in it.
                let last = code.rsplit('\n').next().unwrap_or_default();
                let width = last.chars().count();
                group.push((code, width, text));
            }
            text => {
                out.push_str(text.unwrap_or_default());
                out.push('\n');
            }
        }
    }
    flush(&mut group, &mut out);
    out
}

fn flush(group: &mut Vec<(String, usize, &str)>, out: &mut String) {
    let widest = group.iter().map(|(_, width, _)| *width).max().unwrap_or(0);
    for (code, width, comment) in group.drain(..) {
        out.push_str(&code);
        for _ in width..widest + 2 {
            out.push(' ');
        }
        out.push_str(comment);
        out.push('\n');
    }
}

/// Whether a space stands between word `i` and the one before it on the
/// same line.
fn space_before(words: &Words, i: usize) -> bool {
    use Kind::*;
    let (prev, word) = (&words.list[i - 1], &words.list[i]);
    match (prev.kind, word.kind) {
        (LBrace, RBrace) => false,
        (LBrace, _) | (_, RBrace) => true,
        (LParen | LBracket, _) | (_, RParen | RBracket) => false,
        (_, Comma | Colon | Semi | Question) => false,
        (Comma | Colon | Semi, _) => true,
        (Int | Float, Dot) => would_be_fraction(words, i),
        (_, Dot | Dots) | (Dot | Dots, _) => false,
        // `& &x` isn't `&&x`, which is one token.
        (Amp, Amp | AndAnd) if prev.prefix() => true,
        // `x: ! = ..` isn't `x: != ..`.
        (Not, Eq) => true,
        _ if prev.prefix() => false,
        (_, LBracket) | (Fn, LParen) => false,
        (_, LParen) => !prev.ends_operand(),
        _ => true,
    }
}

/// Whether the number before the `.` at `dot` would swallow the index after
/// it: `1 .0` asks for a part of a tuple, and `1.0` is a number.
fn would_be_fraction(words: &Words, dot: usize) -> bool {
    let is_dot = |i: usize| words.list[i].kind == Kind::Dot;
    let number = words.text(&words.list[dot - 1]);
    let index = words.list.get(dot + 1);
    index.is_some_and(|w| w.kind == Kind::Int)
        // `t.0.1`
        && (dot < 2 || !is_dot(dot - 2))
        && !number.contains('.')
}
