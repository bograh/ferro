//! Lexer, AST and parser for Ferro source files.

pub mod ast;
pub mod dump;
pub mod lexer;
pub mod parser;
pub mod symbol;
pub mod token;

pub use parser::parse;
pub use symbol::{Interner, Symbol};
