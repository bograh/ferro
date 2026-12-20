//! The C runtime linked into every Ferro program. The driver writes these
//! files next to the generated C and compiles them together.

pub const HEADER_NAME: &str = "ferro_rt.h";
pub const SOURCE_NAME: &str = "ferro_rt.c";
pub const HEADER: &str = include_str!("../c/ferro_rt.h");
pub const SOURCE: &str = include_str!("../c/ferro_rt.c");
