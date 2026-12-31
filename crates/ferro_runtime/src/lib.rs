//! The C runtime linked into every Ferro program. The driver writes these
//! files next to the generated C and compiles them together.

pub const HEADER_NAME: &str = "ferro_rt.h";
pub const SOURCE_NAME: &str = "ferro_rt.c";
pub const HEADER: &str = include_str!("../c/ferro_rt.h");
pub const SOURCE: &str = include_str!("../c/ferro_rt.c");

/// The scheduler: goroutines, channels, mutexes and timers. Only programs
/// that use them get it.
pub const SCHED_HEADER_NAME: &str = "ferro_sched.h";
pub const SCHED_SOURCE_NAME: &str = "ferro_sched.c";
pub const SCHED_HEADER: &str = include_str!("../c/ferro_sched.h");
pub const SCHED_SOURCE: &str = include_str!("../c/ferro_sched.c");

/// The line that the generated C of a program that uses the scheduler
/// has, before it includes the runtime header.
pub const SCHED_MARKER: &str = "#define FERRO_SCHED 1";

/// Whether the C program `c` uses the scheduler: whether it has
/// [`SCHED_MARKER`] as a line of its own.
pub fn uses_scheduler(c: &str) -> bool {
    c.lines().any(|line| line.trim_end() == SCHED_MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_must_be_a_line_of_its_own() {
        assert!(uses_scheduler(
            "#define FERRO_SCHED 1\n#include \"ferro_rt.h\"\n"
        ));
        assert!(uses_scheduler("int x;\r\n#define FERRO_SCHED 1\r\n"));
        assert!(!uses_scheduler("// #define FERRO_SCHED 1\n"));
        assert!(!uses_scheduler("#define FERRO_SCHED 10\n"));
        assert!(!uses_scheduler("int main(void) { return 0; }\n"));
    }
}
