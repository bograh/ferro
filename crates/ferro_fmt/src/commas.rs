//! Adds and removes the comma after the last item of a list.

use std::borrow::Cow;

use crate::words::{Kind, Word, Words};

/// A bracket that is open: its index, the commas directly
/// in it, and whether a comma after a single item means nothing.
struct Open {
    at: usize,
    commas: usize,
    list: bool,
}

/// Rewrites the commas before closing brackets: one if the bracket is on a
/// line of its own, none if it is on the line of the last item.
///
/// `struct_braces` says for each `{` of the file whether it belongs to a
/// struct literal or struct pattern. Other braces hold statements, or items
/// that a line break separates too: there no comma is added.
///
/// `None` if the brackets don't match, which can't be after parsing.
pub fn fix<'w, 'a>(words: &'w Words<'a>, struct_braces: &[bool]) -> Option<Cow<'w, Words<'a>>> {
    let edits = edits(words, struct_braces)?;
    // Most files are formatted already.
    if edits.is_empty() {
        return Some(Cow::Borrowed(words));
    }
    let old = &words.list;
    let mut new = Vec::with_capacity(old.len() + edits.len());
    let mut done = 0;
    for (closer, edit) in edits {
        match edit {
            Edit::Add => {
                new.extend_from_slice(&old[done..closer]);
                new.push(Word::comma_after(old[closer - 1]));
                new.push(old[closer]);
            }
            Edit::Remove(first) => {
                new.extend_from_slice(&old[done..first]);
                // The closing bracket moves to the place of the comma.
                let mut word = old[closer];
                word.breaks = old[first].breaks;
                word.first_comment = old[first].first_comment;
                new.push(word);
            }
        }
        done = closer + 1;
    }
    new.extend_from_slice(&old[done..]);
    Some(Cow::Owned(Words {
        src: words.src,
        list: new,
        comments: words.comments.clone(),
    }))
}

/// What to do before a closing bracket.
enum Edit {
    Add,
    /// Remove the commas from this index on.
    Remove(usize),
}

/// The closing brackets where something changes, in order.
fn edits(words: &Words, struct_braces: &[bool]) -> Option<Vec<(usize, Edit)>> {
    let mut edits = vec![];
    let mut open: Vec<Open> = vec![];
    let mut braces = struct_braces.iter();
    for (at, word) in words.list.iter().enumerate() {
        if word.kind.is_opener() {
            let list = match word.kind {
                Kind::LBrace => *braces.next()?,
                _ => words.starts_list(at),
            };
            open.push(Open {
                at,
                commas: 0,
                list,
            });
        } else if word.kind == Kind::Comma {
            // Outside brackets there is no comma.
            open.last_mut()?.commas += 1;
        } else if word.kind.is_closer()
            && let Some(edit) = before_closer(words, &open.pop()?, at)
        {
            edits.push((at, edit));
        }
    }
    open.is_empty().then_some(edits)
}

fn before_closer(words: &Words, bracket: &Open, closer: usize) -> Option<Edit> {
    let brace = words.list[bracket.at].kind == Kind::LBrace;
    let last = &words.list[closer - 1];
    let own_line = |i: usize| words.list[i].on_new_line();
    let is_comma = |i: usize| words.list[i].kind == Kind::Comma;
    if own_line(closer) {
        let add = !is_comma(closer - 1)
            && !last.kind.is_opener()
            // `..` ends a struct pattern, and nothing may follow it.
            && last.kind != Kind::Dots
            && (bracket.list || !brace && bracket.commas > 0);
        return add.then_some(Edit::Add);
    }
    if !is_comma(closer - 1) || !(brace || bracket.list || bracket.commas > 1) {
        return None;
    }
    // Where line breaks separate items too, there can be several.
    let mut first = closer - 1;
    while !own_line(first) && is_comma(first - 1) {
        first -= 1;
    }
    Some(Edit::Remove(first))
}
