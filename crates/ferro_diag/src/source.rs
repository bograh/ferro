/// Which file of a [`SourceMap`]: its index there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// One source file plus a precomputed line index. Until it is added to a
/// [`SourceMap`], it is a program of its own: file 0, with positions that
/// start at 0.
#[derive(Debug)]
pub struct SourceFile {
    /// The name in messages, relative to the directory of the program.
    pub name: String,
    pub text: String,
    /// The absolute path of the file, when it was read from disk. The
    /// generated C's `#line` directives name it, so debuggers and
    /// sanitizers find the source; `name` is used when it is unset.
    pub path: Option<String>,
    id: FileId,
    /// The position of the first byte. All positions in spans, and those
    /// that the methods here take, count from the start of the `SourceMap`.
    start: u32,
    /// Offsets in `text`.
    line_starts: Vec<u32>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> SourceFile {
        let text = text.into();
        let mut line_starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                // In a file that is too large for this, the offsets are
                // wrong, but `SourceMap::add` refuses it.
                line_starts.push(i as u32 + 1);
            }
        }
        SourceFile {
            name: name.into(),
            text,
            path: None,
            id: FileId(0),
            start: 0,
            line_starts,
        }
    }

    pub fn id(&self) -> FileId {
        self.id
    }

    pub fn start(&self) -> u32 {
        self.start
    }

    /// 1-based `(line, column)` of a position. Columns count chars, not bytes.
    pub fn line_col(&self, pos: u32) -> (usize, usize) {
        let pos = pos - self.start;
        let line_idx = match self.line_starts.binary_search(&pos) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        let start = self.line_starts[line_idx] as usize;
        let pos = (pos as usize).min(self.text.len());
        let col = self.text[start..pos].chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Start of a 1-based line, measured from the start of the source map.
    pub(crate) fn line_start(&self, line: usize) -> u32 {
        self.start + self.line_starts[line - 1]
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

    /// `name:line:col` for a position, as used in panic messages.
    pub fn location(&self, pos: u32) -> String {
        let (line, col) = self.line_col(pos);
        format!("{}:{}:{}", self.name, line, col)
    }
}

/// The files of a program, behind each other in one address space. So a
/// `Span` says which file it is in without holding more than two numbers.
#[derive(Debug, Default)]
pub struct SourceMap {
    /// In the order of their positions, which is that of their ids.
    files: Vec<SourceFile>,
    /// Where the next file starts.
    next: u64,
}

/// The files of a program are larger than all positions together (4 GiB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceTooLarge;

impl std::fmt::Display for SourceTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a program can't have more than 4 GiB of source")
    }
}

impl std::error::Error for SourceTooLarge {}

impl SourceMap {
    pub fn new() -> SourceMap {
        SourceMap::default()
    }

    pub fn add(&mut self, mut file: SourceFile) -> Result<FileId, SourceTooLarge> {
        // The position after the last byte belongs to the file too, for
        // errors at its end.
        let next = self.next + file.text.len() as u64 + 1;
        if next > u32::MAX as u64 {
            return Err(SourceTooLarge);
        }
        file.id = FileId(self.files.len() as u32);
        file.start = self.next as u32;
        self.next = next;
        self.files.push(file);
        Ok(FileId(self.files.len() as u32 - 1))
    }

    pub fn file(&self, id: FileId) -> &SourceFile {
        &self.files[id.0 as usize]
    }

    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }

    /// The file that the position `pos` is in.
    pub fn file_at(&self, pos: u32) -> &SourceFile {
        let after = self.files.partition_point(|f| f.start <= pos);
        &self.files[after - 1]
    }

    /// `name:line:col` for a position, as used in panic messages.
    pub fn location(&self, pos: u32) -> String {
        self.file_at(pos).location(pos)
    }
}

/// A program of one file. Panics if it has more than 4 GiB.
impl From<SourceFile> for SourceMap {
    fn from(file: SourceFile) -> SourceMap {
        let mut map = SourceMap::new();
        map.add(file).expect("a file of less than 4 GiB");
        map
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

    #[test]
    fn positions_find_their_file() {
        let mut map = SourceMap::new();
        for (name, text) in [("a.fe", "ab\nc"), ("empty.fe", ""), ("b.fe", "x\nyz")] {
            map.add(SourceFile::new(name, text)).unwrap();
        }
        let at: Vec<String> = (0..=10).map(|pos| map.location(pos)).collect();
        assert_eq!(
            at,
            [
                "a.fe:1:1",
                "a.fe:1:2",
                "a.fe:1:3",
                "a.fe:2:1",
                "a.fe:2:2", // the end of the file
                "empty.fe:1:1",
                "b.fe:1:1",
                "b.fe:1:2",
                "b.fe:2:1",
                "b.fe:2:2",
                "b.fe:2:3",
            ]
        );
        assert_eq!(map.file(FileId(2)).start(), 6);
        assert_eq!(map.file_at(8).id(), FileId(2));
        assert_eq!(map.files().len(), 3);
    }

    #[test]
    fn positions_do_not_wrap_around() {
        let mut map = SourceMap::new();
        map.next = u32::MAX as u64 - 4;
        assert_eq!(
            map.add(SourceFile::new("a.fe", "abcd")),
            Err(SourceTooLarge)
        );
        // Nothing was added, and what still fits is fine.
        let id = map.add(SourceFile::new("b.fe", "abc")).unwrap();
        assert_eq!(id, FileId(0));
        assert_eq!(map.location(u32::MAX - 1), "b.fe:1:4");
        assert_eq!(map.add(SourceFile::new("c.fe", "")), Err(SourceTooLarge));
    }
}
