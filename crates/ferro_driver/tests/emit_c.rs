//! The generated C's `#line` directives, through the `ferro` binary and the
//! sanitizer build.

use std::process::Command;

use ferro_diag::SourceFile;
use ferro_driver::{BuildOptions, Sanitize, Timings};

/// Recurses until the stack runs out: a sanitizer report from line 2.
const DEEP: &str = "\
fn depth(n: int) -> int {
    let d = depth(n + 1)
    d + 1
}

fn main() {
    println(\"{}\", depth(0))
}
";

#[test]
fn emit_c_points_at_the_absolute_fe_path() {
    let dir = ferro_driver::temp_dir("ferro-emit-c").unwrap();
    std::fs::write(dir.join("prog.fe"), DEEP).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["build", "prog.fe", "--emit=c"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(dir.join("prog.c")).unwrap();
    let path = dir.join("prog.fe").canonicalize().unwrap();
    let path = ferro_codegen_c::c_string(&path.to_string_lossy());
    assert!(c.contains(&format!("#line 2 {path}\n")), "{c}");
    assert!(c.contains(&format!("#line 3 {path}\n")), "{c}");
    // Code with no `.fe` source names the lines of `prog.c` itself.
    let main = c.lines().position(|l| l == "int main(void) {").unwrap();
    assert_eq!(
        c.lines().nth(main - 1),
        Some(format!("#line {} \"prog.c\"", main + 1).as_str())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sanitizer_reports_name_fe_lines() {
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    if cc.contains("tcc") {
        eprintln!("skipping sanitizer_reports_name_fe_lines: `{cc}` has no sanitizers");
        return;
    }
    let dir = ferro_driver::temp_dir("ferro-deep").unwrap();
    let path = dir.join("deep.fe").to_string_lossy().into_owned();
    let mut file = SourceFile::new("deep.fe", DEEP);
    file.path = Some(path.clone());
    let exe = dir.join("deep");
    let opts = BuildOptions {
        sanitize: Sanitize::Address,
        ..BuildOptions::default()
    };
    ferro_driver::build_executable(&file.into(), &exe, &opts, &mut Timings::default()).unwrap();
    let output = Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("stack-overflow"), "{stderr}");
    // Frames carry file names only when a symbolizer is installed.
    if !stderr.contains(" in f_depth ") {
        eprintln!("skipping sanitizer_reports_name_fe_lines: the report is not symbolized");
        return;
    }
    assert!(stderr.contains(&format!("{path}:2")), "{stderr}");
}

/// Emits the C of `src` as `prog.c` and returns it.
fn emit(src: &str) -> String {
    let dir = ferro_driver::temp_dir("ferro-emit-sched").unwrap();
    std::fs::write(dir.join("prog.fe"), src).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["build", "prog.fe", "--emit=c"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(dir.join("prog.c")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    c
}

/// A program without goroutines gets no scheduler, no stack checks and
/// plain `Rc` counts. One with `go` gets all three.
#[test]
fn only_programs_with_goroutines_use_the_scheduler() {
    let plain = emit(DEEP);
    for word in ["FERRO_SCHED", "FERRO_STACK_CHECK", "ferro_sched_main"] {
        assert!(!plain.contains(word), "{word} in:\n{plain}");
    }
    let go =
        emit("fn main() {\n    let t = go fn() -> int { 7 }\n    println(\"{}\", t.join())\n}\n");
    for word in [
        "#define FERRO_SCHED 1",
        "FERRO_STACK_CHECK(",
        "ferro_sched_main(",
    ] {
        assert!(go.contains(word), "no {word} in:\n{go}");
    }
}
