//! Sorts imports. The parser doesn't know them yet, so no file with an
//! import gets this far; what is here waits for it.

use crate::check::Part;
use crate::lines::Line;
use crate::words::{Kind, Words};

/// Sorts each run of lines that are imports, up to a blank line, a comment
/// on a line of its own or anything else. A comment after an import goes
/// with it.
pub fn sort(words: &Words, lines: &mut [Line]) {
    let is_import = |line: &Line| {
        let next = words.list.get(line.end);
        line.indent == 0
            && line.first + 1 < line.end
            && words.list[line.first].kind != Kind::Eof
            && words.text(&words.list[line.first]) == "import"
            // An import that goes on in the next line stays where it is.
            && next.is_some_and(|w| w.starts() || w.kind == Kind::Eof)
    };
    let mut start = 0;
    while start < lines.len() {
        // Imports come first in a file.
        if lines[start].indent > 0 {
            return;
        }
        let run = lines[start..]
            .iter()
            .enumerate()
            .take_while(|(i, line)| is_import(line) && (*i == 0 || !line.blank))
            .count();
        if run < 2 {
            start += 1;
            continue;
        }
        let run = &mut lines[start..start + run];
        let blank = std::mem::take(&mut run[0].blank);
        run.sort_by_key(|line| {
            let path = &words.list[line.first + 1..line.end];
            path.iter().map(|w| words.text(w)).collect::<Vec<_>>()
        });
        run[0].blank = blank;
        start += run.len();
    }
}

/// Whether there may be an import in the file.
pub fn any(words: &Words) -> bool {
    // An import is a statement of its own.
    let starts = words
        .list
        .iter()
        .enumerate()
        .filter(|(i, w)| *i == 0 || w.starts());
    let mut starts = starts.map(|(_, w)| w);
    starts.any(|w| w.kind == Kind::Ident && words.text(w) == "import")
}

/// For comparing: the same with the imports first, sorted.
pub fn sorted(parts: Vec<Part>) -> Vec<Part> {
    let is_import = |part: &Part| matches!(part, Part::Token(Kind::Ident, "import"));
    let mut imports: Vec<Vec<Part>> = vec![];
    let mut rest = vec![];
    let mut depth = 0;
    let mut start = true;
    let mut import = false;
    for part in parts {
        match part {
            Part::Token(kind, _) if kind.is_opener() => depth += 1,
            Part::Token(kind, _) if kind.is_closer() => depth -= 1,
            _ => {}
        }
        if matches!(part, Part::Break) {
            import = false;
            start = true;
        } else if matches!(part, Part::Comment(_, false) | Part::Token(Kind::Eof, _)) {
            import = false;
        } else if start && !matches!(part, Part::Comment(..)) {
            start = false;
            if depth == 0 && is_import(&part) {
                import = true;
                imports.push(vec![]);
            }
        }
        match imports.last_mut() {
            Some(last) if import => last.push(part),
            _ => rest.push(part),
        }
    }
    imports.sort_by_key(|parts| {
        let text = |part: &Part| match *part {
            Part::Comment(text, _) | Part::Token(_, text) => text.to_string(),
            Part::Break => String::new(),
        };
        parts.iter().map(text).collect::<Vec<_>>()
    });
    imports.into_iter().flatten().chain(rest).collect()
}
