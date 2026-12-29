//! Splits a file into lines, at the places where it has line breaks now,
//! and decides how far each is indented and where blank lines stand.

use crate::words::{Comment, Kind, Words};

/// The words `first..end` and a comment, one of which may be missing.
pub struct Line {
    pub first: usize,
    pub end: usize,
    pub comment: Option<Comment>,
    pub indent: u32,
    /// A blank line stands before it.
    pub blank: bool,
}

/// An open bracket, or the file itself.
struct Level {
    /// The indentation of a line that starts something new in it.
    inner: u32,
    /// The indentation of a line that goes on with what the one before it
    /// started.
    more: u32,
    /// The indentation of a line that starts with its closing bracket.
    close: u32,
    /// It holds declarations: the file, or the body of an `impl` or `trait`.
    items: bool,
    /// Where the last declaration starts, as an index into the lines.
    last_item: usize,
}

/// A word such as `if` or `fn` whose `{` hasn't come yet. The block is
/// indented like the line of this word, not like the line of its `{`:
///
/// ```text
/// if a &&
///     b {
///     body
/// }
/// ```
struct Header {
    /// The number of open brackets around it.
    depth: usize,
    indent: u32,
    kind: HeaderKind,
}

#[derive(Clone, Copy, PartialEq)]
enum HeaderKind {
    Fn,
    /// `impl` or `trait`
    Items,
    Other,
}

struct Splitter<'w, 'a> {
    words: &'w Words<'a>,
    lines: Vec<Line>,
    levels: Vec<Level>,
    headers: Vec<Header>,
    /// What a bracket opened here is indented relative to.
    base: u32,
    /// The line of a declaration that gets a blank line before it if it
    /// turns out to have a body.
    wants_blank: Option<usize>,
}

/// `struct_braces` is as in `commas::fix`. `None` if the brackets don't
/// match.
pub fn split(words: &Words, struct_braces: &[bool]) -> Option<Vec<Line>> {
    let mut s = Splitter {
        words,
        lines: Vec::with_capacity(words.list.len() / 4),
        levels: vec![Level {
            inner: 0,
            more: 1,
            close: 0,
            items: true,
            last_item: 0,
        }],
        headers: vec![],
        base: 0,
        wants_blank: None,
    };
    let mut braces = struct_braces.iter();
    for (i, word) in words.list.iter().enumerate() {
        s.gap(i)?;
        let kind = word.kind;
        if kind == Kind::Eof {
            break;
        }
        s.lines.last_mut()?.end = i + 1;
        s.header(i);
        if kind.is_opener() {
            let struct_brace = kind == Kind::LBrace && *braces.next()?;
            s.open(i, struct_brace);
        } else if kind.is_closer() {
            // Headers in it are of no use any more.
            s.truncate_headers();
            // `} else {`, and `b).map(fn(x) {` where `(` is on a line above.
            s.base = s.levels.pop()?.close;
        }
    }
    Some(s.lines)
}

impl Splitter<'_, '_> {
    /// Starts new lines for the comments before word `i` and for the word
    /// itself, if it is the first of its line.
    fn gap(&mut self, i: usize) -> Option<()> {
        let word = &self.words.list[i];
        let mut comments = self.words.comments_before(word);
        if i > 0 && word.breaks == 0 && comments.is_empty() {
            return Some(());
        }
        if let Some((first, rest)) = comments.split_first()
            && first.breaks == 0
            && i > 0
        {
            self.lines.last_mut()?.comment = Some(*first);
            comments = rest;
        }
        let eof = word.kind == Kind::Eof;
        let closer = word.kind.is_closer();
        let level = self.levels.last()?;
        let mut indent = level.inner;
        if !word.starts() && !closer && !eof && self.continues(i) {
            indent = level.more;
        }
        let after_opener = i == 0 || self.words.list[i - 1].kind.is_opener();

        let first_line = self.lines.len();
        let mut any_blank = false;
        for comment in comments {
            let blank = comment.breaks > 1 && !(after_opener && self.lines.len() == first_line);
            any_blank |= blank;
            self.lines.push(Line {
                first: i,
                end: i,
                comment: Some(*comment),
                indent,
                blank,
            });
        }
        if eof {
            return Some(());
        }
        let blank = word.breaks > 1 && !closer && !(after_opener && self.lines.len() == first_line);
        any_blank |= blank;
        if closer {
            indent = level.close;
        }
        self.base = indent;
        self.lines.push(Line {
            first: i,
            end: i,
            comment: None,
            indent,
            blank,
        });
        if level.items && !closer {
            self.item(i, first_line, any_blank);
        }
        Some(())
    }

