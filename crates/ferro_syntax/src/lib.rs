//! Lexer, AST and parser for Ferro source files.

pub mod ast;
pub mod dump;
pub mod lexer;
pub mod parser;
pub mod symbol;
pub mod token;

pub use lexer::{lex, lex_into};
pub use parser::{parse, parse_into, parse_tokens};
pub use symbol::{Interner, Symbol};
