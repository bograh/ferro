//! Compares a file before and after formatting: the same tokens and the
//! same comments between them, apart from commas and line breaks that mean
//! nothing. This shares as little as it can with the code that formats.

use crate::imports;
use crate::words::{Kind, Word, Words};

/// One thing of a file that must not change.
#[derive(Clone, Copy, PartialEq)]
pub enum Part<'a> {
    /// With whether it stands after code.
    Comment(&'a str, bool),
    /// A line break that ends a statement or an item.
    Break,
    /// The kind matters, because the same text can be another token: the
    /// `1.0` of `t.1.0`.
    Token(Kind, &'a str),
}

/// `Err` tells about the first difference.
pub fn same(before: &Words, after: &Words) -> Result<(), String> {
    if imports::any(before) || imports::any(after) {
        let old = imports::sorted(Parts::new(before).collect());
        let new = imports::sorted(Parts::new(after).collect());
        return compare(old.into_iter(), new.into_iter());
    }
    compare(Parts::new(before), Parts::new(after))
}

fn compare<'a>(
    mut old: impl Iterator<Item = Part<'a>>,
    mut new: impl Iterator<Item = Part<'a>>,
) -> Result<(), String> {
    loop {
        match (old.next(), new.next()) {
            (None, None) => return Ok(()),
            (a, b) if a == b => {}
            (a, b) => return Err(format!("{} became {}", show(a), show(b))),
        }
    }
}

fn show(part: Option<Part>) -> String {
    match part {
        Some(Part::Comment(text, _) | Part::Token(_, text)) => format!("`{text}`"),
        Some(Part::Break) => "a line break".to_string(),
        None => "nothing".to_string(),
    }
}

/// What must not change of a file, from its start to its end.
struct Parts<'w, 'a> {
    words: &'w Words<'a>,
    next: usize,
    /// How many of the comments before the next word are done, and whether
    /// the line break is.
    comments: usize,
    broke: bool,
    /// For each open bracket, its index and the number of commas in it.
    open: Vec<(usize, usize)>,
}

impl<'w, 'a> Parts<'w, 'a> {
    fn new(words: &'w Words<'a>) -> Parts<'w, 'a> {
        Parts {
            words,
            next: 0,
            comments: 0,
            broke: false,
            open: vec![],
        }
    }

    /// Whether word `i`, which is a comma, means something.
    fn comma_counts(&mut self, i: usize) -> bool {
        let Some((bracket, commas)) = self.open.last_mut() else {
            return true;
        };
        *commas += 1;
        !at_end(self.words, i) || *commas == 1 && means_tuple(self.words, *bracket)
    }
}

impl<'a> Iterator for Parts<'_, 'a> {
    type Item = Part<'a>;

    fn next(&mut self) -> Option<Part<'a>> {
        loop {
            let words = self.words;
            let i = self.next;
            let word = words.list.get(i)?;
            if let Some(comment) = words.comments_before(word).get(self.comments) {
                self.comments += 1;
                let after_code = comment.breaks == 0 && i > 0;
                return Some(Part::Comment(words.comment(*comment), after_code));
            }
            let end = word.kind.is_closer() || word.kind == Kind::Eof;
            if !self.broke {
                self.broke = true;
                if word.kind.is_opener() {
                    self.open.push((i, 0));
                } else if end {
                    self.open.pop();
                } else if word.kind == Kind::Comma && !self.comma_counts(i) {
                    self.next += 1;
                    self.comments = 0;
                    self.broke = false;
                    continue;
                }
                // The end of a file or a bracket ends a statement anyway.
                if word.starts() && !end {
                    return Some(Part::Break);
                }
            }
            self.next += 1;
            self.comments = 0;
            self.broke = false;
            return Some(Part::Token(word.kind, text(words, word)));
        }
    }
}

/// Whether only commas stand between the comma at `i` and the closing
/// bracket.
fn at_end(words: &Words, i: usize) -> bool {
    let mut rest = words.list[i..].iter();
    rest.find(|w| w.kind != Kind::Comma)
        .is_some_and(|w| w.kind.is_closer())
}

/// Whether a comma after a single item in the bracket at `open` means
/// something, as in `(a,)` and `f[int,]`.
fn means_tuple(words: &Words, open: usize) -> bool {
    words.list[open].kind != Kind::LBrace && !words.starts_list(open)
}

fn text<'a>(words: &Words<'a>, word: &Word) -> &'a str {
    &words.src[word.lo as usize..word.hi as usize]
}
