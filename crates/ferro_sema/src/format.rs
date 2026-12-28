//! Parsing of the format strings of `println`, `format` and `panic`: `{}`
//! and `{:?}` are placeholders, `{{` and `}}` are literal braces.

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FmtPiece {
    Lit(String),
    /// A placeholder: `{}` (`debug: false`) or `{:?}` (`debug: true`).
    Arg {
        debug: bool,
    },
}

pub fn parse_format(s: &str) -> Result<Vec<FmtPiece>, String> {
    let mut pieces = vec![];
    let mut lit = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                lit.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                lit.push('}');
            }
            '{' => {
                let mut spec = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => spec.push(c),
                        None => return Err("unclosed `{` in format string".into()),
                    }
                }
                if !spec.is_empty() && spec != ":?" {
                    return Err(format!(
                        "unsupported format spec `{{{spec}}}`; use `{{}}` or `{{:?}}`"
                    ));
                }
                if !lit.is_empty() {
                    pieces.push(FmtPiece::Lit(std::mem::take(&mut lit)));
                }
                pieces.push(FmtPiece::Arg {
                    debug: !spec.is_empty(),
                });
            }
            '}' => {
                return Err("unmatched `}` in format string; use `}}` for a literal brace".into());
            }
            c => lit.push(c),
        }
    }
    if !lit.is_empty() {
        pieces.push(FmtPiece::Lit(lit));
    }
    Ok(pieces)
}

#[cfg(test)]
mod tests {
    use super::*;
    use FmtPiece::*;

    #[test]
    fn parses_placeholders_and_escapes() {
        assert_eq!(
            parse_format("a {} b {:?}"),
            Ok(vec![
                Lit("a ".into()),
                Arg { debug: false },
                Lit(" b ".into()),
                Arg { debug: true }
            ])
        );
        assert_eq!(parse_format("{{}}"), Ok(vec![Lit("{}".into())]));
        assert_eq!(parse_format(""), Ok(vec![]));
        assert!(parse_format("{").is_err());
        assert!(parse_format("}").is_err());
        assert!(parse_format("{x}").is_err());
    }
}
