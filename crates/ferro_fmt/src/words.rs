//! The tokens of a file with what stands between them.
//!
//! The lexer drops comments, because the compiler has no use for them. They
//! are found again here: between two tokens there is nothing but spaces,
//! line breaks and comments.

use ferro_syntax::token::{Token, TokenKind};

/// What the formatter wants to know about the kind of a token. This is much
/// smaller than a `TokenKind`, and a `Word` with it can outlive the tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[rustfmt::skip]
pub enum Kind {
    Ident, Int, Float,
    LParen, RParen, LBracket, RBracket, LBrace, RBrace,
    Comma, Colon, Semi, Question, Dot,
    /// `..` or `..=`
    Dots,
    Eq, FatArrow, Amp, AndAnd,
    Fn, Impl, Type, If, Else, While, For, Match, Loop,
    /// Another literal or a keyword that is a value.
    Value,
    /// Another operator that can have only a right side.
    Sign,
    Not,
    Other,
    Eof,
}

impl Kind {
    fn of(token: &TokenKind) -> Kind {
        use TokenKind as T;
        match token {
            T::Ident(_) => Kind::Ident,
            T::Int(_) => Kind::Int,
            T::Float(_) => Kind::Float,
            T::LParen => Kind::LParen,
            T::RParen => Kind::RParen,
            T::LBracket => Kind::LBracket,
            T::RBracket => Kind::RBracket,
            T::LBrace => Kind::LBrace,
            T::RBrace => Kind::RBrace,
            T::Comma => Kind::Comma,
            T::Colon => Kind::Colon,
            T::Semi => Kind::Semi,
            T::Question => Kind::Question,
            T::Dot => Kind::Dot,
            T::DotDot | T::DotDotEq => Kind::Dots,
            T::Eq => Kind::Eq,
            T::FatArrow => Kind::FatArrow,
            T::Amp => Kind::Amp,
            T::AndAnd => Kind::AndAnd,
            T::Fn => Kind::Fn,
            T::Impl => Kind::Impl,
            T::Type => Kind::Type,
            T::If => Kind::If,
            T::Else => Kind::Else,
            T::While => Kind::While,
            T::For => Kind::For,
            T::Match => Kind::Match,
            T::Loop => Kind::Loop,
            T::Char(_)
            | T::Str(_)
            | T::True
            | T::False
            | T::SelfValue
            | T::SelfType
            | T::Continue => Kind::Value,
            T::Minus | T::Star => Kind::Sign,
            T::Not => Kind::Not,
            T::Eof => Kind::Eof,
            _ => Kind::Other,
        }
    }

    pub fn is_opener(self) -> bool {
        matches!(self, Kind::LParen | Kind::LBracket | Kind::LBrace)
    }

    pub fn is_closer(self) -> bool {
        matches!(self, Kind::RParen | Kind::RBracket | Kind::RBrace)
    }
}

/// A token, and the gap before it. There is one for each token of a file,
/// so it is kept small.
#[derive(Clone, Copy)]
pub struct Word {
    pub lo: u32,
    pub hi: u32,
    /// The first of the comments in the gap, as an index into
    /// `Words::comments`, or `NO_COMMENT`.
    pub first_comment: u32,
    pub kind: Kind,
    /// The line breaks between the last comment, or else the token before,
    /// and this token: 0, 1, or 2 for a blank line.
    pub breaks: u8,
    flags: u8,
}

pub const NO_COMMENT: u32 = u32::MAX;

const STARTS: u8 = 1;
const PREFIX: u8 = 2;
const ENDS_OPERAND: u8 = 4;

impl Word {
    /// The comma after `last` that the file doesn't have.
    pub fn comma_after(last: Word) -> Word {
        Word {
            lo: last.hi,
            hi: last.hi,
            first_comment: NO_COMMENT,
            kind: Kind::Comma,
            breaks: 0,
            flags: 0,
        }
    }

    /// Whether a `Newline` token stands here: the token starts a statement,
    /// an item, or something else that a line break ends.
    pub fn starts(&self) -> bool {
        self.flags & STARTS != 0
    }

    /// For `-`, `*`, `&`, `&&` and `!`: whether it has only a right side.
    pub fn prefix(&self) -> bool {
        self.flags & PREFIX != 0
    }

    /// Whether an operand can end with this token, so that an operator
    /// after it has two sides, and a `(` after it is a call.
    pub fn ends_operand(&self) -> bool {
        self.flags & ENDS_OPERAND != 0
    }

    /// Whether it is the first token of a line.
    pub fn on_new_line(&self) -> bool {
        // A comment goes up to the end of its line.
        self.breaks > 0 || self.first_comment != NO_COMMENT
    }
}

#[derive(Clone, Copy)]
pub struct Comment {
    pub lo: u32,
    pub hi: u32,
    /// The line breaks before it, as in `Word`. 0: it stands after code.
    pub breaks: u8,
    /// It is the last one in its gap.
    last: bool,
}

