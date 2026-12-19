use ferro_diag::Span;

use crate::Symbol;

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Ident(Symbol),
    Int(u64),
    Float(f64),
    Char(char),
    Str(String),

    // Keywords
    Fn,
    Let,
    Var,
    Type,
    Struct,
    Enum,
    Impl,
    Match,
    If,
    Else,
    For,
    In,
    While,
    Loop,
    Break,
    Continue,
    Return,
    True,
    False,
    SelfValue,
    SelfType,

    // Punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    Semi,
    Dot,
    DotDot,
    DotDotEq,
    Arrow,
    FatArrow,
    Question,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    Not,
    Amp,
    Pipe,
    Caret,
    Shl,
    Shr,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,

    /// A statement-ending line break (see the newline rules in the lexer).
    Newline,
    Eof,
}

impl TokenKind {
    pub fn keyword(s: &str) -> Option<TokenKind> {
        use TokenKind::*;
        Some(match s {
            "fn" => Fn,
            "let" => Let,
            "var" => Var,
            "type" => Type,
            "struct" => Struct,
            "enum" => Enum,
            "impl" => Impl,
            "match" => Match,
            "if" => If,
            "else" => Else,
            "for" => For,
            "in" => In,
            "while" => While,
            "loop" => Loop,
            "break" => Break,
            "continue" => Continue,
            "return" => Return,
            "true" => True,
            "false" => False,
            "self" => SelfValue,
            "Self" => SelfType,
            _ => return None,
        })
    }

    /// True if a line break directly after this token does NOT end the statement.
    pub fn continues_line(&self) -> bool {
        use TokenKind::*;
        matches!(
            self,
            Plus | Minus
                | Star
                | Slash
                | Percent
                | Eq
                | EqEq
                | Ne
                | Lt
                | Le
                | Gt
                | Ge
                | AndAnd
                | OrOr
                | Amp
                | Pipe
                | Caret
                | Shl
                | Shr
                | PlusEq
                | MinusEq
                | StarEq
                | SlashEq
                | PercentEq
                | Arrow
                | FatArrow
                | Colon
                | Dot
                | Comma
                | LParen
                | LBracket
                | LBrace
        )
    }

    /// Short human-readable description for error messages.
    pub fn describe(&self) -> String {
        use TokenKind::*;
        let s = match self {
            Ident(_) => return "identifier".into(),
            Int(_) => return "integer literal".into(),
            Float(_) => return "float literal".into(),
            Char(_) => return "char literal".into(),
            Str(_) => return "string literal".into(),
            Newline => return "newline".into(),
            Eof => return "end of file".into(),
            Fn => "fn",
            Let => "let",
            Var => "var",
            Type => "type",
            Struct => "struct",
            Enum => "enum",
            Impl => "impl",
            Match => "match",
            If => "if",
            Else => "else",
            For => "for",
            In => "in",
            While => "while",
            Loop => "loop",
            Break => "break",
            Continue => "continue",
            Return => "return",
            True => "true",
            False => "false",
            SelfValue => "self",
            SelfType => "Self",
            LParen => "(",
            RParen => ")",
            LBrace => "{",
            RBrace => "}",
            LBracket => "[",
            RBracket => "]",
            Comma => ",",
            Colon => ":",
            Semi => ";",
            Dot => ".",
            DotDot => "..",
            DotDotEq => "..=",
            Arrow => "->",
            FatArrow => "=>",
            Question => "?",
            Plus => "+",
            Minus => "-",
            Star => "*",
            Slash => "/",
            Percent => "%",
            Eq => "=",
            EqEq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            AndAnd => "&&",
            OrOr => "||",
            Not => "!",
            Amp => "&",
            Pipe => "|",
            Caret => "^",
            Shl => "<<",
            Shr => ">>",
            PlusEq => "+=",
            MinusEq => "-=",
            StarEq => "*=",
            SlashEq => "/=",
            PercentEq => "%=",
        };
        format!("`{s}`")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}