    /// Whether word `i`, which no `Newline` token precedes, goes on with
    /// what the line before it started.
    fn continues(&self, i: usize) -> bool {
        // After a comma or an opening bracket it starts an item.
        i > 0
            && self.words.list[i - 1].kind != Kind::Comma
            && !self.words.list[i - 1].kind.is_opener()
    }

    /// Word `i` is the first of a line at a level that holds declarations.
    /// `line` is the first of the lines since the one before, with the
    /// comments above the declaration.
    fn item(&mut self, i: usize, line: usize, blank: bool) {
        if !self.words.list[i].starts() && self.continues(i) {
            return;
        }
        let this = self.lines.len() - 1;
        let Some(level) = self.levels.last_mut() else {
            return;
        };
        // Declarations of one line may stand together.
        let long = level.last_item + 1 < line;
        level.last_item = this;
        let after_body = i > 0 && self.words.list[i - 1].kind == Kind::RBrace;
        self.wants_blank = (after_body && long && !blank).then_some(line);
    }

    /// Keeps `headers` up to date with word `i`.
    fn header(&mut self, i: usize) {
        use Kind::*;
        let word = &self.words.list[i];
        if word.starts() || matches!(word.kind, Comma | Semi) {
            self.truncate_headers();
        }
        let depth = self.levels.len();
        let top = self.headers.last().filter(|h| h.depth == depth);
        let kind = match word.kind {
            // `impl Trait for fn(int)`
            Fn if top.is_some_and(|h| h.kind == HeaderKind::Items) => return,
            Fn => HeaderKind::Fn,
            Impl => HeaderKind::Items,
            Ident
                if (word.starts() || i == 0) && depth == 1 && self.words.text(word) == "trait" =>
            {
                HeaderKind::Items
            }
            // `impl Trait for Type`
            For if top.is_some_and(|h| h.kind == HeaderKind::Items) => return,
            // `else if`: the `else` is there already.
            If if i > 0 && self.words.list[i - 1].kind == Else => return,
            If | Else | While | For | Match | Loop | Type => HeaderKind::Other,
            // The `fn` was one in the type of a variable.
            Eq if top.is_some_and(|h| h.kind == HeaderKind::Fn) => {
                self.headers.pop();
                return;
            }
            // What follows belongs to the start of the closure or of the
            // match arm, also if this is on a later line.
            FatArrow => {
                self.base = match top {
                    Some(h) if h.kind == HeaderKind::Fn => h.indent,
                    _ => self.levels.last().map_or(0, |l| l.inner),
                };
                self.truncate_headers();
                return;
            }
            _ => return,
        };
        self.headers.push(Header {
            depth,
            indent: self.base,
            kind,
        });
    }

    /// Forgets the headers at the current level.
    fn truncate_headers(&mut self) {
        while let Some(header) = self.headers.last()
            && header.depth == self.levels.len()
        {
            self.headers.pop();
        }
    }

    fn open(&mut self, i: usize, struct_brace: bool) {
        let mut close = self.base;
        let mut items = false;
        if self.words.list[i].kind == Kind::LBrace && !struct_brace {
            let depth = self.levels.len();
            if let Some(header) = self.headers.pop_if(|h| h.depth == depth) {
                close = header.indent;
                items = header.kind == HeaderKind::Items;
            }
            if self.levels.last().is_some_and(|l| l.items)
                && let Some(line) = self.wants_blank.take()
            {
                self.lines[line].blank = true;
            }
        }
        // Lines in `f(a +` have one level more than its own in any case.
        let inline = self.words.list[i].kind != Kind::LBrace
            && !self.words.list.get(i + 1).is_some_and(|w| w.on_new_line());
        self.levels.push(Level {
            inner: close + 1,
            more: if inline { close + 1 } else { close + 2 },
            close,
            items,
            // For one on the line of the `{`.
            last_item: self.lines.len() - 1,
        });
    }
}