#[derive(Clone)]
pub struct Words<'a> {
    pub src: &'a str,
    /// Without the `Newline` tokens. The last one is `Eof`.
    pub list: Vec<Word>,
    pub comments: Vec<Comment>,
}

impl<'a> Words<'a> {
    pub fn new(src: &'a str, tokens: &[Token]) -> Words<'a> {
        let mut words = Words {
            src,
            list: Vec::with_capacity(tokens.len()),
            comments: vec![],
        };
        let mut end = 0;
        let mut flags = 0;
        for token in tokens {
            if token.kind == TokenKind::Newline {
                flags = STARTS;
                continue;
            }
            let comments = words.comments.len();
            let breaks = words.gap(end, token.span.lo as usize);
            let mut first_comment = NO_COMMENT;
            if words.comments.len() > comments {
                first_comment = comments as u32;
                words.comments.last_mut().unwrap().last = true;
            }
            let mut word = Word {
                lo: token.span.lo,
                hi: token.span.hi,
                first_comment,
                kind: Kind::of(&token.kind),
                breaks,
                flags,
            };
            word.flags |= words.role(&word);
            words.list.push(word);
            end = token.span.hi as usize;
            flags = 0;
        }
        words
    }

    /// Collects the comments between two tokens, and returns the number of
    /// line breaks after them.
    fn gap(&mut self, lo: usize, hi: usize) -> u8 {
        let bytes = self.src.as_bytes();
        let mut breaks = 0;
        let mut i = lo;
        while i < hi {
            if bytes[i] == b'\n' {
                breaks = 2.min(breaks + 1);
            } else if bytes[i] == b'/' {
                let len = bytes[i..hi].iter().position(|b| *b == b'\n');
                let end = len.map_or(hi, |len| i + len);
                let text = self.src[i..end].trim_end_matches([' ', '\t', '\r']);
                self.comments.push(Comment {
                    lo: i as u32,
                    hi: (i + text.len()) as u32,
                    breaks,
                    last: false,
                });
                breaks = 0;
                i = end;
                continue;
            }
            i += 1;
        }
        breaks
    }

    /// `PREFIX` or `ENDS_OPERAND` for the word after the ones in `list`.
    /// The parser decides in the same way: what may stand here depends only
    /// on whether an operand has just ended.
    fn role(&self, word: &Word) -> u8 {
        let before = self.list.last().filter(|_| !word.starts());
        let after_operand = before.is_some_and(|w| w.ends_operand());
        match word.kind {
            // `-> !`: the type of a function that never returns.
            Kind::Not if before.is_some_and(|w| self.text(w) == "->") => ENDS_OPERAND,
            Kind::Not => PREFIX,
            Kind::Sign | Kind::Amp | Kind::AndAnd if !after_operand => PREFIX,
            // The `mut` of `&mut x`, which isn't a keyword.
            Kind::Ident
                if before
                    .is_some_and(|w| w.prefix() && matches!(w.kind, Kind::Amp | Kind::AndAnd))
                    && self.text(word) == "mut" =>
            {
                0
            }
            Kind::Ident | Kind::Int | Kind::Float | Kind::Value | Kind::Question => ENDS_OPERAND,
            kind if kind.is_closer() => ENDS_OPERAND,
            _ => 0,
        }
    }

    pub fn text(&self, word: &Word) -> &'a str {
        match word.kind {
            // It may be one that the source doesn't have.
            Kind::Comma => ",",
            _ => &self.src[word.lo as usize..word.hi as usize],
        }
    }

    pub fn comment(&self, comment: Comment) -> &'a str {
        &self.src[comment.lo as usize..comment.hi as usize]
    }

    /// The comments in the gap before `word`.
    pub fn comments_before(&self, word: &Word) -> &[Comment] {
        if word.first_comment == NO_COMMENT {
            return &[];
        }
        let from = &self.comments[word.first_comment as usize..];
        let last = from.iter().position(|c| c.last);
        &from[..last.map_or(from.len(), |last| last + 1)]
    }

    /// Whether the `(` or `[` at `open` starts a list, where a comma after a
    /// single item means nothing: the arguments of a call and the like,
    /// `vec[..]`, or type parameters. In `(a,)` and `f[int,]` it does mean
    /// something.
    pub fn starts_list(&self, open: usize) -> bool {
        let word = &self.list[open];
        let Some(before) = open.checked_sub(1).map(|i| &self.list[i]) else {
            return false;
        };
        match word.kind {
            Kind::LParen => !word.starts() && (before.ends_operand() || before.kind == Kind::Fn),
            Kind::LBracket => match open.checked_sub(2).map(|i| self.list[i].kind) {
                _ if before.kind == Kind::Impl => true,
                // `fn f[T]`, `type S[T]`
                Some(Kind::Fn | Kind::Type) => true,
                // `x.vec[0]` is an index.
                Some(Kind::Dot) => false,
                _ => self.text(before) == "vec",
            },
            _ => false,
        }
    }
}
