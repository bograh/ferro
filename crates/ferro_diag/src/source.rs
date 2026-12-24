/// One source file plus a precomputed line index.
#[derive(Debug)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
    /// The absolute path of the file, when it was read from disk. The
    /// generated C's `#line` directives name it, so debuggers and
    /// sanitizers find the source; `name` is used when it is unset.
    pub path: Option<String>,
    line_starts: Vec<u32>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> SourceFile {
        let text = text.into();
        let mut line_starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i as u32 + 1);
            }
        }
        SourceFile {
            name: name.into(),
            text,
            path: None,
            line_starts,
        }
    }

    /// 1-based `(line, column)` of a byte offset. Columns count chars, not bytes.
    pub fn line_col(&self, pos: u32) -> (usize, usize) {
        let line_idx = match self.line_starts.binary_search(&pos) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        let start = self.line_starts[line_idx] as usize;
        let pos = (pos as usize).min(self.text.len());
        let col = self.text[start..pos].chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Text of a 1-based line without its line terminator.
    pub fn line_text(&self, line: usize) -> &str {
        let start = self.line_starts[line - 1] as usize;
        let end = self
            .line_starts
            .get(line)
            .map(|&e| e as usize)
            .unwrap_or(self.text.len());
        self.text[start..end].trim_end_matches(['\n', '\r'])
    }

    /// `name:line:col` for a byte offset, as used in panic messages.
    pub fn location(&self, pos: u32) -> String {
        let (line, col) = self.line_col(pos);
        format!("{}:{}:{}", self.name, line, col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_and_text() {
        let f = SourceFile::new("a.fe", "ab\ncdé\n\nx");
        assert_eq!(f.line_col(0), (1, 1));
        assert_eq!(f.line_col(1), (1, 2));
        assert_eq!(f.line_col(3), (2, 1));
        assert_eq!(f.line_col(7), (2, 4)); // after the 2-byte 'é'
        assert_eq!(f.line_col(8), (3, 1));
        assert_eq!(f.line_col(9), (4, 1));
        assert_eq!(f.line_text(2), "cdé");
        assert_eq!(f.line_text(3), "");
        assert_eq!(f.line_text(4), "x");
        assert_eq!(f.location(3), "a.fe:2:1");
    }
}
