//! Turns source text into tokens.
//!
//! Newline rules (spec §2.2): a line break produces a `Newline` token unless
//! the previous token continues the line (binary operator, `,`, `(`, `[`, `{`,
//! ...) or the next line starts with `.` (method chains). Runs of blank lines
//! and comment-only lines produce at most one `Newline`.

use ferro_diag::{Diagnostic, Diagnostics, Span};

use crate::Interner;
use crate::token::{Token, TokenKind};

pub fn lex(src: &str, interner: &mut Interner, diags: &mut Diagnostics) -> Vec<Token> {
    lex_into(vec![], src, 0, interner, diags)
}

/// `lex` for a file whose first byte has the position `base` (see
/// `SourceMap`), where the result takes the place of `tokens`: a caller that
/// reads the same amount of text again saves the memory.
pub fn lex_into(
    mut tokens: Vec<Token>,
    src: &str,
    base: u32,
    interner: &mut Interner,
    diags: &mut Diagnostics,
) -> Vec<Token> {
    tokens.clear();
    let mut lexer = Lexer {
        src,
        base,
        bytes: src.as_bytes(),
        pos: 0,
        tokens,
        interner,
        diags,
    };
    lexer.run();
    lexer.tokens
}

struct Lexer<'a> {
    src: &'a str,
    /// Added to every offset in `src` to make a position.
    base: u32,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    interner: &'a mut Interner,
    diags: &'a mut Diagnostics,
}

impl Lexer<'_> {
    fn run(&mut self) {
        while let Some(c) = self.peek_char() {
            let start = self.pos;
            match c {
                ' ' | '\t' | '\r' => self.pos += 1,
                '\n' => {
                    self.pos += 1;
                    self.newline(start);
                }
                '/' if self.byte_at(self.pos + 1) == Some(b'/') => self.skip_comment(),
                'a'..='z' | 'A'..='Z' | '_' => self.ident(),
                '0'..='9' => self.number(),
                '"' => self.string(),
                '\'' => self.char_lit(),
                _ => {
                    if let Some((kind, len)) = self.punct() {
                        self.pos += len;
                        self.push(kind, start);
                    } else {
                        self.pos += c.len_utf8();
                        self.error(
                            Diagnostic::error("E0001", format!("unexpected character `{c}`"))
                                .primary(self.span_from(start), ""),
                        );
                    }
                }
            }
        }
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: self.span(self.src.len(), self.src.len()),
        });
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn byte_at(&self, i: usize) -> Option<u8> {
        self.bytes.get(i).copied()
    }

    fn span_from(&self, start: usize) -> Span {
        self.span(start, self.pos)
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span::new(self.base + start as u32, self.base + end as u32)
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        let span = self.span_from(start);
        self.tokens.push(Token { kind, span });
    }

    fn error(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    fn newline(&mut self, start: usize) {
        let Some(last) = self.tokens.last() else {
            return;
        };
        if last.kind == TokenKind::Newline || last.kind.continues_line() {
            return;
        }
        if self.next_line_starts_with_dot() {
            return;
        }
        self.tokens.push(Token {
            kind: TokenKind::Newline,
            span: self.span(start, start + 1),
        });
    }

    /// Looks past whitespace, blank lines and comments for a leading `.` (but not `..`).
    fn next_line_starts_with_dot(&self) -> bool {
        let mut i = self.pos;
        loop {
            match self.byte_at(i) {
                Some(b' ' | b'\t' | b'\r' | b'\n') => i += 1,
                Some(b'/') if self.byte_at(i + 1) == Some(b'/') => {
                    while !matches!(self.byte_at(i), None | Some(b'\n')) {
                        i += 1;
                    }
                }
                Some(b'.') => return self.byte_at(i + 1) != Some(b'.'),
                _ => return false,
            }
        }
    }

    fn skip_comment(&mut self) {
        while !matches!(self.byte_at(self.pos), None | Some(b'\n')) {
            self.pos += 1;
        }
    }

    fn ident(&mut self) {
        let start = self.pos;
        while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            self.pos += 1;
        }
        let text = &self.src[start..self.pos];
        let kind = TokenKind::keyword(text)
            .unwrap_or_else(|| TokenKind::Ident(self.interner.intern(text)));
        self.push(kind, start);
    }

    fn number(&mut self) {
        let start = self.pos;
        let radix = match (self.byte_at(self.pos), self.byte_at(self.pos + 1)) {
            (Some(b'0'), Some(b'x')) => 16,
            (Some(b'0'), Some(b'b')) => 2,
            (Some(b'0'), Some(b'o')) => 8,
            _ => 10,
        };
        if radix != 10 {
            self.pos += 2;
        }
        let digits_start = self.pos;
        while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            // Stop before an exponent sign is handled below for floats.
            self.pos += 1;
        }
        // After a `.`, a number is a tuple index: `t.0.1` is `t . 0 . 1`.
        let tuple_index = self.tokens.last().is_some_and(|t| t.kind == TokenKind::Dot);
        let mut is_float = false;
        if radix == 10
            && !tuple_index
            && self.byte_at(self.pos) == Some(b'.')
            && matches!(self.byte_at(self.pos + 1), Some(b) if b.is_ascii_digit())
        {
            is_float = true;
            self.pos += 1;
            while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_alphanumeric() || b == b'_')
            {
                self.pos += 1;
            }
        }
        if radix == 10
            && matches!(self.byte_at(self.pos.wrapping_sub(1)), Some(b'e' | b'E'))
            && matches!(self.byte_at(self.pos), Some(b'+' | b'-'))
        {
            is_float = true;
            self.pos += 1;
            while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_digit() || b == b'_') {
                self.pos += 1;
            }
        }
        let text: String = self.src[digits_start..self.pos]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        let is_exp_float = radix == 10 && !tuple_index && text.contains(['e', 'E']);
        if is_float || is_exp_float {
            match text.parse::<f64>() {
                Ok(v) => self.push(TokenKind::Float(v), start),
                Err(_) => self.bad_number(start),
            }
        } else {
            match u64::from_str_radix(&text, radix) {
                Ok(v) => self.push(TokenKind::Int(v), start),
                Err(e) if *e.kind() == std::num::IntErrorKind::PosOverflow => {
                    self.error(
                        Diagnostic::error("E0003", "integer literal is too large")
                            .primary(self.span_from(start), "does not fit in 64 bits"),
                    );
                    self.push(TokenKind::Int(0), start);
                }
                Err(_) => self.bad_number(start),
            }
        }
    }

    fn bad_number(&mut self, start: usize) {
        self.error(
            Diagnostic::error("E0006", "invalid number literal").primary(self.span_from(start), ""),
        );
        self.push(TokenKind::Int(0), start);
    }

    /// Reads one (possibly escaped) character inside a string or char literal.
    /// Returns `None` at end of input.
    fn literal_char(&mut self) -> Option<char> {
        let c = self.peek_char()?;
        let start = self.pos;
        self.pos += c.len_utf8();
        if c != '\\' {
            return Some(c);
        }
        let e = self.peek_char()?;
        self.pos += e.len_utf8();
        let value = match e {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            '\\' => '\\',
            '"' => '"',
            '\'' => '\'',
            'u' => return Some(self.unicode_escape(start)),
            _ => {
                self.error(
                    Diagnostic::error("E0004", format!("unknown escape sequence `\\{e}`"))
                        .primary(self.span_from(start), ""),
                );
                e
            }
        };
        Some(value)
    }

    fn unicode_escape(&mut self, start: usize) -> char {
        let bad = |l: &mut Self| {
            l.error(
                Diagnostic::error("E0004", "invalid unicode escape")
                    .primary(l.span_from(start), "expected `\\u{XXXX}`"),
            );
            '\u{FFFD}'
        };
        if self.byte_at(self.pos) != Some(b'{') {
            return bad(self);
        }
        self.pos += 1;
        let hex_start = self.pos;
        while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_hexdigit()) {
            self.pos += 1;
        }
        let hex = &self.src[hex_start..self.pos];
        if self.byte_at(self.pos) != Some(b'}') {
            return bad(self);
        }
        self.pos += 1;
        match u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
            Some(c) => c,
            None => bad(self),
        }
    }

    fn string(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening quote
        let mut value = String::new();
        loop {
            if self.byte_at(self.pos) == Some(b'"') {
                self.pos += 1;
                break;
            }
            match self.literal_char() {
                Some(c) => value.push(c),
                None => {
                    self.error(
                        Diagnostic::error("E0002", "unterminated string literal")
                            .primary(self.span(start, start + 1), "string starts here"),
                    );
                    break;
                }
            }
        }
        self.push(TokenKind::Str(value), start);
    }

    fn char_lit(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening quote
        let c = if self.byte_at(self.pos) == Some(b'\'') {
            None
        } else {
            self.literal_char()
        };
        if c.is_none() || self.byte_at(self.pos) != Some(b'\'') {
            while !matches!(self.byte_at(self.pos), None | Some(b'\'' | b'\n')) {
                self.pos += 1;
            }
            if self.byte_at(self.pos) == Some(b'\'') {
                self.pos += 1;
            }
            self.error(
                Diagnostic::error("E0005", "char literal must contain exactly one character")
                    .primary(self.span_from(start), ""),
            );
            self.push(TokenKind::Char('\u{FFFD}'), start);
            return;
        }
        self.pos += 1; // closing quote
        self.push(TokenKind::Char(c.unwrap()), start);
    }

    fn punct(&self) -> Option<(TokenKind, usize)> {
        use TokenKind::*;
        let b = |i: usize| self.byte_at(self.pos + i).unwrap_or(0);
        let three = [b(0), b(1), b(2)];
        if &three == b"..=" {
            return Some((DotDotEq, 3));
        }
        let two = match [b(0), b(1)] {
            [b'.', b'.'] => Some(DotDot),
            [b'-', b'>'] => Some(Arrow),
            [b'=', b'>'] => Some(FatArrow),
            [b'=', b'='] => Some(EqEq),
            [b'!', b'='] => Some(Ne),
            [b'<', b'='] => Some(Le),
            [b'>', b'='] => Some(Ge),
            [b'&', b'&'] => Some(AndAnd),
            [b'|', b'|'] => Some(OrOr),
            [b'<', b'<'] => Some(Shl),
            [b'>', b'>'] => Some(Shr),
            [b'+', b'='] => Some(PlusEq),
            [b'-', b'='] => Some(MinusEq),
            [b'*', b'='] => Some(StarEq),
            [b'/', b'='] => Some(SlashEq),
            [b'%', b'='] => Some(PercentEq),
            _ => None,
        };
        if let Some(k) = two {
            return Some((k, 2));
        }
        let one = match b(0) {
            b'(' => LParen,
            b')' => RParen,
            b'{' => LBrace,
            b'}' => RBrace,
            b'[' => LBracket,
            b']' => RBracket,
            b',' => Comma,
            b':' => Colon,
            b';' => Semi,
            b'.' => Dot,
            b'?' => Question,
            b'+' => Plus,
            b'-' => Minus,
            b'*' => Star,
            b'/' => Slash,
            b'%' => Percent,
            b'=' => Eq,
            b'<' => Lt,
            b'>' => Gt,
            b'!' => Not,
            b'&' => Amp,
            b'|' => Pipe,
            b'^' => Caret,
            _ => return None,
        };
        Some((one, 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    fn kinds(src: &str) -> (Vec<TokenKind>, Vec<&'static str>) {
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let toks = lex(src, &mut interner, &mut diags);
        let codes = diags.iter().map(|d| d.code).collect();
        (toks.into_iter().map(|t| t.kind).collect(), codes)
    }

    fn ok(src: &str) -> Vec<TokenKind> {
        let (k, codes) = kinds(src);
        assert!(codes.is_empty(), "unexpected errors {codes:?}");
        k
    }

    #[test]
    fn keywords_idents_and_punct() {
        assert_eq!(
            ok("fn main() -> int { x += 1 }"),
            vec![
                Fn,
                ident(0),
                LParen,
                RParen,
                Arrow,
                ident(1),
                LBrace,
                ident(2),
                PlusEq,
                Int(1),
                RBrace,
                Eof
            ]
        );
        assert_eq!(
            ok("a..=b == c != d"),
            vec![
                ident(0),
                DotDotEq,
                ident(1),
                EqEq,
                ident(2),
                Ne,
                ident(3),
                Eof
            ]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(
            ok("1_000 0xff 0b101 0o17"),
            vec![Int(1000), Int(255), Int(5), Int(15), Eof]
        );
        assert_eq!(
            ok("1.5 2e3 1e-2"),
            vec![Float(1.5), Float(2000.0), Float(0.01), Eof]
        );
        assert_eq!(ok("0..10"), vec![Int(0), DotDot, Int(10), Eof]);
        // Tuple indexes: no fraction after a `.`.
        assert_eq!(ok("t.0.1"), vec![ident(0), Dot, Int(0), Dot, Int(1), Eof]);
        assert_eq!(ok("1.5.0"), vec![Float(1.5), Dot, Int(0), Eof]);
        assert_eq!(kinds("99999999999999999999").1, vec!["E0003"]);
    }

    #[test]
    fn strings_and_chars() {
        assert_eq!(ok(r#""a\n\"b\u{e9}""#), vec![Str("a\n\"bé".into()), Eof]);
        assert_eq!(ok(r"'x' '\n'"), vec![Char('x'), Char('\n'), Eof]);
        assert_eq!(kinds("\"abc").1, vec!["E0002"]);
        assert_eq!(kinds(r#""\q""#).1, vec!["E0004"]);
        assert_eq!(kinds("'ab'").1, vec!["E0005"]);
        assert_eq!(kinds("$").1, vec!["E0001"]);
    }

    #[test]
    fn newline_rules() {
        // A newline after a complete expression ends the statement.
        assert_eq!(ok("a\nb"), vec![ident(0), Newline, ident(1), Eof]);
        // Blank lines and comments collapse to one Newline.
        assert_eq!(
            ok("a\n\n// hi\n\nb"),
            vec![ident(0), Newline, ident(1), Eof]
        );
        // Trailing binary operator or comma continues the line.
        assert_eq!(ok("a +\nb"), vec![ident(0), Plus, ident(1), Eof]);
        assert_eq!(ok("f(a,\nb)").iter().filter(|k| **k == Newline).count(), 0);
        // Next line starting with `.` continues (method chains), `..` does not.
        assert_eq!(ok("a\n  .b"), vec![ident(0), Dot, ident(1), Eof]);
        assert_eq!(ok("a\n..b"), vec![ident(0), Newline, DotDot, ident(1), Eof]);
        // No leading Newline at the start of a file.
        assert_eq!(ok("\n\na"), vec![ident(0), Eof]);
    }

    /// The identifier token of the `n`-th name the source interns.
    fn ident(n: u32) -> TokenKind {
        Ident(crate::Symbol(crate::Symbol::PREDEFINED + n))
    }
}
