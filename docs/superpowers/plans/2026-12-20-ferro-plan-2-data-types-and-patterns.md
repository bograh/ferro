# Ferro Plan 2: Data Types and Pattern Matching Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Extend the Plan 1 compiler with every scalar type (all integer widths, `f32`/`f64`, `char`), tuples, structs, `impl` blocks with methods, enums with data, and pattern matching (`match`, `if let`, `while let`, every pattern form), checked for exhaustiveness and unreachable arms.

**Architecture:** Types become interned ids (`Ty(u32)` in a `TyCtx`), so compound types are cheap to compare and pass around. Function ids are decoupled from item order, which lets methods inside `impl` blocks be functions too. Patterns live in an arena next to expressions, and `let` takes a pattern. FIR gains *places with projections* (`_1.0.2`, `(*_3).1`, `_4.v1.0`), aggregates, enum variants, discriminants and references. A FIR validator runs in debug builds of the driver. C codegen emits a C struct per tuple/struct, a tagged union per enum, and a generated `{:?}` printer per compound type. Exhaustiveness uses Maranget's usefulness algorithm with integer-range splitting.

**Tech Stack:** Rust 2024 edition, no third-party crates, C11 (`cc`; `tcc` for debug builds when it is on `PATH`), linked with `-lm`.

**Where this fits:** Plan 2 of the five plans for the v0.1 spec (`docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md`). It covers spec §2.3–2.4 (declarations and types, except `String`/`Vec`/`Box`/`Option`/`Result`) and §2.7 (pattern matching). Ownership checking (moves, borrows as values, E0301–E0310) is Plan 3: until then every value is copied, and `&`/`&mut` exist only as method receivers.

## Global Constraints

- Everything in Plan 1's Global Constraints still holds: the crate layout, `.fe` files, the CLI, error code ranges (E00xx lexing, E01xx parsing, E02xx names and types, E03xx ownership, E04xx patterns), panic format and exit code 101, overflow semantics, no third-party crates, clippy and fmt clean at every commit, and generated C that compiles with `-std=c11` and runs cleanly under `-fsanitize=address,undefined`.
- Warnings have codes starting with `W` (W0402, W0403). They never stop compilation, are printed to stderr by `run`/`build`/`check`, and `tests/run` programs must compile without any.
- Number literals take their type from context (spec §2.4); without context an integer literal is `i64` and a float literal is `f64`. `int`/`uint` are other names for `i64`/`u64`.
- Conversions are explicit methods `x.as_T()`. Float-to-int conversion saturates (NaN becomes 0), as in Rust.
- `{:?}` output matches Rust's derived `Debug` for the same value: `(1, true)`, `Point { x: 1, y: 2 }`, `Circle(1.5)`, `'a'`, `1.0`, `1e-5`.
- Every user-facing feature lands with its documentation in `docs/language/` in the same commit (one chapter per feature area; `README.md` lists chapters and the status table; `11-errors.md` lists every code).
- Each task ends with all tests green: `cargo test --workspace` (run, sanitized, tcc if installed, and fail tests), `cargo clippy --workspace --all-targets` with no warnings, and `cargo fmt --all -- --check`.

## How to read the code in this plan

Each task shows **new files in full** and **changes to existing files as unified diffs** against the state the previous task left. The diffs are complete: every line to add or remove is shown, including the unit tests that live inside source files. To apply a diff block, save it and run `git apply --3way <file>`, or edit by hand using the context lines. Run `cargo fmt` after applying.

## File Structure

```
crates/
  ferro_syntax/src/   ast.rs (patterns, items: struct/enum/impl, match arms)
                      parser.rs  dump.rs  lexer.rs (tuple index after `.`)
  ferro_sema/src/     ty.rs      TyCtx: interned types, ADT definitions, IntTy/FloatTy
                      tables.rs  FnSource, MethodRes, side tables (variant, pat_variant, ...)
                      check.rs   items, type collection, blocks, `let`
                      expr.rs    expressions (split out of check.rs in Task 2)
                      pat.rs     patterns, match / if let / while let
                      exhaust.rs usefulness algorithm (exhaustiveness, reachability)
  ferro_fir/src/      fir.rs     places with projections, aggregates, variants, discriminants
                      lower.rs   expression lowering; lower/pat.rs pattern lowering
                      validate.rs  type-checks FIR (debug builds)
  ferro_codegen_c/src/ lib.rs  types.rs (C types for compound values, {:?} printers)
  ferro_runtime/c/    ferro_rt.h/.c  checked arithmetic for every width, float/char printing
  ferro_driver/src/   lib.rs (warnings plumbed through)  main.rs
  ferro_tests/tests/harness.rs  parallel; `// warning:` annotations
docs/language/        01–11 chapters (06 tuples, 07 structs and methods, 08 enums, 09 pattern matching)
tests/run, tests/fail new programs per task
```

---

### Task 1: Groundwork: interned types, decoupled function ids, `let` patterns, FIR validator

A refactor that the rest of the plan builds on, with one small feature (`let _ = ...`) to drive it.

- **Interned types.** `Ty` becomes `Ty(u32)`, an id into a `TyCtx` that maps `TyKind` values to ids. The primitive types get fixed ids (constants on `Ty`), so `Ty::INT` still works in matches. Later tasks add tuple, ADT and reference kinds without touching every `match` on `Ty`.
- **Function ids independent of items.** `FnInfo.source: FnSource` says where a function is declared. Task 5 adds `FnSource::Method` for functions inside `impl` blocks.
- **Patterns.** The AST gets a pattern arena (`PatId`), and `let` binds a pattern instead of a name. This task has `_` and plain names; Task 3 adds tuples, Task 7 the rest.
- **FIR validator.** `ferro_fir::validate` type-checks every statement and terminator. The driver runs it in debug builds and treats a failure as an internal compiler error. Every later task's lowering is checked by it.
- **Faster harness.** Test programs run on parallel threads. (Reporting a compiler panic as that file's failure, instead of failing the whole run, comes in Task 5.)

**Files:**
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lib.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Create: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Modify: `crates/ferro_tests/tests/harness.rs`
- Modify: `docs/language/02-values-and-variables.md`
- Test: `tests/fail/wildcard_read.fe`
- Test: `tests/run/let_wildcard.fe`

**Interfaces:**
- Consumes: Plan 1's crates as merged on `main`.
- Produces:
  - `ferro_sema::{Ty, TyKind, TyCtx}`: `Ty(pub u32)` with `Ty::{INT, BOOL, UNIT, NEVER, ERROR}` (renumbered in Task 2); `TyKind::{Int, Bool, Unit, Never, Error}`; `TyCtx::{new(), intern(TyKind) -> Ty, kind(Ty) -> &TyKind, display(Ty) -> String}`. `Tables.tcx: TyCtx`.
  - `FnSource::Item(usize)` with `decl(&Module) -> &FnDecl`, and `FnInfo.source: FnSource`. Lowering finds declarations only through `source`.
  - AST: `PatId`, `Pat { kind, span }`, `PatKind::{Wild, Binding(Ident)}`, `Module::{pat(PatId) -> &Pat, alloc_pat(PatKind, Span) -> PatId}`. `Stmt::Let { pat: PatId, mutable, ty, init, span }`.
  - `Tables.pat_ty: Vec<Ty>` (accessor `pat_ty(PatId) -> Ty`) and `Tables.pat_local: HashMap<PatId, LocalId>`.
  - `ferro_fir::validate(&FirModule) -> Result<(), String>`, and `FirModule.tcx: TyCtx`.

- [ ] **Step 1: Write the failing tests**

In Plan 1, `_` is an ordinary variable name, so `let x = _` compiles. With patterns it becomes a wildcard that binds nothing. `wildcard_read.fe` pins that down, and `let_wildcard.fe` checks that `let _ = f()` still evaluates `f()` and can be repeated. The other changes are refactors, covered by the existing tests and by the unit tests in Step 3's diffs (the FIR validator tests in `validate.rs` and the parser tests).

Create `tests/fail/wildcard_read.fe`:

```ferro
fn main() {
    let _ = 1
    let _ = 2
    let x = _ // error: E0201 @ 4
}
```

Create `tests/run/let_wildcard.fe`:

```ferro
fn noisy(x: int) -> int {
    println("noisy {}", x)
    x * 2
}

fn main() {
    let _ = noisy(1)
    let _ = noisy(2)
    let y = noisy(3)
    println("{}", y)
}

// expect:
// noisy 1
// noisy 2
// noisy 3
// 6
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `wildcard_read.fe: compiled successfully but errors were expected`; all other tests pass (including `let_wildcard.fe`).

- [ ] **Step 3: Implement**

Apply the changes below. `validate.rs` is new; it is registered in `ferro_fir/src/lib.rs`.

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 2ee8b6c..9545158 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -16,7 +16,7 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
     let _ = writeln!(out, "#define FERRO_CHECKED {}", opts.checked as u8);
     out.push_str("#include \"ferro_rt.h\"\n\n");
     for f in &m.fns {
-        let _ = writeln!(out, "{};", signature(f));
+        let _ = writeln!(out, "{};", signature(m, f));
     }
     out.push('\n');
     for f in &m.fns {
@@ -36,24 +36,24 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
     out
 }
 
-fn c_type(ty: Ty) -> &'static str {
-    match ty {
-        Ty::Int => "int64_t",
-        Ty::Bool => "bool",
-        Ty::Unit | Ty::Never | Ty::Error => "ferro_unit",
+fn c_type(m: &FirModule, ty: Ty) -> &'static str {
+    match m.tcx.kind(ty) {
+        TyKind::Int => "int64_t",
+        TyKind::Bool => "bool",
+        TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit",
     }
 }
 
-fn signature(f: &FirFn) -> String {
+fn signature(m: &FirModule, f: &FirFn) -> String {
     let params: Vec<String> = (1..=f.param_count)
-        .map(|i| format!("{} _{i}", c_type(f.locals[i].ty)))
+        .map(|i| format!("{} _{i}", c_type(m, f.locals[i].ty)))
         .collect();
     let params = if params.is_empty() {
         "void".to_string()
     } else {
         params.join(", ")
     };
-    format!("static {} f_{}({})", c_type(f.ret_ty), f.name, params)
+    format!("static {} f_{}({})", c_type(m, f.ret_ty), f.name, params)
 }
 
 /// A C string literal for arbitrary bytes. Non-printable bytes, quotes,
@@ -81,12 +81,12 @@ struct FnGen<'a> {
 
 impl FnGen<'_> {
     fn emit(&mut self) {
-        let _ = writeln!(self.out, "{} {{", signature(self.f));
+        let _ = writeln!(self.out, "{} {{", signature(self.m, self.f));
         for (i, l) in self.f.locals.iter().enumerate() {
             if i >= 1 && i <= self.f.param_count {
                 continue;
             }
-            let _ = writeln!(self.out, "    {} _{i};", c_type(l.ty));
+            let _ = writeln!(self.out, "    {} _{i};", c_type(self.m, l.ty));
         }
         for (i, bb) in self.f.blocks.iter().enumerate() {
             let _ = writeln!(self.out, "bb{i}:;");
@@ -119,7 +119,7 @@ impl FnGen<'_> {
                 format!("ferro_neg({}, {})", self.operand(a), self.loc(span))
             }
             Rvalue::Unary(UnOp::Not, a) => {
-                let prefix = if self.f.operand_ty(a) == Ty::Bool {
+                let prefix = if self.f.operand_ty(a) == Ty::BOOL {
                     "!"
                 } else {
                     "~"
@@ -217,7 +217,7 @@ impl FnGen<'_> {
                                 FmtPiece::Arg => {
                                     let a = args.next().expect("placeholder count checked by sema");
                                     let writer = match self.f.operand_ty(a) {
-                                        Ty::Bool => "ferro_write_bool",
+                                        Ty::BOOL => "ferro_write_bool",
                                         _ => "ferro_write_i64",
                                     };
                                     format!("{writer}({stream}, {});", self.operand(a))
```

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index 7b57ad0..e145688 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -91,7 +91,14 @@ pub fn compile_to_c(
 ) -> Result<String, Vec<Diagnostic>> {
     let fe = check(file, timings)?;
     let fir = stage("lower", timings, || {
-        ferro_fir::lower_module(&fe.module, &fe.tables, &fe.interner)
+        let fir = ferro_fir::lower_module(&fe.module, &fe.tables, &fe.interner);
+        if cfg!(debug_assertions) {
+            // A panic here is reported as an internal compiler error.
+            if let Err(e) = ferro_fir::validate(&fir) {
+                panic!("{e}");
+            }
+        }
+        fir
     });
     let c = stage("codegen", timings, || {
         ferro_codegen_c::generate(&fir, file, &CodegenOptions { checked: !release })
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index 1cea2c3..fbb45e7 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -1,5 +1,5 @@
 use ferro_diag::Span;
-pub use ferro_sema::{FmtPiece, Ty};
+pub use ferro_sema::{FmtPiece, Ty, TyCtx, TyKind};
 pub use ferro_syntax::ast::{BinOp, UnOp};
 
 /// A local slot. `Local(0)` is the return value; `Local(1..=param_count)`
@@ -51,7 +51,7 @@ pub enum StatementKind {
 
 #[derive(Clone, Debug)]
 pub enum Callee {
-    /// Index into `FirModule::fns`.
+    /// Index into `FirModule::fns` (equal to the callee's `FnId`).
     Fn(usize),
     Print {
         pieces: Vec<FmtPiece>,
@@ -113,16 +113,19 @@ impl FirFn {
     pub fn operand_ty(&self, op: &Operand) -> Ty {
         match op {
             Operand::Copy(p) => self.local_ty(p.local),
-            Operand::Const(Const::Int(_)) => Ty::Int,
-            Operand::Const(Const::Bool(_)) => Ty::Bool,
-            Operand::Const(Const::Unit) => Ty::Unit,
+            Operand::Const(Const::Int(_)) => Ty::INT,
+            Operand::Const(Const::Bool(_)) => Ty::BOOL,
+            Operand::Const(Const::Unit) => Ty::UNIT,
         }
     }
 }
 
 #[derive(Clone, Debug)]
 pub struct FirModule {
+    /// Indexed by `FnId`.
     pub fns: Vec<FirFn>,
     /// Index of `main` in `fns`.
     pub main: usize,
+    /// Every type the program uses; `Ty` ids in the FIR index into it.
+    pub tcx: TyCtx,
 }
```

Modify `crates/ferro_fir/src/lib.rs`:

```diff
diff --git a/crates/ferro_fir/src/lib.rs b/crates/ferro_fir/src/lib.rs
index b0e3de4..58e8bff 100644
--- a/crates/ferro_fir/src/lib.rs
+++ b/crates/ferro_fir/src/lib.rs
@@ -4,7 +4,9 @@
 mod fir;
 mod lower;
 mod pretty;
+mod validate;
 
 pub use fir::*;
 pub use lower::lower_module;
 pub use pretty::pretty_fn;
+pub use validate::validate;
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index c1cfb39..e6a288d 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -11,22 +11,24 @@ use std::collections::HashMap;
 use ferro_diag::Span;
 use ferro_sema::{Builtin, FnId, LocalId, Res, Tables};
 use ferro_syntax::Interner;
-use ferro_syntax::ast::{self, ExprId, ExprKind, Item, Module};
+use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatKind};
 
 use crate::fir::*;
 
 pub fn lower_module(m: &Module, t: &Tables, interner: &Interner) -> FirModule {
-    let fns = m
-        .items
-        .iter()
-        .enumerate()
-        .map(|(i, item)| {
-            let Item::Fn(decl) = item;
-            FnLowerer::new(m, t, interner, FnId(i as u32)).lower(decl)
+    let fns = (0..t.fns.len())
+        .map(|i| {
+            let id = FnId(i as u32);
+            let decl = t.fn_info(id).source.decl(m);
+            FnLowerer::new(m, t, interner, id).lower(decl)
         })
         .collect();
     let main = t.main_fn.expect("lowering requires a checked `main`").0 as usize;
-    FirModule { fns, main }
+    FirModule {
+        fns,
+        main,
+        tcx: t.tcx.clone(),
+    }
 }
 
 struct LoopFrame {
@@ -146,13 +148,20 @@ impl<'a> FnLowerer<'a> {
     fn lower_block_into(&mut self, dest: Place, b: &ast::Block) {
         for stmt in &b.stmts {
             match stmt {
-                ast::Stmt::Let { name, init, .. } => {
-                    let id = self.t.let_local[init];
-                    let ty = self.t.local(id).ty;
-                    let local = self.new_local(ty, Some(self.interner.get(name.sym).to_string()));
-                    self.local_map.insert(id, local);
-                    self.lower_into(Place { local }, *init);
-                }
+                ast::Stmt::Let { pat, init, .. } => match &self.m.pat(*pat).kind {
+                    PatKind::Binding(name) => {
+                        let id = self.t.pat_local[pat];
+                        let ty = self.t.local(id).ty;
+                        let name = self.interner.get(name.sym).to_string();
+                        let local = self.new_local(ty, Some(name));
+                        self.local_map.insert(id, local);
+                        self.lower_into(Place { local }, *init);
+                    }
+                    PatKind::Wild => {
+                        let tmp = self.temp(self.t.ty(*init));
+                        self.lower_into(tmp, *init);
+                    }
+                },
                 ast::Stmt::Expr(e) => {
                     let tmp = self.temp(self.t.ty(*e));
                     self.lower_into(tmp, *e);
@@ -162,7 +171,7 @@ impl<'a> FnLowerer<'a> {
         match b.tail {
             Some(tail) => self.lower_into(dest, tail),
             None => {
-                if self.locals[dest.local.0 as usize].ty == Ty::Unit {
+                if self.locals[dest.local.0 as usize].ty == Ty::UNIT {
                     self.assign_unit(dest, b.span);
                 }
             }
@@ -290,7 +299,7 @@ impl<'a> FnLowerer<'a> {
                     continue_bb: head,
                     dest: None,
                 });
-                let tmp = self.temp(Ty::Unit);
+                let tmp = self.temp(Ty::UNIT);
                 self.lower_block_into(tmp, body);
                 self.loops.pop();
                 self.goto(head);
@@ -307,7 +316,7 @@ impl<'a> FnLowerer<'a> {
                     continue_bb: body_bb,
                     dest: Some(dest),
                 });
-                let tmp = self.temp(Ty::Unit);
+                let tmp = self.temp(Ty::UNIT);
                 self.lower_block_into(tmp, body);
                 self.loops.pop();
                 self.goto(body_bb);
@@ -322,7 +331,7 @@ impl<'a> FnLowerer<'a> {
                 let (break_bb, loop_dest) = (frame.break_bb, frame.dest);
                 match (value, loop_dest) {
                     (Some(v), Some(d)) => self.lower_into(d, *v),
-                    (None, Some(d)) if self.locals[d.local.0 as usize].ty == Ty::Unit => {
+                    (None, Some(d)) if self.locals[d.local.0 as usize].ty == Ty::UNIT => {
                         self.assign_unit(d, span)
                     }
                     (Some(_), None) => {
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index 93dd0ec..d8c5ef1 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -24,14 +24,14 @@ fn rvalue(rv: &Rvalue) -> String {
 pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
     let mut out = String::new();
     let params: Vec<String> = (1..=f.param_count)
-        .map(|i| format!("_{i}: {}", f.locals[i].ty.name()))
+        .map(|i| format!("_{i}: {}", m.tcx.display(f.locals[i].ty)))
         .collect();
     let _ = writeln!(
         out,
         "fn {}({}) -> {} {{",
         f.name,
         params.join(", "),
-        f.ret_ty.name()
+        m.tcx.display(f.ret_ty)
     );
     for (i, l) in f.locals.iter().enumerate().skip(f.param_count + 1) {
         let name = l
@@ -39,7 +39,7 @@ pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
             .as_ref()
             .map(|n| format!(" // {n}"))
             .unwrap_or_default();
-        let _ = writeln!(out, "    let _{i}: {}{name}", l.ty.name());
+        let _ = writeln!(out, "    let _{i}: {}{name}", m.tcx.display(l.ty));
     }
     for (i, bb) in f.blocks.iter().enumerate() {
         let _ = writeln!(out, "  bb{i}:");
@@ -118,7 +118,9 @@ mod tests {
         let m = parse(&file, &mut interner, &mut diags);
         let t = ferro_sema::check(&m, &interner, &mut diags);
         assert!(!diags.has_errors(), "{:?}", diags.into_vec());
-        lower_module(&m, &t, &interner)
+        let fir = lower_module(&m, &t, &interner);
+        crate::validate(&fir).unwrap();
+        fir
     }
 
     fn pretty(src: &str, fn_index: usize) -> String {
```

Create `crates/ferro_fir/src/validate.rs`:

```rust
//! Structural and type checks over lowered FIR. A failure here is always a
//! compiler bug: the driver runs `validate` after lowering in debug builds
//! of `ferro`, and the FIR tests run it on everything they lower.

use crate::fir::*;

/// Checks every function in `m`. The error names the function and the
/// first problem found.
pub fn validate(m: &FirModule) -> Result<(), String> {
    if m.main >= m.fns.len() {
        return Err(format!("main index {} out of range", m.main));
    }
    for f in &m.fns {
        Validator { m, f }
            .check()
            .map_err(|e| format!("invalid FIR in `{}`: {e}", f.name))?;
    }
    Ok(())
}

struct Validator<'a> {
    m: &'a FirModule,
    f: &'a FirFn,
}

impl Validator<'_> {
    fn check(&self) -> Result<(), String> {
        let f = self.f;
        if f.locals.len() < f.param_count + 1 {
            return Err("fewer locals than return slot + parameters".into());
        }
        if f.locals[0].ty != f.ret_ty {
            return Err("local _0 does not have the return type".into());
        }
        if f.blocks.is_empty() {
            return Err("no basic blocks".into());
        }
        for (i, bb) in f.blocks.iter().enumerate() {
            for s in &bb.stmts {
                self.statement(s).map_err(|e| format!("bb{i}: {e}"))?;
            }
            self.terminator(&bb.term)
                .map_err(|e| format!("bb{i}: {e}"))?;
        }
        Ok(())
    }

    fn ty_name(&self, ty: Ty) -> String {
        self.m.tcx.display(ty)
    }

    fn place_ty(&self, p: &Place) -> Result<Ty, String> {
        let l = p.local.0 as usize;
        if l >= self.f.locals.len() {
            return Err(format!("local _{l} out of range"));
        }
        Ok(self.f.locals[l].ty)
    }

    fn operand_ty(&self, op: &Operand) -> Result<Ty, String> {
        match op {
            Operand::Copy(p) => self.place_ty(p),
            Operand::Const(_) => Ok(self.f.operand_ty(op)),
        }
    }

    fn block(&self, b: BlockId) -> Result<(), String> {
        if (b.0 as usize) < self.f.blocks.len() {
            Ok(())
        } else {
            Err(format!("jump to missing block bb{}", b.0))
        }
    }

    fn expect_ty(&self, what: &str, found: Ty, expected: Ty) -> Result<(), String> {
        if found == expected {
            Ok(())
        } else {
            Err(format!(
                "{what} has type `{}`, expected `{}`",
                self.ty_name(found),
                self.ty_name(expected)
            ))
        }
    }

    fn rvalue_ty(&self, rv: &Rvalue) -> Result<Ty, String> {
        match rv {
            Rvalue::Use(op) => self.operand_ty(op),
            Rvalue::Unary(_, a) => self.operand_ty(a),
            Rvalue::Binary(op, a, b) => {
                let (ta, tb) = (self.operand_ty(a)?, self.operand_ty(b)?);
                self.expect_ty("right operand", tb, ta)?;
                Ok(match op {
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        Ty::BOOL
                    }
                    BinOp::And | BinOp::Or => {
                        return Err("`&&`/`||` must be lowered to branches".into());
                    }
                    _ => ta,
                })
            }
        }
    }

    fn statement(&self, s: &Statement) -> Result<(), String> {
        let StatementKind::Assign(place, rv) = &s.kind;
        let place_ty = self.place_ty(place)?;
        let rv_ty = self.rvalue_ty(rv)?;
        if place_ty == Ty::NEVER {
            return Ok(());
        }
        self.expect_ty("assigned value", rv_ty, place_ty)
    }

    fn terminator(&self, t: &Terminator) -> Result<(), String> {
        match t {
            Terminator::Goto(b) => self.block(*b),
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                self.expect_ty("branch condition", self.operand_ty(cond)?, Ty::BOOL)?;
                self.block(*then_bb)?;
                self.block(*else_bb)
            }
            Terminator::Return | Terminator::Unreachable => Ok(()),
            Terminator::Call {
                callee,
                args,
                dest,
                target,
                ..
            } => {
                if let Some(t) = target {
                    self.block(*t)?;
                }
                let dest_ty = self.place_ty(dest)?;
                match callee {
                    Callee::Fn(i) => {
                        let Some(g) = self.m.fns.get(*i) else {
                            return Err(format!("call to missing function #{i}"));
                        };
                        if args.len() != g.param_count {
                            return Err(format!(
                                "call to `{}` passes {} argument(s), expected {}",
                                g.name,
                                args.len(),
                                g.param_count
                            ));
                        }
                        for (k, a) in args.iter().enumerate() {
                            let what = format!("argument {k} to `{}`", g.name);
                            self.expect_ty(&what, self.operand_ty(a)?, g.locals[k + 1].ty)?;
                        }
                        if target.is_none() {
                            return Err(format!("call to `{}` has no return block", g.name));
                        }
                        if dest_ty != Ty::NEVER {
                            self.expect_ty("call destination", dest_ty, g.ret_ty)?;
                        }
                        Ok(())
                    }
                    Callee::Print { pieces, .. } => {
                        let placeholders =
                            pieces.iter().filter(|p| matches!(p, FmtPiece::Arg)).count();
                        if placeholders != args.len() {
                            return Err("print argument count does not match format".into());
                        }
                        for a in args {
                            self.operand_ty(a)?;
                        }
                        if target.is_none() {
                            return Err("print call has no return block".into());
                        }
                        Ok(())
                    }
                    Callee::Panic { .. } => {
                        if target.is_some() {
                            return Err("panic call must not return".into());
                        }
                        Ok(())
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_diag::Span;

    fn module(f: FirFn) -> FirModule {
        FirModule {
            fns: vec![f],
            main: 0,
            tcx: TyCtx::new(),
        }
    }

    fn unit_fn(stmts: Vec<Statement>, term: Terminator) -> FirFn {
        FirFn {
            name: "main".into(),
            param_count: 0,
            ret_ty: Ty::UNIT,
            locals: vec![
                LocalDecl {
                    ty: Ty::UNIT,
                    name: None,
                },
                LocalDecl {
                    ty: Ty::INT,
                    name: Some("x".into()),
                },
            ],
            blocks: vec![BasicBlock { stmts, term }],
        }
    }

    fn assign(local: u32, rv: Rvalue) -> Statement {
        Statement {
            kind: StatementKind::Assign(
                Place {
                    local: Local(local),
                },
                rv,
            ),
            span: Span::new(0, 0),
        }
    }

    #[test]
    fn accepts_well_formed_fir() {
        let f = unit_fn(
            vec![
                assign(1, Rvalue::Use(Operand::Const(Const::Int(1)))),
                assign(0, Rvalue::Use(Operand::Const(Const::Unit))),
            ],
            Terminator::Return,
        );
        assert_eq!(validate(&module(f)), Ok(()));
    }

    #[test]
    fn rejects_type_mismatch_and_bad_targets() {
        let f = unit_fn(
            vec![assign(1, Rvalue::Use(Operand::Const(Const::Bool(true))))],
            Terminator::Return,
        );
        assert_eq!(
            validate(&module(f)),
            Err(
                "invalid FIR in `main`: bb0: assigned value has type `bool`, expected `i64`".into()
            )
        );
        let f = unit_fn(vec![], Terminator::Goto(BlockId(7)));
        assert_eq!(
            validate(&module(f)),
            Err("invalid FIR in `main`: bb0: jump to missing block bb7".into())
        );
        let f = unit_fn(
            vec![assign(9, Rvalue::Use(Operand::Const(Const::Unit)))],
            Terminator::Return,
        );
        assert_eq!(
            validate(&module(f)),
            Err("invalid FIR in `main`: bb0: local _9 out of range".into())
        );
    }
}
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 2624e68..e99263a 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -5,7 +5,9 @@ use ferro_syntax::ast::*;
 use ferro_syntax::{Interner, Symbol};
 
 use crate::format::parse_format;
-use crate::{Builtin, FmtPiece, FnId, FnInfo, FnSig, LocalId, LocalInfo, Res, Tables, Ty};
+use crate::{
+    Builtin, FmtPiece, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Res, Tables, Ty,
+};
 
 pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
     check_with(module, interner, diags, true)
@@ -24,21 +26,21 @@ pub fn check_with(
         interner,
         diags,
         t: Tables {
-            expr_ty: vec![Ty::Error; module.exprs.len()],
+            expr_ty: vec![Ty::ERROR; module.exprs.len()],
+            pat_ty: vec![Ty::ERROR; module.pats.len()],
             ..Tables::default()
         },
         fn_by_name: HashMap::new(),
         scopes: vec![],
-        ret_ty: Ty::Unit,
+        ret_ty: Ty::UNIT,
         loops: vec![],
     };
     cx.collect_fns();
     if require_main {
         cx.check_main();
     }
-    for (i, item) in module.items.iter().enumerate() {
-        let Item::Fn(f) = item;
-        cx.check_fn(FnId(i as u32), f);
+    for i in 0..cx.t.fns.len() {
+        cx.check_fn(FnId(i as u32));
     }
     cx.t
 }
@@ -82,14 +84,14 @@ impl Checker<'_> {
 
     fn resolve_type(&mut self, t: &TypeExpr) -> Ty {
         match t.kind {
-            TypeExprKind::Unit => Ty::Unit,
+            TypeExprKind::Unit => Ty::UNIT,
             TypeExprKind::Named(sym) => match self.name(sym) {
-                "int" | "i64" => Ty::Int,
-                "bool" => Ty::Bool,
+                "int" | "i64" => Ty::INT,
+                "bool" => Ty::BOOL,
                 other => {
                     let msg = format!("cannot find type `{other}` in this scope");
                     self.err(Diagnostic::error("E0204", msg).primary(t.span, "not found"));
-                    Ty::Error
+                    Ty::ERROR
                 }
             },
         }
@@ -106,57 +108,65 @@ impl Checker<'_> {
         id
     }
 
+    fn ty_name(&self, ty: Ty) -> String {
+        self.t.tcx.display(ty)
+    }
+
     fn collect_fns(&mut self) {
         for (i, item) in self.m.items.iter().enumerate() {
             let Item::Fn(f) = item;
-            let params: Vec<Ty> = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
-            let ret = f
-                .ret
-                .as_ref()
-                .map(|t| self.resolve_type(t))
-                .unwrap_or(Ty::Unit);
-            let param_locals = f
-                .params
-                .iter()
-                .zip(&params)
-                .map(|(p, &ty)| self.new_local(p.name, ty, false))
-                .collect();
-            for (j, p) in f.params.iter().enumerate() {
-                if let Some(first) = f.params[..j].iter().find(|q| q.name.sym == p.name.sym) {
-                    let msg = format!(
-                        "identifier `{}` is bound more than once in this parameter list",
-                        self.name(p.name.sym)
-                    );
-                    self.err(
-                        Diagnostic::error("E0206", msg)
-                            .primary(p.name.span, "bound again here")
-                            .secondary(first.name.span, "first bound here"),
-                    );
-                }
-            }
-            let id = FnId(i as u32);
-            if let Some(&prev) = self.fn_by_name.get(&f.name.sym) {
-                let prev_span = self.t.fns[prev.0 as usize].span;
+            self.collect_fn(f, FnSource::Item(i));
+        }
+    }
+
+    fn collect_fn(&mut self, f: &FnDecl, source: FnSource) {
+        let params: Vec<Ty> = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
+        let ret = f
+            .ret
+            .as_ref()
+            .map(|t| self.resolve_type(t))
+            .unwrap_or(Ty::UNIT);
+        let param_locals = f
+            .params
+            .iter()
+            .zip(&params)
+            .map(|(p, &ty)| self.new_local(p.name, ty, false))
+            .collect();
+        for (j, p) in f.params.iter().enumerate() {
+            if let Some(first) = f.params[..j].iter().find(|q| q.name.sym == p.name.sym) {
                 let msg = format!(
-                    "the function `{}` is defined multiple times",
-                    self.name(f.name.sym)
+                    "identifier `{}` is bound more than once in this parameter list",
+                    self.name(p.name.sym)
                 );
                 self.err(
-                    Diagnostic::error("E0212", msg)
-                        .primary(f.name.span, "redefined here")
-                        .secondary(prev_span, "first defined here"),
+                    Diagnostic::error("E0206", msg)
+                        .primary(p.name.span, "bound again here")
+                        .secondary(first.name.span, "first bound here"),
                 );
-            } else {
-                self.fn_by_name.insert(f.name.sym, id);
             }
-            self.t.fns.push(FnInfo {
-                name: f.name.sym,
-                sig: FnSig { params, ret },
-                params: param_locals,
-                item: i,
-                span: f.name.span,
-            });
         }
+        let id = FnId(self.t.fns.len() as u32);
+        if let Some(&prev) = self.fn_by_name.get(&f.name.sym) {
+            let prev_span = self.t.fns[prev.0 as usize].span;
+            let msg = format!(
+                "the function `{}` is defined multiple times",
+                self.name(f.name.sym)
+            );
+            self.err(
+                Diagnostic::error("E0212", msg)
+                    .primary(f.name.span, "redefined here")
+                    .secondary(prev_span, "first defined here"),
+            );
+        } else {
+            self.fn_by_name.insert(f.name.sym, id);
+        }
+        self.t.fns.push(FnInfo {
+            name: f.name.sym,
+            sig: FnSig { params, ret },
+            params: param_locals,
+            source,
+            span: f.name.span,
+        });
     }
 
     fn check_main(&mut self) {
@@ -173,7 +183,7 @@ impl Checker<'_> {
             return;
         };
         let info = &self.t.fns[id.0 as usize];
-        if !info.sig.params.is_empty() || !matches!(info.sig.ret, Ty::Unit | Ty::Error) {
+        if !info.sig.params.is_empty() || !matches!(info.sig.ret, Ty::UNIT | Ty::ERROR) {
             let span = info.span;
             self.err(
                 Diagnostic::error("E0211", "`main` must take no parameters and return `()`")
@@ -183,8 +193,9 @@ impl Checker<'_> {
         self.t.main_fn = Some(id);
     }
 
-    fn check_fn(&mut self, id: FnId, f: &FnDecl) {
+    fn check_fn(&mut self, id: FnId) {
         let info = self.t.fns[id.0 as usize].clone();
+        let f = info.source.decl(self.m);
         self.ret_ty = info.sig.ret;
         let mut scope = HashMap::new();
         for local in &info.params {
@@ -201,22 +212,24 @@ impl Checker<'_> {
     /// Checks that a value of type `found` can be used where `expected` is
     /// required, reporting E0202 if not. `Never` and `Error` fit anywhere.
     fn coerce(&mut self, found: Ty, expected: Ty, span: Span) -> bool {
-        if found == expected || matches!(found, Ty::Never | Ty::Error) || expected == Ty::Error {
+        if found == expected || matches!(found, Ty::NEVER | Ty::ERROR) || expected == Ty::ERROR {
             return true;
         }
-        self.err(Diagnostic::error("E0202", "mismatched types").primary(
-            span,
-            format!("expected `{}`, found `{}`", expected.name(), found.name()),
-        ));
+        let msg = format!(
+            "expected `{}`, found `{}`",
+            self.ty_name(expected),
+            self.ty_name(found)
+        );
+        self.err(Diagnostic::error("E0202", "mismatched types").primary(span, msg));
         false
     }
 
     /// Joins two branch/break types. `Never` and `Error` are absorbed by the
     /// other side; two concrete types must agree (E0202 at `span` otherwise).
     fn join(&mut self, cur: Ty, new: Ty, span: Span) -> Ty {
-        if matches!(cur, Ty::Never | Ty::Error) {
+        if matches!(cur, Ty::NEVER | Ty::ERROR) {
             new
-        } else if matches!(new, Ty::Never | Ty::Error) {
+        } else if matches!(new, Ty::NEVER | Ty::ERROR) {
             cur
         } else {
             self.coerce(new, cur, span);
@@ -257,7 +270,7 @@ impl Checker<'_> {
         for stmt in &b.stmts {
             match stmt {
                 Stmt::Let {
-                    name,
+                    pat,
                     mutable,
                     ty,
                     init,
@@ -273,15 +286,13 @@ impl Checker<'_> {
                         }
                         None => init_ty,
                     };
-                    if init_ty == Ty::Never {
+                    if init_ty == Ty::NEVER {
                         diverges = true;
                     }
-                    let local = self.new_local(*name, local_ty, *mutable);
-                    self.t.let_local.insert(*init, local);
-                    self.scopes.last_mut().unwrap().insert(name.sym, local);
+                    self.bind_pat(*pat, local_ty, *mutable);
                 }
                 Stmt::Expr(e) => {
-                    if self.expr(*e) == Ty::Never {
+                    if self.expr(*e) == Ty::NEVER {
                         diverges = true;
                     }
                 }
@@ -289,13 +300,27 @@ impl Checker<'_> {
         }
         let ty = match b.tail {
             Some(t) => self.expr(t),
-            None if diverges => Ty::Never,
-            None => Ty::Unit,
+            None if diverges => Ty::NEVER,
+            None => Ty::UNIT,
         };
         self.scopes.pop();
         ty
     }
 
+    /// Checks an irrefutable pattern against `ty` and brings its bindings
+    /// into the innermost scope.
+    fn bind_pat(&mut self, p: PatId, ty: Ty, mutable: bool) {
+        self.t.pat_ty[p.0 as usize] = ty;
+        match &self.m.pat(p).kind {
+            PatKind::Wild => {}
+            PatKind::Binding(name) => {
+                let local = self.new_local(*name, ty, mutable);
+                self.t.pat_local.insert(p, local);
+                self.scopes.last_mut().unwrap().insert(name.sym, local);
+            }
+        }
+    }
+
     fn expr(&mut self, e: ExprId) -> Ty {
         let ty = self.expr_inner(e);
         self.t.expr_ty[e.0 as usize] = ty;
@@ -308,7 +333,7 @@ impl Checker<'_> {
             Diagnostic::error("E0299", format!("{what} are not supported yet"))
                 .primary(span, "not supported in this version of ferro"),
         );
-        Ty::Error
+        Ty::ERROR
     }
 
     fn expr_inner(&mut self, e: ExprId) -> Ty {
@@ -321,36 +346,37 @@ impl Checker<'_> {
                             .primary(span, format!("the maximum is {}", i64::MAX)),
                     );
                 }
-                Ty::Int
+                Ty::INT
             }
             ExprKind::Float(_) => self.unsupported(e, "float values"),
             ExprKind::Char(_) => self.unsupported(e, "char values"),
             ExprKind::Str(_) => self.unsupported(e, "string values outside of `println`"),
-            ExprKind::Bool(_) => Ty::Bool,
-            ExprKind::Unit => Ty::Unit,
+            ExprKind::Bool(_) => Ty::BOOL,
+            ExprKind::Unit => Ty::UNIT,
             ExprKind::Name(sym) => self.name_expr(e, *sym),
             ExprKind::Unary(op, a) => match op {
                 UnOp::Neg => {
-                    self.expect(*a, Ty::Int);
-                    Ty::Int
+                    self.expect(*a, Ty::INT);
+                    Ty::INT
                 }
                 UnOp::Not => {
                     let ty = self.expr(*a);
-                    if !matches!(ty, Ty::Int | Ty::Bool | Ty::Error | Ty::Never) {
-                        self.err(Diagnostic::error("E0202", "mismatched types").primary(
-                            self.span(*a),
-                            format!("expected `i64` or `bool`, found `{}`", ty.name()),
-                        ));
-                        return Ty::Error;
+                    if !matches!(ty, Ty::INT | Ty::BOOL | Ty::ERROR | Ty::NEVER) {
+                        let msg = format!("expected `i64` or `bool`, found `{}`", self.ty_name(ty));
+                        self.err(
+                            Diagnostic::error("E0202", "mismatched types")
+                                .primary(self.span(*a), msg),
+                        );
+                        return Ty::ERROR;
                     }
-                    if ty == Ty::Never { Ty::Bool } else { ty }
+                    if ty == Ty::NEVER { Ty::BOOL } else { ty }
                 }
             },
             ExprKind::Binary(op, a, b) => self.binary(*op, *a, *b),
             ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
             ExprKind::Call(callee, args) => self.call(e, *callee, args),
             ExprKind::If(cond, then, els) => {
-                self.expect(*cond, Ty::Bool);
+                self.expect(*cond, Ty::BOOL);
                 let then_ty = self.block(then);
                 match els {
                     Some(els) => {
@@ -360,21 +386,21 @@ impl Checker<'_> {
                     }
                     None => {
                         let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
-                        self.coerce(then_ty, Ty::Unit, span);
-                        Ty::Unit
+                        self.coerce(then_ty, Ty::UNIT, span);
+                        Ty::UNIT
                     }
                 }
             }
             ExprKind::While(cond, body) => {
-                self.expect(*cond, Ty::Bool);
+                self.expect(*cond, Ty::BOOL);
                 self.loops.push(LoopCx {
                     kind: LoopKind::While,
                     break_ty: None,
                 });
                 let ty = self.block(body);
                 self.loops.pop();
-                self.coerce(ty, Ty::Unit, body.span);
-                Ty::Unit
+                self.coerce(ty, Ty::UNIT, body.span);
+                Ty::UNIT
             }
             ExprKind::Loop(body) => {
                 self.loops.push(LoopCx {
@@ -383,17 +409,17 @@ impl Checker<'_> {
                 });
                 let ty = self.block(body);
                 let cx = self.loops.pop().unwrap();
-                self.coerce(ty, Ty::Unit, body.span);
-                cx.break_ty.unwrap_or(Ty::Never)
+                self.coerce(ty, Ty::UNIT, body.span);
+                cx.break_ty.unwrap_or(Ty::NEVER)
             }
             ExprKind::Block(b) => self.block(b),
             ExprKind::Break(value) => {
-                let value_ty = value.map(|v| self.expr(v)).unwrap_or(Ty::Unit);
+                let value_ty = value.map(|v| self.expr(v)).unwrap_or(Ty::UNIT);
                 let Some(cx) = self.loops.last() else {
                     self.err(
                         Diagnostic::error("E0209", "`break` outside of a loop").primary(span, ""),
                     );
-                    return Ty::Never;
+                    return Ty::NEVER;
                 };
                 if value.is_some() && cx.kind == LoopKind::While {
                     self.err(
@@ -403,14 +429,14 @@ impl Checker<'_> {
                         )
                         .primary(span, "cannot break with a value from `while`"),
                     );
-                    return Ty::Never;
+                    return Ty::NEVER;
                 }
-                let cur = cx.break_ty.unwrap_or(Ty::Never);
+                let cur = cx.break_ty.unwrap_or(Ty::NEVER);
                 let joined = self.join(cur, value_ty, span);
-                if !matches!(joined, Ty::Never | Ty::Error) {
+                if !matches!(joined, Ty::NEVER | Ty::ERROR) {
                     self.loops.last_mut().unwrap().break_ty = Some(joined);
                 }
-                Ty::Never
+                Ty::NEVER
             }
             ExprKind::Continue => {
                 if self.loops.is_empty() {
@@ -419,15 +445,15 @@ impl Checker<'_> {
                             .primary(span, ""),
                     );
                 }
-                Ty::Never
+                Ty::NEVER
             }
             ExprKind::Return(value) => {
-                let ty = value.map(|v| self.expr(v)).unwrap_or(Ty::Unit);
+                let ty = value.map(|v| self.expr(v)).unwrap_or(Ty::UNIT);
                 let span = value.map(|v| self.span(v)).unwrap_or(span);
                 self.coerce(ty, self.ret_ty, span);
-                Ty::Never
+                Ty::NEVER
             }
-            ExprKind::Error => Ty::Error,
+            ExprKind::Error => Ty::ERROR,
         }
     }
 
@@ -448,12 +474,12 @@ impl Checker<'_> {
                         .primary(span, "")
                         .hint("did you mean to call it?"),
                 );
-                Ty::Error
+                Ty::ERROR
             }
             None => {
                 let msg = format!("cannot find value `{}` in this scope", self.name(sym));
                 self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
-                Ty::Error
+                Ty::ERROR
             }
         }
     }
@@ -462,25 +488,25 @@ impl Checker<'_> {
         use BinOp::*;
         match op {
             Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor | Shl | Shr => {
-                self.expect(a, Ty::Int);
-                self.expect(b, Ty::Int);
-                Ty::Int
+                self.expect(a, Ty::INT);
+                self.expect(b, Ty::INT);
+                Ty::INT
             }
             And | Or => {
-                self.expect(a, Ty::Bool);
-                self.expect(b, Ty::Bool);
-                Ty::Bool
+                self.expect(a, Ty::BOOL);
+                self.expect(b, Ty::BOOL);
+                Ty::BOOL
             }
             Eq | Ne => {
                 let lt = self.expr(a);
-                let lt = if lt == Ty::Never { Ty::Error } else { lt };
+                let lt = if lt == Ty::NEVER { Ty::ERROR } else { lt };
                 self.expect(b, lt);
-                Ty::Bool
+                Ty::BOOL
             }
             Lt | Le | Gt | Ge => {
-                self.expect(a, Ty::Int);
-                self.expect(b, Ty::Int);
-                Ty::Bool
+                self.expect(a, Ty::INT);
+                self.expect(b, Ty::INT);
+                Ty::BOOL
             }
         }
     }
@@ -493,7 +519,7 @@ impl Checker<'_> {
                 Diagnostic::error("E0213", "invalid left-hand side of assignment")
                     .primary(lhs_span, "cannot assign to this expression"),
             );
-            return Ty::Unit;
+            return Ty::UNIT;
         };
         let lhs_ty = self.name_expr(lhs, sym);
         self.t.expr_ty[lhs.0 as usize] = lhs_ty;
@@ -512,14 +538,14 @@ impl Checker<'_> {
         match op {
             Some(_) => {
                 let span = lhs_span;
-                self.coerce(lhs_ty, Ty::Int, span);
-                self.expect(rhs, Ty::Int);
+                self.coerce(lhs_ty, Ty::INT, span);
+                self.expect(rhs, Ty::INT);
             }
             None => {
                 self.expect(rhs, lhs_ty);
             }
         }
-        Ty::Unit
+        Ty::UNIT
     }
 
     fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId]) -> Ty {
@@ -531,9 +557,9 @@ impl Checker<'_> {
             self.err(
                 Diagnostic::error("E0214", "this expression cannot be called").primary(span, ""),
             );
-            return Ty::Error;
+            return Ty::ERROR;
         };
-        self.t.expr_ty[callee.0 as usize] = Ty::Unit;
+        self.t.expr_ty[callee.0 as usize] = Ty::UNIT;
         match self.lookup(sym) {
             None => {
                 for a in args {
@@ -541,7 +567,7 @@ impl Checker<'_> {
                 }
                 let msg = format!("cannot find function `{}` in this scope", self.name(sym));
                 self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
-                Ty::Error
+                Ty::ERROR
             }
             Some(Res::Local(_)) => {
                 for a in args {
@@ -549,7 +575,7 @@ impl Checker<'_> {
                 }
                 let msg = format!("`{}` is a variable, not a function", self.name(sym));
                 self.err(Diagnostic::error("E0214", msg).primary(span, "not a function"));
-                Ty::Error
+                Ty::ERROR
             }
             Some(Res::Fn(id)) => {
                 self.t.res.insert(callee, Res::Fn(id));
@@ -602,12 +628,12 @@ impl Checker<'_> {
                 .primary(call_span, ""),
             );
             return if b == Builtin::Panic {
-                Ty::Never
+                Ty::NEVER
             } else {
-                Ty::Unit
+                Ty::UNIT
             };
         };
-        self.t.expr_ty[args[0].0 as usize] = Ty::Unit;
+        self.t.expr_ty[args[0].0 as usize] = Ty::UNIT;
         let fmt_span = self.span(args[0]);
         if b == Builtin::Panic {
             for a in &args[1..] {
@@ -619,7 +645,7 @@ impl Checker<'_> {
                         .primary(call_span, ""),
                 );
             }
-            return Ty::Never;
+            return Ty::NEVER;
         }
         let pieces = match parse_format(&lit) {
             Ok(p) => p,
@@ -631,7 +657,7 @@ impl Checker<'_> {
                     Diagnostic::error("E0216", format!("invalid format string: {msg}"))
                         .primary(fmt_span, ""),
                 );
-                return Ty::Unit;
+                return Ty::UNIT;
             }
         };
         let placeholders = pieces.iter().filter(|p| **p == FmtPiece::Arg).count();
@@ -646,13 +672,13 @@ impl Checker<'_> {
         }
         for a in &args[1..] {
             let ty = self.expr(*a);
-            if ty == Ty::Unit {
+            if ty == Ty::UNIT {
                 let span = self.span(*a);
                 self.err(Diagnostic::error("E0218", "`()` cannot be formatted").primary(span, ""));
             }
         }
         self.t.fmt.insert(call, pieces);
-        Ty::Unit
+        Ty::UNIT
     }
 }
 
@@ -694,6 +720,20 @@ mod tests {
         );
         ok("fn main() { println(\"{{}} {} {:?}\", 1 == 2, !5) }");
         ok("fn f(x: int) -> int { if x < 0 { return 0 }\n x }\nfn main() {}");
+        ok("fn main() { let _ = 1\n let _ = 2 }");
+    }
+
+    #[test]
+    fn fn_ids_follow_declaration_order() {
+        let file = SourceFile::new("t.fe", "fn a() {}\nfn main() { a() }\nfn b() {}");
+        let mut interner = Interner::new();
+        let mut diags = Diagnostics::new();
+        let m = parse(&file, &mut interner, &mut diags);
+        let t = check(&m, &interner, &mut diags);
+        let names: Vec<&str> = t.fns.iter().map(|f| interner.get(f.name)).collect();
+        assert_eq!(names, ["a", "main", "b"]);
+        assert_eq!(t.main_fn, Some(FnId(1)));
+        assert_eq!(t.fns[2].source, FnSource::Item(2));
     }
 
     #[test]
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 7d486fc..61690ac 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -8,5 +8,5 @@ mod ty;
 
 pub use check::{check, check_with};
 pub use format::FmtPiece;
-pub use tables::{Builtin, FnId, FnInfo, FnSig, LocalId, LocalInfo, Res, Tables};
-pub use ty::Ty;
+pub use tables::{Builtin, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Res, Tables};
+pub use ty::{Ty, TyCtx, TyKind};
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index 565b0bb..b799c86 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -2,19 +2,36 @@ use std::collections::HashMap;
 
 use ferro_diag::Span;
 use ferro_syntax::Symbol;
-use ferro_syntax::ast::ExprId;
+use ferro_syntax::ast::{ExprId, FnDecl, Item, Module, PatId};
 
-use crate::{FmtPiece, Ty};
+use crate::{FmtPiece, Ty, TyCtx};
 
 /// Index into `Tables::locals`. Unique across the whole module.
 #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
 pub struct LocalId(pub u32);
 
-/// Index into `Tables::fns`; equal to the function's position among the
-/// module's `fn` items.
+/// Index into `Tables::fns`. Independent of item order: later stages must
+/// go through `FnInfo::source` to find a function's declaration.
 #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
 pub struct FnId(pub u32);
 
+/// Where a function is declared in the AST.
+#[derive(Clone, Copy, Debug, PartialEq, Eq)]
+pub enum FnSource {
+    /// A top-level `fn`; the index is into `Module::items`.
+    Item(usize),
+}
+
+impl FnSource {
+    pub fn decl(self, m: &Module) -> &FnDecl {
+        match self {
+            FnSource::Item(i) => match &m.items[i] {
+                Item::Fn(f) => f,
+            },
+        }
+    }
+}
+
 #[derive(Clone, Copy, Debug, PartialEq, Eq)]
 pub enum Builtin {
     Print,
@@ -51,21 +68,23 @@ pub struct FnInfo {
     pub sig: FnSig,
     /// One local per parameter, in order.
     pub params: Vec<LocalId>,
-    /// Index into `Module::items`.
-    pub item: usize,
+    pub source: FnSource,
     pub span: Span,
 }
 
 #[derive(Debug, Default)]
 pub struct Tables {
+    pub tcx: TyCtx,
     pub fns: Vec<FnInfo>,
     pub locals: Vec<LocalInfo>,
     /// Type of every expression, indexed by `ExprId`.
     pub expr_ty: Vec<Ty>,
     /// Resolution of every `Name` expression.
     pub res: HashMap<ExprId, Res>,
-    /// The local introduced by each `let`/`var`, keyed by its initializer.
-    pub let_local: HashMap<ExprId, LocalId>,
+    /// Type of every pattern, indexed by `PatId`.
+    pub pat_ty: Vec<Ty>,
+    /// The local introduced by each binding pattern.
+    pub pat_local: HashMap<PatId, LocalId>,
     /// Parsed format string of each `print`/`println`/`eprintln` call, keyed by the call.
     pub fmt: HashMap<ExprId, Vec<FmtPiece>>,
     pub main_fn: Option<FnId>,
@@ -76,7 +95,15 @@ impl Tables {
         self.expr_ty[e.0 as usize]
     }
 
+    pub fn pat_ty(&self, p: PatId) -> Ty {
+        self.pat_ty[p.0 as usize]
+    }
+
     pub fn local(&self, id: LocalId) -> &LocalInfo {
         &self.locals[id.0 as usize]
     }
+
+    pub fn fn_info(&self, id: FnId) -> &FnInfo {
+        &self.fns[id.0 as usize]
+    }
 }
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index 93fe589..c2313df 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -1,8 +1,19 @@
-/// Semantic types. `Never` is the type of `return`, `break`, `continue` and
-/// `panic(...)`; it coerces to every type. `Error` marks an expression whose
-/// type could not be determined (an error was already reported).
-#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
-pub enum Ty {
+//! Interned semantic types. A `Ty` is a small copyable id into a `TyCtx`;
+//! two types are equal exactly when their ids are equal.
+
+use std::collections::HashMap;
+
+/// An interned type. Compare with `==`; look up its structure with
+/// `TyCtx::kind`.
+#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
+pub struct Ty(pub u32);
+
+/// The structure of a type. `Never` is the type of `return`, `break`,
+/// `continue` and `panic(...)`; it coerces to every type. `Error` marks an
+/// expression whose type could not be determined (an error was already
+/// reported).
+#[derive(Clone, Debug, PartialEq, Eq, Hash)]
+pub enum TyKind {
     Int,
     Bool,
     Unit,
@@ -11,13 +22,84 @@ pub enum Ty {
 }
 
 impl Ty {
-    pub fn name(self) -> &'static str {
-        match self {
-            Ty::Int => "i64",
-            Ty::Bool => "bool",
-            Ty::Unit => "()",
-            Ty::Never => "!",
-            Ty::Error => "{error}",
+    pub const INT: Ty = Ty(0);
+    pub const BOOL: Ty = Ty(1);
+    pub const UNIT: Ty = Ty(2);
+    pub const NEVER: Ty = Ty(3);
+    pub const ERROR: Ty = Ty(4);
+}
+
+/// Owns every type in a program. `TyCtx::new` pre-interns the primitive
+/// types at the fixed ids of the `Ty::*` constants.
+#[derive(Clone, Debug)]
+pub struct TyCtx {
+    kinds: Vec<TyKind>,
+    map: HashMap<TyKind, Ty>,
+}
+
+impl Default for TyCtx {
+    fn default() -> Self {
+        TyCtx::new()
+    }
+}
+
+impl TyCtx {
+    pub fn new() -> TyCtx {
+        let mut tcx = TyCtx {
+            kinds: vec![],
+            map: HashMap::new(),
+        };
+        for kind in [
+            TyKind::Int,
+            TyKind::Bool,
+            TyKind::Unit,
+            TyKind::Never,
+            TyKind::Error,
+        ] {
+            tcx.intern(kind);
+        }
+        tcx
+    }
+
+    pub fn intern(&mut self, kind: TyKind) -> Ty {
+        if let Some(&ty) = self.map.get(&kind) {
+            return ty;
         }
+        let ty = Ty(self.kinds.len() as u32);
+        self.kinds.push(kind.clone());
+        self.map.insert(kind, ty);
+        ty
+    }
+
+    pub fn kind(&self, ty: Ty) -> &TyKind {
+        &self.kinds[ty.0 as usize]
+    }
+
+    /// The type as written in error messages, e.g. `i64`.
+    pub fn display(&self, ty: Ty) -> String {
+        match self.kind(ty) {
+            TyKind::Int => "i64".into(),
+            TyKind::Bool => "bool".into(),
+            TyKind::Unit => "()".into(),
+            TyKind::Never => "!".into(),
+            TyKind::Error => "{error}".into(),
+        }
+    }
+}
+
+#[cfg(test)]
+mod tests {
+    use super::*;
+
+    #[test]
+    fn primitives_have_fixed_ids() {
+        let mut tcx = TyCtx::new();
+        assert_eq!(tcx.intern(TyKind::Int), Ty::INT);
+        assert_eq!(tcx.intern(TyKind::Bool), Ty::BOOL);
+        assert_eq!(tcx.intern(TyKind::Unit), Ty::UNIT);
+        assert_eq!(tcx.intern(TyKind::Never), Ty::NEVER);
+        assert_eq!(tcx.intern(TyKind::Error), Ty::ERROR);
+        assert_eq!(tcx.display(Ty::INT), "i64");
+        assert_eq!(tcx.display(Ty::UNIT), "()");
     }
 }
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index 6672d35..3ae3ae4 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -1,6 +1,6 @@
-//! The abstract syntax tree. Expressions live in an arena inside `Module`
-//! and are referred to by `ExprId`, so later stages can attach information
-//! (types, resolutions) in side tables indexed by `ExprId`.
+//! The abstract syntax tree. Expressions and patterns live in arenas inside
+//! `Module` and are referred to by `ExprId` / `PatId`, so later stages can
+//! attach information (types, resolutions) in side tables indexed by id.
 
 use ferro_diag::Span;
 
@@ -9,10 +9,14 @@ use crate::Symbol;
 #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
 pub struct ExprId(pub u32);
 
+#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
+pub struct PatId(pub u32);
+
 #[derive(Debug, Default)]
 pub struct Module {
     pub items: Vec<Item>,
     pub exprs: Vec<Expr>,
+    pub pats: Vec<Pat>,
 }
 
 impl Module {
@@ -25,6 +29,16 @@ impl Module {
         self.exprs.push(Expr { kind, span });
         id
     }
+
+    pub fn pat(&self, id: PatId) -> &Pat {
+        &self.pats[id.0 as usize]
+    }
+
+    pub fn alloc_pat(&mut self, kind: PatKind, span: Span) -> PatId {
+        let id = PatId(self.pats.len() as u32);
+        self.pats.push(Pat { kind, span });
+        id
+    }
 }
 
 #[derive(Clone, Copy, Debug, PartialEq, Eq)]
@@ -75,8 +89,10 @@ pub struct Block {
 
 #[derive(Debug)]
 pub enum Stmt {
+    /// `let pat = init` or `var pat = init` (`mutable`: every binding in
+    /// `pat` is mutable).
     Let {
-        name: Ident,
+        pat: PatId,
         mutable: bool,
         ty: Option<TypeExpr>,
         init: ExprId,
@@ -85,6 +101,20 @@ pub enum Stmt {
     Expr(ExprId),
 }
 
+#[derive(Debug)]
+pub struct Pat {
+    pub kind: PatKind,
+    pub span: Span,
+}
+
+#[derive(Debug)]
+pub enum PatKind {
+    /// `_`
+    Wild,
+    /// A name that binds the matched value.
+    Binding(Ident),
+}
+
 #[derive(Debug)]
 pub struct Expr {
     pub kind: ExprKind,
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index 476b7b5..ed22616 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -72,7 +72,7 @@ impl Dumper<'_> {
     fn stmt(&self, s: &Stmt) -> String {
         match s {
             Stmt::Let {
-                name,
+                pat,
                 mutable,
                 ty,
                 init,
@@ -83,12 +83,19 @@ impl Dumper<'_> {
                     .as_ref()
                     .map(|t| format!(": {}", self.ty(t)))
                     .unwrap_or_default();
-                format!("({kw} {}{ty} {})", self.name(name.sym), self.expr(*init))
+                format!("({kw} {}{ty} {})", self.pat(*pat), self.expr(*init))
             }
             Stmt::Expr(e) => format!("{};", self.expr(*e)),
         }
     }
 
+    fn pat(&self, id: PatId) -> String {
+        match &self.m.pat(id).kind {
+            PatKind::Wild => "_".to_string(),
+            PatKind::Binding(name) => self.name(name.sym).to_string(),
+        }
+    }
+
     fn expr(&self, id: ExprId) -> String {
         match &self.m.expr(id).kind {
             ExprKind::Int(v) => v.to_string(),
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index 76ce183..0d50624 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -6,19 +6,21 @@
 
 use ferro_diag::{Diagnostic, Diagnostics, SourceFile, Span};
 
-use crate::Interner;
 use crate::ast::*;
 use crate::lexer::lex;
 use crate::token::{Token, TokenKind};
+use crate::{Interner, Symbol};
 
 /// Lex and parse a whole file.
 pub fn parse(file: &SourceFile, interner: &mut Interner, diags: &mut Diagnostics) -> Module {
     let tokens = lex(&file.text, interner, diags);
+    let underscore = interner.intern("_");
     Parser {
         tokens,
         pos: 0,
         module: Module::default(),
         diags,
+        underscore,
     }
     .parse_module()
 }
@@ -28,6 +30,8 @@ struct Parser<'a> {
     pos: usize,
     module: Module,
     diags: &'a mut Diagnostics,
+    /// The symbol for `_`, which is a wildcard pattern rather than a name.
+    underscore: Symbol,
 }
 
 impl Parser<'_> {
@@ -286,7 +290,7 @@ impl Parser<'_> {
     fn parse_let(&mut self) -> Option<Stmt> {
         let kw = self.bump();
         let mutable = kw.kind == TokenKind::Var;
-        let name = self.expect_ident("a variable name")?;
+        let pat = self.parse_pattern()?;
         let ty = if self.eat(&TokenKind::Colon) {
             Some(self.parse_type()?)
         } else {
@@ -306,7 +310,7 @@ impl Parser<'_> {
         }
         let span = kw.span.to(self.span_of(init));
         Some(Stmt::Let {
-            name,
+            pat,
             mutable,
             ty,
             init,
@@ -314,6 +318,27 @@ impl Parser<'_> {
         })
     }
 
+    // ----- patterns ------------------------------------------------------
+
+    fn parse_pattern(&mut self) -> Option<PatId> {
+        let span = self.peek_span();
+        match *self.peek() {
+            TokenKind::Ident(sym) => {
+                self.bump();
+                let kind = if sym == self.underscore {
+                    PatKind::Wild
+                } else {
+                    PatKind::Binding(Ident { sym, span })
+                };
+                Some(self.module.alloc_pat(kind, span))
+            }
+            _ => {
+                self.error_expected("a pattern");
+                None
+            }
+        }
+    }
+
     // ----- expressions ---------------------------------------------------
 
     fn parse_expr(&mut self) -> Option<ExprId> {
@@ -593,6 +618,7 @@ mod tests {
         assert_eq!(body("f()\ng()"), "(block (call f); => (call g))");
         assert_eq!(body("return\n"), "(block => (return))");
         assert_eq!(body("()"), "(block => ())");
+        assert_eq!(body("let _ = f()"), "(block (let _ (call f)))");
     }
 
     #[test]
```

Modify `crates/ferro_tests/tests/harness.rs`:

```diff
diff --git a/crates/ferro_tests/tests/harness.rs b/crates/ferro_tests/tests/harness.rs
index 9a2acdb..043fede 100644
--- a/crates/ferro_tests/tests/harness.rs
+++ b/crates/ferro_tests/tests/harness.rs
@@ -107,53 +107,68 @@ fn parse_errors(src: &str) -> Vec<(String, usize)> {
     errors
 }
 
-fn run_all(sanitize: bool, cc: Option<String>) {
-    let mut failures = vec![];
-    let out_dir = ferro_driver::temp_dir("ferro-tests").unwrap();
-    for path in fe_files("tests/run") {
-        let file = load(&path);
-        let expect = parse_expect(&file.text);
-        let exe = out_dir.join(path.file_stem().unwrap());
-        let opts = BuildOptions {
-            sanitize,
-            release: expect.release,
-            cc: cc.clone(),
-        };
-        match ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
-            Ok(()) => {}
-            Err(BuildError::Compile(d)) => {
-                failures.push(format!(
-                    "{}: failed to compile:\n{}",
-                    file.name,
-                    ferro_driver::render_diagnostics(&d, &file)
-                ));
-                continue;
-            }
-            Err(e) => {
-                failures.push(format!("{}: build error: {e:?}", file.name));
-                continue;
-            }
-        }
-        let output = Command::new(&exe).output().unwrap();
-        let stdout = String::from_utf8_lossy(&output.stdout);
-        let code = output.status.code().unwrap_or(-1);
-        let stderr = String::from_utf8_lossy(&output.stderr);
-        let mut lines = stderr.lines();
-        let stderr_ok = expect
-            .stderr
-            .iter()
-            .all(|want| lines.any(|l| l == want.as_str()));
-        if stdout != expect.stdout || code != expect.exit || !stderr_ok {
-            failures.push(format!(
-                "{}: expected exit {} and stdout:\n{}\nand stderr lines {:?}\ngot exit {code} and stdout:\n{stdout}\nstderr:\n{stderr}",
+/// Builds and runs one `tests/run` program; `Err` describes the failure.
+fn run_one(path: &Path, out_dir: &Path, sanitize: bool, cc: &Option<String>) -> Result<(), String> {
+    let file = load(path);
+    let expect = parse_expect(&file.text);
+    let exe = out_dir.join(path.file_stem().unwrap());
+    let opts = BuildOptions {
+        sanitize,
+        release: expect.release,
+        cc: cc.clone(),
+    };
+    match ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
+        Ok(()) => {}
+        Err(BuildError::Compile(d)) => {
+            return Err(format!(
+                "{}: failed to compile:\n{}",
                 file.name,
-                expect.exit,
-                expect.stdout,
-                expect.stderr
+                ferro_driver::render_diagnostics(&d, &file)
             ));
         }
+        Err(e) => return Err(format!("{}: build error: {e:?}", file.name)),
     }
+    let output = Command::new(&exe).output().unwrap();
+    let stdout = String::from_utf8_lossy(&output.stdout);
+    let code = output.status.code().unwrap_or(-1);
+    let stderr = String::from_utf8_lossy(&output.stderr);
+    let mut lines = stderr.lines();
+    let stderr_ok = expect
+        .stderr
+        .iter()
+        .all(|want| lines.any(|l| l == want.as_str()));
+    if stdout != expect.stdout || code != expect.exit || !stderr_ok {
+        return Err(format!(
+            "{}: expected exit {} and stdout:\n{}\nand stderr lines {:?}\ngot exit {code} and stdout:\n{stdout}\nstderr:\n{stderr}",
+            file.name, expect.exit, expect.stdout, expect.stderr
+        ));
+    }
+    Ok(())
+}
+
+/// Runs every `tests/run` program, several at a time.
+fn run_all(sanitize: bool, cc: Option<String>) {
+    let out_dir = ferro_driver::temp_dir("ferro-tests").unwrap();
+    let files = fe_files("tests/run");
+    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
+    let next = std::sync::atomic::AtomicUsize::new(0);
+    let failures = std::sync::Mutex::new(vec![]);
+    std::thread::scope(|scope| {
+        for _ in 0..workers {
+            scope.spawn(|| {
+                loop {
+                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
+                    let Some(path) = files.get(i) else { break };
+                    if let Err(e) = run_one(path, &out_dir, sanitize, &cc) {
+                        failures.lock().unwrap().push(e);
+                    }
+                }
+            });
+        }
+    });
     let _ = std::fs::remove_dir_all(&out_dir);
+    let mut failures = failures.into_inner().unwrap();
+    failures.sort();
     assert!(
         failures.is_empty(),
         "{} run test(s) failed:\n\n{}",
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: every test passes, including `wildcard_read.fe` and the validator unit tests, with no clippy warnings or formatting changes. The harness finishes in a few seconds instead of tens of seconds.

- [ ] **Step 5: Update the language documentation**

Document `let _` in the variables chapter.

Modify `docs/language/02-values-and-variables.md`:

````diff
diff --git a/docs/language/02-values-and-variables.md b/docs/language/02-values-and-variables.md
index 686e360..db80aaf 100644
--- a/docs/language/02-values-and-variables.md
+++ b/docs/language/02-values-and-variables.md
@@ -32,6 +32,16 @@ let done: bool = false
 
 Every variable must be initialized when it is declared.
 
+### Discarding a value with `_`
+
+`let _ = expr` evaluates `expr` and throws the result away without creating a variable. Use it to call a function only for its side effects and make it clear that the result is ignored on purpose:
+
+```ferro
+let _ = compute()
+```
+
+`_` is not a variable: you can't read it, and you can write `let _ = ...` as many times as you like. The left side of `let` is a *pattern*; `_` and a plain name are the two simplest patterns. More pattern forms come with tuples, structs and `match`.
+
 ## Assignment
 
 `=` and the compound forms `+=`, `-=`, `*=`, `/=` and `%=` work only on `var` bindings. An assignment is an expression of type `()`.
````

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "refactor: interned types, FnId decoupled from items, let patterns, FIR validator"
```

---

### Task 2: Numeric types: every integer width, `f32`/`f64`, `char`, literal inference, `as_` conversions

Adds the scalar types of spec §2.4 and the operations on them.

- **Types:** `i8 i16 i32 i64 u8 u16 u32 u64` (`int`/`uint` are aliases), `f32`, `f64`, `char`.
- **Bidirectional literals:** expression checking takes an optional expected type (`expr_with(e, Option<Ty>)`). An integer literal takes the expected integer type (or `i64`) and is range-checked (E0205). A float literal takes the expected float type (or `f64`). In a binary operation with a literal on the left (`1 + x`), the right side is checked first so the literal can take its type.
- **Conversions:** `x.as_T()` for any two numeric types and `char`↔integers, parsed as a method call. Disallowed pairs report E0226. Float to int saturates.
- **Operators per type:** E0219 for operators that don't apply (`true + true`, `-x` on unsigned, bit operators on floats).
- **Runtime:** checked arithmetic is generated per width by macros (`ferro_add_u8`, `ferro_shl_i32`, ...). Release mode wraps. Floats print like Rust: shortest round-trip, and `{:?}` uses scientific notation below 1e-4 or from 1e16 up. `char` prints as UTF-8, with Rust's escapes under `{:?}`.
- **Code layout:** expression checking moves from `check.rs` into the new `expr.rs`.

**Files:**
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_runtime/c/ferro_rt.c`
- Modify: `crates/ferro_runtime/c/ferro_rt.h`
- Modify: `crates/ferro_sema/src/check.rs`
- Create: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/format.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Modify: `docs/language/01-lexical-structure.md`
- Modify: `docs/language/02-values-and-variables.md`
- Modify: `docs/language/03-expressions-and-operators.md`
- Modify: `docs/language/05-printing-panics-and-overflow.md`
- Modify: `docs/language/07-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/numeric_errors.fe`
- Test: `tests/run/chars.fe`
- Test: `tests/run/conversions.fe`
- Test: `tests/run/floats.fe`
- Test: `tests/run/integer_types.fe`
- Test: `tests/run/narrow_overflow.fe`
- Test: `tests/run/narrow_wrapping.fe`

**Interfaces:**
- Consumes: Task 1's `TyCtx`, `Tables`, `Operand`, the validator.
- Produces:
  - `IntTy::{I8..U64}` with `ALL`, `name()`, `bits()`, `signed()`, `min() -> i128`, `max() -> i128`; `FloatTy::{F32, F64}` with `name()`.
  - `TyKind::{Int(IntTy), Float(FloatTy), Bool, Char, Unit, Never, Error}`, with fixed ids `Ty::{I8, I16, I32, I64, U8, U16, U32, U64, F32, F64, BOOL, CHAR, UNIT, NEVER, ERROR}` (`Ty::I64` replaces `Ty::INT`).
  - `TyCtx::{int_ty(Ty) -> Option<IntTy>, is_int, is_float}`; `check::primitive_type(&str) -> Option<Ty>`.
  - Sema: `Checker::{expr_with(ExprId, Option<Ty>) -> Ty, expect(ExprId, Ty) -> Ty, expr(ExprId) -> Ty, coerce, join}` (in `expr.rs`/`check.rs`).
  - AST: `ExprKind::{MethodCall(ExprId, Ident, Vec<ExprId>), Field(ExprId, Ident), Char(char), Float(f64)}`.
  - `MethodRes::Cast(Ty)` in `Tables.method: HashMap<ExprId, MethodRes>`; `FmtPiece::Arg { debug: bool }`.
  - FIR: `Const::{Int(i128), Float(f64), Bool, Char(char), Unit}`, `Operand::Const(Const, Ty)`, `Rvalue::Cast(Operand, Ty)`.
  - Runtime: `ferro_{add,sub,mul,div,rem,shl,shr,neg}_{i8..u64}`, `ferro_f2i_{i8..u64}`, `ferro_write_{i64,u64,f64,f32,char,bool}`.
  - Error codes: E0205 (literal out of range for its type), E0219 (operator not applicable), E0224 (no such field), E0225 (no such method), E0226 (conversion not allowed).

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below. They exercise every width's arithmetic and overflow, float printing, chars, conversions, and the new errors.

Create `tests/fail/numeric_errors.fe`:

```ferro
fn main() {
    let a: u8 = 256 // error: E0205 @ 2
    let b: i32 = 1
    let c: i64 = 2
    let _ = b + c // error: E0202 @ 5
    let _ = -a // error: E0219 @ 6
    let _: f64 = 1 // error: E0202 @ 7
    let _ = 'a'.as_f64() // error: E0226 @ 8
    let _ = b.frobnicate() // error: E0225 @ 9
    let _ = true + true // error: E0219 @ 10
}
```

Create `tests/run/chars.fe`:

```ferro
fn main() {
    let c = 'A'
    let e = 'é'
    println("{} {} {:?}", c, e, c)
    println("{:?} {:?} {:?}", '\n', '\'', '\\')
    println("{}", c < 'a')
    println("{}", c.as_u32() + 1)
    println("{}", 98.as_u8().as_char())
    println("{}", '\u{1F600}'.as_u32())
}

// expect:
// A é 'A'
// '\n' '\'' '\\'
// true
// 66
// b
// 128512
```

Create `tests/run/conversions.fe`:

```ferro
// `as_T()` follows Rust's `as`: integers truncate or sign-extend, floats
// truncate toward zero and saturate, NaN becomes 0.
fn main() {
    let big: i64 = 300
    println("{} {}", big.as_u8(), big.as_i8())
    let neg: i32 = -1
    println("{} {}", neg.as_u32(), neg.as_u64())
    println("{} {} {}", 2.9.as_i64(), (-2.9).as_i64(), 1e10.as_i32())
    println("{} {}", (-5.0).as_u8(), (0.0 / 0.0).as_i32())
    let n: u8 = 7
    println("{} {}", n.as_f64() / 2.0, true.as_int() + 1)
    let x = 16777217.as_f32()
    println("{}", x)
}

// expect:
// 44 44
// 4294967295 18446744073709551615
// 2 -2 2147483647
// 0 0
// 3.5 2
// 16777216
```

Create `tests/run/floats.fe`:

```ferro
// Floats print like Rust: `{}` is positional, `{:?}` always shows a
// fractional part and switches to scientific notation for extremes.
fn main() {
    let a = 1.5
    let b: f64 = 2.0
    println("{} {} {}", a, b, a * b)
    println("{:?} {:?}", b, a)
    println("{}", 0.1 + 0.2)
    println("{} {:?}", 1e20, 1e20)
    println("{} {:?}", 0.0000001, 0.0000001)
    println("{} {}", 7.5 % 2.0, -0.0)
    let x: f32 = 0.1
    println("{} {:?}", x, x * 3.0)
    println("{}", 10.0 / 4.0 < 2.5)
    let inf = 1.0 / 0.0
    println("{} {} {}", inf, -inf, inf - inf)
}

// expect:
// 1.5 2 3
// 2.0 1.5
// 0.30000000000000004
// 100000000000000000000 1e20
// 0.0000001 1e-7
// 1.5 -0
// 0.1 0.3
// false
// inf -inf NaN
```

Create `tests/run/integer_types.fe`:

```ferro
// Every integer width, literals typed by context, wrapping-free arithmetic.
fn avg(a: u8, b: u8) -> u8 {
    (a / 2) + (b / 2) + (a % 2 + b % 2) / 2
}

fn main() {
    let a: i8 = -128
    let b: i16 = 32767
    let c: i32 = -2147483648
    let d: i64 = -9223372036854775808
    let e: u8 = 255
    let f: u16 = 65535
    let g: u32 = 4294967295
    let h: u64 = 18446744073709551615
    println("{} {} {} {}", a, b, c, d)
    println("{} {} {} {}", e, f, g, h)
    println("{}", avg(255, 253))
    let x: u32 = 7
    println("{} {} {}", x * 3, 100 - x, x << 4)
    let y: i16 = -300
    println("{} {} {}", y / 7, y % 7, y >> 2)
    println("{} {}", e & 15, e ^ 1)
    let big: uint = 1 << 63
    println("{}", big)
}

// expect:
// -128 32767 -2147483648 -9223372036854775808
// 255 65535 4294967295 18446744073709551615
// 254
// 21 93 112
// -42 -6 -75
// 15 254
// 9223372036854775808
```

Create `tests/run/narrow_overflow.fe`:

```ferro
fn main() {
    var x: u8 = 250
    x += 5
    println("{}", x)
    x += 1
    println("unreachable")
}

// expect:
// 255
// expect-exit: 101
// expect-stderr: panic at narrow_overflow.fe:5:5: attempt to add with overflow
```

Create `tests/run/narrow_wrapping.fe`:

```ferro
// mode: release
fn main() {
    var x: u8 = 250
    x += 10
    var y: i8 = 127
    y += 1
    var z: u32 = 0
    z -= 1
    println("{} {} {}", x, y, z)
}

// expect:
// 4 -128 4294967295
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: the new `tests/run` / `tests/fail` programs fail (`failed to compile`, or an `expected [...] got [...]` mismatch); existing tests still pass.

- [ ] **Step 3: Implement**

Apply the changes below. `crates/ferro_sema/src/expr.rs` is new: it takes the expression-checking half of `check.rs`, which the `check.rs` diff removes. The runtime header and source are rewritten.

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 9545158..3da3083 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -38,12 +38,57 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
 
 fn c_type(m: &FirModule, ty: Ty) -> &'static str {
     match m.tcx.kind(ty) {
-        TyKind::Int => "int64_t",
+        TyKind::Int(it) => int_c_type(*it),
+        TyKind::Float(FloatTy::F32) => "float",
+        TyKind::Float(FloatTy::F64) => "double",
         TyKind::Bool => "bool",
+        TyKind::Char => "uint32_t",
         TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit",
     }
 }
 
+fn int_c_type(it: IntTy) -> &'static str {
+    match it {
+        IntTy::I8 => "int8_t",
+        IntTy::I16 => "int16_t",
+        IntTy::I32 => "int32_t",
+        IntTy::I64 => "int64_t",
+        IntTy::U8 => "uint8_t",
+        IntTy::U16 => "uint16_t",
+        IntTy::U32 => "uint32_t",
+        IntTy::U64 => "uint64_t",
+    }
+}
+
+/// A C expression for an integer constant of type `it`.
+fn int_const(it: IntTy, v: i128) -> String {
+    match it {
+        IntTy::I64 if v == i64::MIN as i128 => "INT64_MIN".to_string(),
+        IntTy::I64 => format!("INT64_C({v})"),
+        IntTy::U64 => format!("UINT64_C({v})"),
+        IntTy::I32 if v == i32::MIN as i128 => "INT32_MIN".to_string(),
+        _ => format!("(({}){v})", int_c_type(it)),
+    }
+}
+
+/// A C expression for a float constant. `{:?}` prints the shortest
+/// representation that reads back as the same `f64`, e.g. `1.0` or `1e20`.
+fn float_const(ft: FloatTy, v: f64) -> String {
+    let lit = if v.is_infinite() {
+        if v > 0.0 {
+            "HUGE_VAL".to_string()
+        } else {
+            "(-HUGE_VAL)".to_string()
+        }
+    } else {
+        format!("{v:?}")
+    };
+    match ft {
+        FloatTy::F64 => lit,
+        FloatTy::F32 => format!("((float){lit})"),
+    }
+}
+
 fn signature(m: &FirModule, f: &FirFn) -> String {
     let params: Vec<String> = (1..=f.param_count)
         .map(|i| format!("{} _{i}", c_type(m, f.locals[i].ty)))
@@ -105,43 +150,102 @@ impl FnGen<'_> {
     fn operand(&self, op: &Operand) -> String {
         match op {
             Operand::Copy(p) => format!("_{}", p.local.0),
-            Operand::Const(Const::Int(i64::MIN)) => "INT64_MIN".to_string(),
-            Operand::Const(Const::Int(v)) => format!("INT64_C({v})"),
-            Operand::Const(Const::Bool(b)) => b.to_string(),
-            Operand::Const(Const::Unit) => "0".to_string(),
+            Operand::Const(c, ty) => match (c, self.m.tcx.kind(*ty)) {
+                (Const::Int(v), TyKind::Int(it)) => int_const(*it, *v),
+                (Const::Float(v), TyKind::Float(ft)) => float_const(*ft, *v),
+                (Const::Bool(b), _) => b.to_string(),
+                (Const::Char(c), _) => format!("UINT32_C({})", *c as u32),
+                (Const::Unit, _) => "0".to_string(),
+                (c, _) => panic!("constant {c:?} does not fit its type"),
+            },
+        }
+    }
+
+    fn ty(&self, op: &Operand) -> Ty {
+        self.f.operand_ty(op)
+    }
+
+    /// The `ferro_<op>_<suffix>` helper suffix for an integer type.
+    fn int_suffix(&self, ty: Ty) -> Option<&'static str> {
+        self.m.tcx.int_ty(ty).map(|it| it.name())
+    }
+
+    fn cast(&self, op: &Operand, to: Ty) -> String {
+        let from = self.ty(op);
+        let v = self.operand(op);
+        let to_c = c_type(self.m, to);
+        match (self.m.tcx.kind(from), self.m.tcx.kind(to)) {
+            // Rust's float -> int conversion saturates; C's is undefined
+            // out of range.
+            (TyKind::Float(_), TyKind::Int(it)) => format!("ferro_f2i_{}({v})", it.name()),
+            _ => format!("(({to_c}){v})"),
         }
     }
 
     fn rvalue(&self, rv: &Rvalue, span: Span) -> String {
         match rv {
             Rvalue::Use(op) => self.operand(op),
-            Rvalue::Unary(UnOp::Neg, a) => {
-                format!("ferro_neg({}, {})", self.operand(a), self.loc(span))
-            }
+            Rvalue::Cast(op, ty) => self.cast(op, *ty),
+            Rvalue::Unary(UnOp::Neg, a) => match self.int_suffix(self.ty(a)) {
+                Some(sfx) => format!("ferro_neg_{sfx}({}, {})", self.operand(a), self.loc(span)),
+                None => format!("(-{})", self.operand(a)),
+            },
             Rvalue::Unary(UnOp::Not, a) => {
-                let prefix = if self.f.operand_ty(a) == Ty::BOOL {
-                    "!"
+                let ty = self.ty(a);
+                if ty == Ty::BOOL {
+                    format!("(!{})", self.operand(a))
                 } else {
-                    "~"
-                };
-                format!("{prefix}{}", self.operand(a))
+                    format!("(({})~{})", c_type(self.m, ty), self.operand(a))
+                }
             }
             Rvalue::Binary(op, a, b) => {
+                let ty = self.ty(a);
                 let (a, b) = (self.operand(a), self.operand(b));
-                let helper = match op {
-                    BinOp::Add => "ferro_add",
-                    BinOp::Sub => "ferro_sub",
-                    BinOp::Mul => "ferro_mul",
-                    BinOp::Div => "ferro_div",
-                    BinOp::Rem => "ferro_rem",
-                    BinOp::Shl => "ferro_shl",
-                    BinOp::Shr => "ferro_shr",
+                let loc = self.loc(span);
+                let name = match op {
+                    BinOp::Add => "add",
+                    BinOp::Sub => "sub",
+                    BinOp::Mul => "mul",
+                    BinOp::Div => "div",
+                    BinOp::Rem => "rem",
+                    BinOp::Shl => "shl",
+                    BinOp::Shr => "shr",
                     BinOp::And | BinOp::Or => {
                         unreachable!("short-circuit ops are lowered to branches")
                     }
+                    BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => {
+                        return format!("(({})({a} {} {b}))", c_type(self.m, ty), op.as_str());
+                    }
                     _ => return format!("({a} {} {b})", op.as_str()),
                 };
-                format!("{helper}({a}, {b}, {})", self.loc(span))
+                match self.m.tcx.kind(ty) {
+                    TyKind::Int(it) if matches!(op, BinOp::Shl | BinOp::Shr) => {
+                        format!("ferro_{name}_{}({a}, (int64_t)({b}), {loc})", it.name())
+                    }
+                    TyKind::Int(it) => format!("ferro_{name}_{}({a}, {b}, {loc})", it.name()),
+                    TyKind::Float(ft) => match op {
+                        BinOp::Rem if *ft == FloatTy::F32 => format!("fmodf({a}, {b})"),
+                        BinOp::Rem => format!("fmod({a}, {b})"),
+                        _ => format!("({a} {} {b})", op.as_str()),
+                    },
+                    _ => unreachable!("arithmetic on a non-number"),
+                }
+            }
+        }
+    }
+
+    /// A C statement that prints `op` with `{}` (`debug: false`) or `{:?}`.
+    fn write_value(&self, stream: &str, op: &Operand, debug: bool) -> String {
+        let v = self.operand(op);
+        match self.m.tcx.kind(self.ty(op)) {
+            TyKind::Int(it) if it.signed() => format!("ferro_write_i64({stream}, (int64_t){v});"),
+            TyKind::Int(_) => format!("ferro_write_u64({stream}, (uint64_t){v});"),
+            TyKind::Float(FloatTy::F64) => format!("ferro_write_f64({stream}, {v}, {debug});"),
+            TyKind::Float(FloatTy::F32) => format!("ferro_write_f32({stream}, {v}, {debug});"),
+            TyKind::Char => format!("ferro_write_char({stream}, {v}, {debug});"),
+            TyKind::Bool => format!("ferro_write_bool({stream}, {v});"),
+            TyKind::Unit | TyKind::Never | TyKind::Error => {
+                format!("ferro_write_str({stream}, \"()\", 2);")
             }
         }
     }
@@ -214,13 +318,9 @@ impl FnGen<'_> {
                                         s.len()
                                     )
                                 }
-                                FmtPiece::Arg => {
+                                FmtPiece::Arg { debug } => {
                                     let a = args.next().expect("placeholder count checked by sema");
-                                    let writer = match self.f.operand_ty(a) {
-                                        Ty::BOOL => "ferro_write_bool",
-                                        _ => "ferro_write_i64",
-                                    };
-                                    format!("{writer}({stream}, {});", self.operand(a))
+                                    self.write_value(stream, a, *debug)
                                 }
                             };
                             let _ = writeln!(self.out, "    {line}");
```

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index e145688..ddc09eb 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -198,7 +198,8 @@ pub fn build_executable(
     cmd.arg("-o")
         .arg(out)
         .arg(&c_path)
-        .arg(dir.join(ferro_runtime::SOURCE_NAME));
+        .arg(dir.join(ferro_runtime::SOURCE_NAME))
+        .arg("-lm");
     let result = stage("cc", timings, || cmd.output());
     let _ = std::fs::remove_dir_all(&dir);
     let output =
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index fbb45e7..76eafbb 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -1,5 +1,5 @@
 use ferro_diag::Span;
-pub use ferro_sema::{FmtPiece, Ty, TyCtx, TyKind};
+pub use ferro_sema::{FloatTy, FmtPiece, IntTy, Ty, TyCtx, TyKind};
 pub use ferro_syntax::ast::{BinOp, UnOp};
 
 /// A local slot. `Local(0)` is the return value; `Local(1..=param_count)`
@@ -16,25 +16,42 @@ pub struct Place {
     pub local: Local,
 }
 
+/// A constant value. Its type is carried by the enclosing `Operand::Const`.
 #[derive(Clone, Debug, PartialEq)]
 pub enum Const {
-    Int(i64),
+    /// Any integer type; the value is always within the type's range.
+    Int(i128),
+    Float(f64),
     Bool(bool),
+    Char(char),
     Unit,
 }
 
 #[derive(Clone, Debug, PartialEq)]
 pub enum Operand {
     Copy(Place),
-    Const(Const),
+    Const(Const, Ty),
+}
+
+impl Operand {
+    pub fn unit() -> Operand {
+        Operand::Const(Const::Unit, Ty::UNIT)
+    }
+
+    pub fn bool(b: bool) -> Operand {
+        Operand::Const(Const::Bool(b), Ty::BOOL)
+    }
 }
 
 #[derive(Clone, Debug, PartialEq)]
 pub enum Rvalue {
     Use(Operand),
-    /// Never `And`/`Or`: those are lowered to branches.
+    /// Never `And`/`Or`: those are lowered to branches. Both operands have
+    /// the same type, except that a shift amount may be any integer type.
     Binary(BinOp, Operand, Operand),
     Unary(UnOp, Operand),
+    /// A primitive conversion (`x.as_T()`) to the given type.
+    Cast(Operand, Ty),
 }
 
 #[derive(Clone, Debug)]
@@ -113,9 +130,7 @@ impl FirFn {
     pub fn operand_ty(&self, op: &Operand) -> Ty {
         match op {
             Operand::Copy(p) => self.local_ty(p.local),
-            Operand::Const(Const::Int(_)) => Ty::INT,
-            Operand::Const(Const::Bool(_)) => Ty::BOOL,
-            Operand::Const(Const::Unit) => Ty::UNIT,
+            Operand::Const(_, ty) => *ty,
         }
     }
 }
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index e6a288d..29bc595 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -9,7 +9,7 @@
 use std::collections::HashMap;
 
 use ferro_diag::Span;
-use ferro_sema::{Builtin, FnId, LocalId, Res, Tables};
+use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
 use ferro_syntax::Interner;
 use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatKind};
 
@@ -120,7 +120,7 @@ impl<'a> FnLowerer<'a> {
     }
 
     fn assign_unit(&mut self, place: Place, span: Span) {
-        self.assign(place, Rvalue::Use(Operand::Const(Const::Unit)), span);
+        self.assign(place, Rvalue::Use(Operand::unit()), span);
     }
 
     /// Ends the current block. The caller must `switch_to` a block next.
@@ -181,19 +181,30 @@ impl<'a> FnLowerer<'a> {
     /// Lowers `e` to an operand. Literals become constants and variables
     /// are read in place; everything else is computed into a temporary.
     fn operand(&mut self, e: ExprId) -> Operand {
+        let ty = self.t.ty(e);
         match &self.m.expr(e).kind {
-            ExprKind::Int(v) => Operand::Const(Const::Int(*v as i64)),
-            ExprKind::Bool(b) => Operand::Const(Const::Bool(*b)),
-            ExprKind::Unit => Operand::Const(Const::Unit),
+            ExprKind::Int(v) => Operand::Const(Const::Int(*v as i128), ty),
+            ExprKind::Float(v) => Operand::Const(Const::Float(*v), ty),
+            ExprKind::Char(c) => Operand::Const(Const::Char(*c), ty),
+            ExprKind::Bool(b) => Operand::Const(Const::Bool(*b), ty),
+            ExprKind::Unit => Operand::unit(),
+            // `-5` is a single constant, so `-128i8` and `i64::MIN` work.
+            ExprKind::Unary(ast::UnOp::Neg, a) => match self.m.expr(*a).kind {
+                ExprKind::Int(v) => Operand::Const(Const::Int(-(v as i128)), ty),
+                ExprKind::Float(v) => Operand::Const(Const::Float(-v), ty),
+                _ => self.operand_via_temp(e),
+            },
             ExprKind::Name(_) => Operand::Copy(self.place_of_name(e)),
-            _ => {
-                let tmp = self.temp(self.t.ty(e));
-                self.lower_into(tmp, e);
-                Operand::Copy(tmp)
-            }
+            _ => self.operand_via_temp(e),
         }
     }
 
+    fn operand_via_temp(&mut self, e: ExprId) -> Operand {
+        let tmp = self.temp(self.t.ty(e));
+        self.lower_into(tmp, e);
+        Operand::Copy(tmp)
+    }
+
     /// Like `operand`, but copies variables into a temporary so the value is
     /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
     fn stable_operand(&mut self, e: ExprId) -> Operand {
@@ -234,7 +245,18 @@ impl<'a> FnLowerer<'a> {
     fn lower_into(&mut self, dest: Place, e: ExprId) {
         let span = self.m.expr(e).span;
         match &self.m.expr(e).kind {
-            ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Unit | ExprKind::Name(_) => {
+            ExprKind::Int(_)
+            | ExprKind::Float(_)
+            | ExprKind::Char(_)
+            | ExprKind::Bool(_)
+            | ExprKind::Unit
+            | ExprKind::Name(_) => {
+                let op = self.operand(e);
+                self.assign(dest, Rvalue::Use(op), span);
+            }
+            ExprKind::Unary(ast::UnOp::Neg, a)
+                if matches!(self.m.expr(*a).kind, ExprKind::Int(_) | ExprKind::Float(_)) =>
+            {
                 let op = self.operand(e);
                 self.assign(dest, Rvalue::Use(op), span);
             }
@@ -242,6 +264,12 @@ impl<'a> FnLowerer<'a> {
                 let a = self.operand(*a);
                 self.assign(dest, Rvalue::Unary(*op, a), span);
             }
+            ExprKind::MethodCall(recv, _, _) => match self.t.method[&e] {
+                MethodRes::Cast(ty) => {
+                    let op = self.operand(*recv);
+                    self.assign(dest, Rvalue::Cast(op, ty), span);
+                }
+            },
             ExprKind::Binary(ast::BinOp::And, a, b) => self.short_circuit(dest, *a, *b, true),
             ExprKind::Binary(ast::BinOp::Or, a, b) => self.short_circuit(dest, *a, *b, false),
             ExprKind::Binary(op, a, b) => {
@@ -357,7 +385,7 @@ impl<'a> FnLowerer<'a> {
                 }
                 self.diverge(Terminator::Return);
             }
-            ExprKind::Float(_) | ExprKind::Char(_) | ExprKind::Str(_) | ExprKind::Error => {
+            ExprKind::Str(_) | ExprKind::Field(..) | ExprKind::Error => {
                 panic!(
                     "unexpected expression in lowering at {span:?}; type checking should have rejected it"
                 )
@@ -386,11 +414,7 @@ impl<'a> FnLowerer<'a> {
         self.lower_into(dest, b);
         self.goto(join);
         self.switch_to(short_bb);
-        self.assign(
-            dest,
-            Rvalue::Use(Operand::Const(Const::Bool(!is_and))),
-            span,
-        );
+        self.assign(dest, Rvalue::Use(Operand::bool(!is_and)), span);
         self.goto(join);
         self.switch_to(join);
     }
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index d8c5ef1..48a2999 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -7,14 +7,19 @@ use crate::fir::*;
 fn operand(op: &Operand) -> String {
     match op {
         Operand::Copy(p) => format!("_{}", p.local.0),
-        Operand::Const(Const::Int(v)) => v.to_string(),
-        Operand::Const(Const::Bool(b)) => b.to_string(),
-        Operand::Const(Const::Unit) => "()".to_string(),
+        Operand::Const(c, _) => match c {
+            Const::Int(v) => v.to_string(),
+            Const::Float(v) => format!("{v:?}"),
+            Const::Bool(b) => b.to_string(),
+            Const::Char(c) => format!("{c:?}"),
+            Const::Unit => "()".to_string(),
+        },
     }
 }
 
-fn rvalue(rv: &Rvalue) -> String {
+fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
     match rv {
+        Rvalue::Cast(op, ty) => format!("{} as {}", operand(op), m.tcx.display(*ty)),
         Rvalue::Use(op) => operand(op),
         Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
         Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
@@ -45,7 +50,7 @@ pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
         let _ = writeln!(out, "  bb{i}:");
         for s in &bb.stmts {
             let StatementKind::Assign(p, rv) = &s.kind;
-            let _ = writeln!(out, "    _{} = {}", p.local.0, rvalue(rv));
+            let _ = writeln!(out, "    _{} = {}", p.local.0, rvalue(m, rv));
         }
         let term = match &bb.term {
             Terminator::Goto(t) => format!("goto bb{}", t.0),
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index efc0154..20f2f7c 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -60,7 +60,7 @@ impl Validator<'_> {
     fn operand_ty(&self, op: &Operand) -> Result<Ty, String> {
         match op {
             Operand::Copy(p) => self.place_ty(p),
-            Operand::Const(_) => Ok(self.f.operand_ty(op)),
+            Operand::Const(_, ty) => Ok(*ty),
         }
     }
 
@@ -88,8 +88,18 @@ impl Validator<'_> {
         match rv {
             Rvalue::Use(op) => self.operand_ty(op),
             Rvalue::Unary(_, a) => self.operand_ty(a),
+            Rvalue::Cast(a, ty) => {
+                self.operand_ty(a)?;
+                Ok(*ty)
+            }
             Rvalue::Binary(op, a, b) => {
                 let (ta, tb) = (self.operand_ty(a)?, self.operand_ty(b)?);
+                if matches!(op, BinOp::Shl | BinOp::Shr) {
+                    if !self.m.tcx.is_int(ta) || !self.m.tcx.is_int(tb) {
+                        return Err("shift operands must be integers".into());
+                    }
+                    return Ok(ta);
+                }
                 self.expect_ty("right operand", tb, ta)?;
                 Ok(match op {
                     BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
@@ -164,8 +174,10 @@ impl Validator<'_> {
                         Ok(())
                     }
                     Callee::Print { pieces, .. } => {
-                        let placeholders =
-                            pieces.iter().filter(|p| matches!(p, FmtPiece::Arg)).count();
+                        let placeholders = pieces
+                            .iter()
+                            .filter(|p| matches!(p, FmtPiece::Arg { .. }))
+                            .count();
                         if placeholders != args.len() {
                             return Err("print argument count does not match format".into());
                         }
@@ -213,7 +225,7 @@ mod tests {
                     name: None,
                 },
                 LocalDecl {
-                    ty: Ty::INT,
+                    ty: Ty::I64,
                     name: Some("x".into()),
                 },
             ],
@@ -237,8 +249,8 @@ mod tests {
     fn accepts_well_formed_fir() {
         let f = unit_fn(
             vec![
-                assign(1, Rvalue::Use(Operand::Const(Const::Int(1)))),
-                assign(0, Rvalue::Use(Operand::Const(Const::Unit))),
+                assign(1, Rvalue::Use(Operand::Const(Const::Int(1), Ty::I64))),
+                assign(0, Rvalue::Use(Operand::unit())),
             ],
             Terminator::Return,
         );
@@ -248,7 +260,7 @@ mod tests {
     #[test]
     fn rejects_type_mismatch_and_bad_targets() {
         let f = unit_fn(
-            vec![assign(1, Rvalue::Use(Operand::Const(Const::Bool(true))))],
+            vec![assign(1, Rvalue::Use(Operand::bool(true)))],
             Terminator::Return,
         );
         assert_eq!(
@@ -263,7 +275,7 @@ mod tests {
             Err("invalid FIR in `main`: bb0: jump to missing block bb7".into())
         );
         let f = unit_fn(
-            vec![assign(9, Rvalue::Use(Operand::Const(Const::Unit)))],
+            vec![assign(9, Rvalue::Use(Operand::unit()))],
             Terminator::Return,
         );
         assert_eq!(
```

Modify `crates/ferro_runtime/c/ferro_rt.c`:

```diff
diff --git a/crates/ferro_runtime/c/ferro_rt.c b/crates/ferro_runtime/c/ferro_rt.c
index c4ca035..ed51c1c 100644
--- a/crates/ferro_runtime/c/ferro_rt.c
+++ b/crates/ferro_runtime/c/ferro_rt.c
@@ -2,6 +2,7 @@
 
 #include <inttypes.h>
 #include <stdlib.h>
+#include <string.h>
 
 void ferro_panic(const char *msg, const char *loc) {
     fflush(stdout);
@@ -13,6 +14,129 @@ void ferro_write_str(FILE *f, const char *s, size_t len) { fwrite(s, 1, len, f);
 
 void ferro_write_i64(FILE *f, int64_t v) { fprintf(f, "%" PRId64, v); }
 
+void ferro_write_u64(FILE *f, uint64_t v) { fprintf(f, "%" PRIu64, v); }
+
 void ferro_write_bool(FILE *f, bool v) { fputs(v ? "true" : "false", f); }
 
 void ferro_write_newline(FILE *f) { fputc('\n', f); }
+
+/* ----- floats -------------------------------------------------------------
+ * Rust prints the shortest decimal that reads back as the same value.
+ * We find it by trying %.*e with increasing precision until it round-trips,
+ * then lay the digits out the way Rust does:
+ *   Display: always positional ("100000000000000000000", "0.0000001", "1")
+ *   Debug:   positional with at least one fractional digit ("1.0"), but
+ *            scientific ("1e20", "1.5e-7") when |v| < 1e-4 or |v| >= 1e16. */
+
+/* Fills `digits` with the significant digits (no dot, no trailing zeros)
+ * and returns the decimal exponent of the first digit: v = d.ddd × 10^exp. */
+static int shortest_digits(double v, bool is_f32, char *digits) {
+    char buf[40];
+    int max = is_f32 ? 9 : 17;
+    for (int p = 1; p <= max; p++) {
+        snprintf(buf, sizeof buf, "%.*e", p - 1, v);
+        double back = strtod(buf, NULL);
+        if (is_f32 ? (float)back == (float)v : back == v) break;
+    }
+    /* buf is "d.ddde[+-]xx" or "de[+-]xx" (v is positive and finite). */
+    int n = 0;
+    char *p = buf;
+    for (; *p != 'e'; p++) {
+        if (*p != '.') digits[n++] = *p;
+    }
+    while (n > 1 && digits[n - 1] == '0') n--;
+    digits[n] = '\0';
+    return atoi(p + 1);
+}
+
+static void write_float(FILE *f, double v, bool is_f32, bool debug) {
+    if (v != v) {
+        fputs("NaN", f);
+        return;
+    }
+    if (signbit(v)) {
+        fputc('-', f);
+        v = -v;
+    }
+    if (isinf(v)) {
+        fputs("inf", f);
+        return;
+    }
+    if (v == 0) {
+        fputs(debug ? "0.0" : "0", f);
+        return;
+    }
+    char digits[24];
+    int exp = shortest_digits(v, is_f32, digits);
+    int n = (int)strlen(digits);
+    if (debug && (v < 1e-4 || v >= 1e16)) {
+        fputc(digits[0], f);
+        if (n > 1) {
+            fputc('.', f);
+            fputs(digits + 1, f);
+        }
+        fprintf(f, "e%d", exp);
+        return;
+    }
+    if (exp < 0) {
+        fputs("0.", f);
+        for (int i = 0; i < -exp - 1; i++) fputc('0', f);
+        fputs(digits, f);
+        return;
+    }
+    /* Integer part: digits[0..=exp], padded with zeros. */
+    for (int i = 0; i <= exp; i++) fputc(i < n ? digits[i] : '0', f);
+    if (n > exp + 1) {
+        fputc('.', f);
+        fputs(digits + exp + 1, f);
+    } else if (debug) {
+        fputs(".0", f);
+    }
+}
+
+void ferro_write_f64(FILE *f, double v, bool debug) { write_float(f, v, false, debug); }
+
+void ferro_write_f32(FILE *f, float v, bool debug) { write_float(f, (double)v, true, debug); }
+
+/* ----- chars --------------------------------------------------------------- */
+
+static void write_utf8(FILE *f, uint32_t c) {
+    if (c < 0x80) {
+        fputc((int)c, f);
+    } else if (c < 0x800) {
+        fputc((int)(0xC0 | (c >> 6)), f);
+        fputc((int)(0x80 | (c & 0x3F)), f);
+    } else if (c < 0x10000) {
+        fputc((int)(0xE0 | (c >> 12)), f);
+        fputc((int)(0x80 | ((c >> 6) & 0x3F)), f);
+        fputc((int)(0x80 | (c & 0x3F)), f);
+    } else {
+        fputc((int)(0xF0 | (c >> 18)), f);
+        fputc((int)(0x80 | ((c >> 12) & 0x3F)), f);
+        fputc((int)(0x80 | ((c >> 6) & 0x3F)), f);
+        fputc((int)(0x80 | (c & 0x3F)), f);
+    }
+}
+
+void ferro_write_char(FILE *f, uint32_t c, bool debug) {
+    if (!debug) {
+        write_utf8(f, c);
+        return;
+    }
+    fputc('\'', f);
+    switch (c) {
+    case '\n': fputs("\\n", f); break;
+    case '\r': fputs("\\r", f); break;
+    case '\t': fputs("\\t", f); break;
+    case '\0': fputs("\\0", f); break;
+    case '\'': fputs("\\'", f); break;
+    case '\\': fputs("\\\\", f); break;
+    default:
+        if (c < 0x20 || c == 0x7F) {
+            fprintf(f, "\\u{%" PRIx32 "}", c);
+        } else {
+            write_utf8(f, c);
+        }
+    }
+    fputc('\'', f);
+}
```

Modify `crates/ferro_runtime/c/ferro_rt.h`:

```diff
diff --git a/crates/ferro_runtime/c/ferro_rt.h b/crates/ferro_runtime/c/ferro_rt.h
index 31b3f46..40392b8 100644
--- a/crates/ferro_runtime/c/ferro_rt.h
+++ b/crates/ferro_runtime/c/ferro_rt.h
@@ -1,9 +1,13 @@
 /* Ferro runtime. Arithmetic helpers implement Rust-style semantics:
  * with FERRO_CHECKED=1 (debug builds) overflow panics; with 0 (release)
- * it wraps. Division by zero always panics. */
+ * it wraps. Division by zero always panics.
+ *
+ * Helpers are named ferro_<op>_<type>, e.g. ferro_add_u8. Shift amounts are
+ * passed as int64_t (the generated code converts any integer type). */
 #ifndef FERRO_RT_H
 #define FERRO_RT_H
 
+#include <math.h>
 #include <stdbool.h>
 #include <stddef.h>
 #include <stdint.h>
@@ -18,30 +22,103 @@ typedef uint8_t ferro_unit;
 _Noreturn void ferro_panic(const char *msg, const char *loc);
 void ferro_write_str(FILE *f, const char *s, size_t len);
 void ferro_write_i64(FILE *f, int64_t v);
+void ferro_write_u64(FILE *f, uint64_t v);
 void ferro_write_bool(FILE *f, bool v);
+/* Display (`{}`) or Debug (`{:?}`) of a float, matching Rust's output. */
+void ferro_write_f64(FILE *f, double v, bool debug);
+void ferro_write_f32(FILE *f, float v, bool debug);
+/* Display (`x`) or Debug (`'x'`) of a char (a Unicode scalar value). */
+void ferro_write_char(FILE *f, uint32_t c, bool debug);
 void ferro_write_newline(FILE *f);
 
-static inline int64_t ferro_wrap(uint64_t v) { return (int64_t)v; }
+#define FERRO_OVERFLOW(cond, msg)                                              \
+    do {                                                                       \
+        if (FERRO_CHECKED && (cond)) ferro_panic(msg, loc);                    \
+    } while (0)
 
-static inline int64_t ferro_add(int64_t a, int64_t b, const char *loc) {
-#if FERRO_CHECKED
-    if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b))
-        ferro_panic("attempt to add with overflow", loc);
-#endif
+/* Arithmetic right shift of a signed value, written portably: right-shifting
+ * a negative signed value is implementation-defined in C. */
+static inline int64_t ferro_sar64(int64_t a, unsigned s) {
+    return a < 0 ? ~(int64_t)(~(uint64_t)a >> s) : (int64_t)((uint64_t)a >> s);
+}
+
+/* ----- signed integers --------------------------------------------------
+ * i8/i16/i32 compute in int64_t and check the range; i64 checks first. */
+
+#define FERRO_SIGNED_SMALL(N, T, MIN, MAX, BITS)                               \
+    static inline T ferro_add_##N(T a, T b, const char *loc) {                 \
+        int64_t r = (int64_t)a + b;                                            \
+        FERRO_OVERFLOW(r < MIN || r > MAX, "attempt to add with overflow");    \
+        (void)loc;                                                             \
+        return (T)(uint64_t)r;                                                 \
+    }                                                                          \
+    static inline T ferro_sub_##N(T a, T b, const char *loc) {                 \
+        int64_t r = (int64_t)a - b;                                            \
+        FERRO_OVERFLOW(r < MIN || r > MAX, "attempt to subtract with overflow"); \
+        (void)loc;                                                             \
+        return (T)(uint64_t)r;                                                 \
+    }                                                                          \
+    static inline T ferro_mul_##N(T a, T b, const char *loc) {                 \
+        int64_t r = (int64_t)a * b;                                            \
+        FERRO_OVERFLOW(r < MIN || r > MAX, "attempt to multiply with overflow"); \
+        (void)loc;                                                             \
+        return (T)(uint64_t)r;                                                 \
+    }                                                                          \
+    static inline T ferro_neg_##N(T a, const char *loc) {                      \
+        FERRO_OVERFLOW(a == MIN, "attempt to negate with overflow");           \
+        (void)loc;                                                             \
+        return (T)(uint64_t)(-(int64_t)a);                                     \
+    }                                                                          \
+    FERRO_SIGNED_COMMON(N, T, MIN, BITS)
+
+#define FERRO_SIGNED_COMMON(N, T, MIN, BITS)                                   \
+    static inline T ferro_div_##N(T a, T b, const char *loc) {                 \
+        if (b == 0) ferro_panic("attempt to divide by zero", loc);             \
+        if (a == MIN && b == -1) {                                             \
+            FERRO_OVERFLOW(1, "attempt to divide with overflow");              \
+            return MIN;                                                        \
+        }                                                                      \
+        return (T)(a / b);                                                     \
+    }                                                                          \
+    static inline T ferro_rem_##N(T a, T b, const char *loc) {                 \
+        if (b == 0)                                                            \
+            ferro_panic("attempt to calculate the remainder with a divisor of zero", loc); \
+        if (a == MIN && b == -1) {                                             \
+            FERRO_OVERFLOW(1, "attempt to calculate the remainder with overflow"); \
+            return 0;                                                          \
+        }                                                                      \
+        return (T)(a % b);                                                     \
+    }                                                                          \
+    static inline T ferro_shl_##N(T a, int64_t b, const char *loc) {           \
+        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift left with overflow"); \
+        (void)loc;                                                             \
+        return (T)((uint64_t)(int64_t)a << (b & (BITS - 1)));                  \
+    }                                                                          \
+    static inline T ferro_shr_##N(T a, int64_t b, const char *loc) {           \
+        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift right with overflow"); \
+        (void)loc;                                                             \
+        return (T)ferro_sar64((int64_t)a, (unsigned)(b & (BITS - 1)));         \
+    }
+
+FERRO_SIGNED_SMALL(i8, int8_t, INT8_MIN, INT8_MAX, 8)
+FERRO_SIGNED_SMALL(i16, int16_t, INT16_MIN, INT16_MAX, 16)
+FERRO_SIGNED_SMALL(i32, int32_t, INT32_MIN, INT32_MAX, 32)
+
+static inline int64_t ferro_add_i64(int64_t a, int64_t b, const char *loc) {
+    FERRO_OVERFLOW((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b),
+                   "attempt to add with overflow");
     (void)loc;
-    return ferro_wrap((uint64_t)a + (uint64_t)b);
+    return (int64_t)((uint64_t)a + (uint64_t)b);
 }
 
-static inline int64_t ferro_sub(int64_t a, int64_t b, const char *loc) {
-#if FERRO_CHECKED
-    if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b))
-        ferro_panic("attempt to subtract with overflow", loc);
-#endif
+static inline int64_t ferro_sub_i64(int64_t a, int64_t b, const char *loc) {
+    FERRO_OVERFLOW((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b),
+                   "attempt to subtract with overflow");
     (void)loc;
-    return ferro_wrap((uint64_t)a - (uint64_t)b);
+    return (int64_t)((uint64_t)a - (uint64_t)b);
 }
 
-static inline int64_t ferro_mul(int64_t a, int64_t b, const char *loc) {
+static inline int64_t ferro_mul_i64(int64_t a, int64_t b, const char *loc) {
 #if FERRO_CHECKED
     bool overflow;
     if (a > 0) {
@@ -52,59 +129,80 @@ static inline int64_t ferro_mul(int64_t a, int64_t b, const char *loc) {
     if (overflow) ferro_panic("attempt to multiply with overflow", loc);
 #endif
     (void)loc;
-    return ferro_wrap((uint64_t)a * (uint64_t)b);
+    return (int64_t)((uint64_t)a * (uint64_t)b);
 }
 
-static inline int64_t ferro_div(int64_t a, int64_t b, const char *loc) {
-    if (b == 0) ferro_panic("attempt to divide by zero", loc);
-    if (a == INT64_MIN && b == -1) {
-#if FERRO_CHECKED
-        ferro_panic("attempt to divide with overflow", loc);
-#endif
-        return INT64_MIN;
-    }
-    return a / b;
+static inline int64_t ferro_neg_i64(int64_t a, const char *loc) {
+    FERRO_OVERFLOW(a == INT64_MIN, "attempt to negate with overflow");
+    (void)loc;
+    return (int64_t)(0 - (uint64_t)a);
 }
 
-static inline int64_t ferro_rem(int64_t a, int64_t b, const char *loc) {
-    if (b == 0) ferro_panic("attempt to calculate the remainder with a divisor of zero", loc);
-    if (a == INT64_MIN && b == -1) {
-#if FERRO_CHECKED
-        ferro_panic("attempt to calculate the remainder with overflow", loc);
-#endif
-        return 0;
-    }
-    return a % b;
-}
+FERRO_SIGNED_COMMON(i64, int64_t, INT64_MIN, 64)
 
-static inline int64_t ferro_neg(int64_t a, const char *loc) {
-    if (a == INT64_MIN) {
-#if FERRO_CHECKED
-        ferro_panic("attempt to negate with overflow", loc);
-#endif
-        return INT64_MIN;
+/* ----- unsigned integers ------------------------------------------------ */
+
+#define FERRO_UNSIGNED(N, T, MAX, BITS)                                        \
+    static inline T ferro_add_##N(T a, T b, const char *loc) {                 \
+        T r = (T)(a + b);                                                      \
+        FERRO_OVERFLOW(r < a, "attempt to add with overflow");                 \
+        (void)loc;                                                             \
+        return r;                                                              \
+    }                                                                          \
+    static inline T ferro_sub_##N(T a, T b, const char *loc) {                 \
+        FERRO_OVERFLOW(a < b, "attempt to subtract with overflow");            \
+        (void)loc;                                                             \
+        return (T)(a - b);                                                     \
+    }                                                                          \
+    static inline T ferro_mul_##N(T a, T b, const char *loc) {                 \
+        FERRO_OVERFLOW(b != 0 && a > MAX / b, "attempt to multiply with overflow"); \
+        (void)loc;                                                             \
+        return (T)((uint64_t)a * (uint64_t)b);                                 \
+    }                                                                          \
+    static inline T ferro_div_##N(T a, T b, const char *loc) {                 \
+        if (b == 0) ferro_panic("attempt to divide by zero", loc);             \
+        return (T)(a / b);                                                     \
+    }                                                                          \
+    static inline T ferro_rem_##N(T a, T b, const char *loc) {                 \
+        if (b == 0)                                                            \
+            ferro_panic("attempt to calculate the remainder with a divisor of zero", loc); \
+        return (T)(a % b);                                                     \
+    }                                                                          \
+    static inline T ferro_shl_##N(T a, int64_t b, const char *loc) {           \
+        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift left with overflow"); \
+        (void)loc;                                                             \
+        return (T)((uint64_t)a << (b & (BITS - 1)));                           \
+    }                                                                          \
+    static inline T ferro_shr_##N(T a, int64_t b, const char *loc) {           \
+        FERRO_OVERFLOW(b < 0 || b >= BITS, "attempt to shift right with overflow"); \
+        (void)loc;                                                             \
+        return (T)((uint64_t)a >> (b & (BITS - 1)));                           \
     }
-    (void)loc;
-    return -a;
-}
 
-static inline int64_t ferro_shl(int64_t a, int64_t b, const char *loc) {
-#if FERRO_CHECKED
-    if (b < 0 || b >= 64) ferro_panic("attempt to shift left with overflow", loc);
-#endif
-    (void)loc;
-    return ferro_wrap((uint64_t)a << (b & 63));
-}
+FERRO_UNSIGNED(u8, uint8_t, UINT8_MAX, 8)
+FERRO_UNSIGNED(u16, uint16_t, UINT16_MAX, 16)
+FERRO_UNSIGNED(u32, uint32_t, UINT32_MAX, 32)
+FERRO_UNSIGNED(u64, uint64_t, UINT64_MAX, 64)
 
-static inline int64_t ferro_shr(int64_t a, int64_t b, const char *loc) {
-#if FERRO_CHECKED
-    if (b < 0 || b >= 64) ferro_panic("attempt to shift right with overflow", loc);
-#endif
-    (void)loc;
-    /* Arithmetic shift written portably: right-shifting a negative signed
-     * value is implementation-defined in C. */
-    uint64_t s = (uint64_t)(b & 63);
-    return a < 0 ? ~(int64_t)(~(uint64_t)a >> s) : (int64_t)((uint64_t)a >> s);
-}
+/* ----- float -> integer conversions --------------------------------------
+ * Like Rust's `as`: truncate toward zero, saturate at the type's bounds,
+ * and map NaN to 0. */
+
+#define FERRO_F2I(N, T, MIN, MAX)                                              \
+    static inline T ferro_f2i_##N(double v) {                                  \
+        if (v != v) return 0;                                                  \
+        if (v <= (double)MIN) return MIN;                                      \
+        if (v >= (double)MAX) return MAX;                                      \
+        return (T)v;                                                           \
+    }
+
+FERRO_F2I(i8, int8_t, INT8_MIN, INT8_MAX)
+FERRO_F2I(i16, int16_t, INT16_MIN, INT16_MAX)
+FERRO_F2I(i32, int32_t, INT32_MIN, INT32_MAX)
+FERRO_F2I(i64, int64_t, INT64_MIN, INT64_MAX)
+FERRO_F2I(u8, uint8_t, 0, UINT8_MAX)
+FERRO_F2I(u16, uint16_t, 0, UINT16_MAX)
+FERRO_F2I(u32, uint32_t, 0, UINT32_MAX)
+FERRO_F2I(u64, uint64_t, 0, UINT64_MAX)
 
 #endif
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index e99263a..22937ad 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -1,13 +1,13 @@
+//! The type checker: items, function bodies, blocks and shared helpers.
+//! Expression checking lives in `expr.rs`.
+
 use std::collections::HashMap;
 
 use ferro_diag::{Diagnostic, Diagnostics, Span};
 use ferro_syntax::ast::*;
 use ferro_syntax::{Interner, Symbol};
 
-use crate::format::parse_format;
-use crate::{
-    Builtin, FmtPiece, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Res, Tables, Ty,
-};
+use crate::{FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables, Ty};
 
 pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
     check_with(module, interner, diags, true)
@@ -46,50 +46,57 @@ pub fn check_with(
 }
 
 #[derive(Clone, Copy, PartialEq, Eq)]
-enum LoopKind {
+pub(crate) enum LoopKind {
     While,
     Loop,
 }
 
-struct LoopCx {
-    kind: LoopKind,
-    break_ty: Option<Ty>,
+pub(crate) struct LoopCx {
+    pub(crate) kind: LoopKind,
+    /// The type of the `break` values seen so far (`None`: none yet).
+    pub(crate) break_ty: Option<Ty>,
+    /// The type the context expects the loop to produce, if known.
+    pub(crate) expected: Option<Ty>,
 }
 
-struct Checker<'a> {
-    m: &'a Module,
-    interner: &'a Interner,
-    diags: &'a mut Diagnostics,
-    t: Tables,
-    fn_by_name: HashMap<Symbol, FnId>,
-    scopes: Vec<HashMap<Symbol, LocalId>>,
-    ret_ty: Ty,
-    loops: Vec<LoopCx>,
+pub(crate) struct Checker<'a> {
+    pub(crate) m: &'a Module,
+    pub(crate) interner: &'a Interner,
+    pub(crate) diags: &'a mut Diagnostics,
+    pub(crate) t: Tables,
+    pub(crate) fn_by_name: HashMap<Symbol, FnId>,
+    pub(crate) scopes: Vec<HashMap<Symbol, LocalId>>,
+    pub(crate) ret_ty: Ty,
+    pub(crate) loops: Vec<LoopCx>,
 }
 
 impl Checker<'_> {
-    fn name(&self, sym: Symbol) -> &str {
+    pub(crate) fn name(&self, sym: Symbol) -> &str {
         self.interner.get(sym)
     }
 
-    fn err(&mut self, d: Diagnostic) {
+    pub(crate) fn err(&mut self, d: Diagnostic) {
         self.diags.push(d);
     }
 
-    fn span(&self, e: ExprId) -> Span {
+    pub(crate) fn span(&self, e: ExprId) -> Span {
         self.m.expr(e).span
     }
 
+    pub(crate) fn ty_name(&self, ty: Ty) -> String {
+        self.t.tcx.display(ty)
+    }
+
     // ----- items ---------------------------------------------------------
 
-    fn resolve_type(&mut self, t: &TypeExpr) -> Ty {
+    /// Resolves a type written in the source. Unknown names report E0204.
+    pub(crate) fn resolve_type(&mut self, t: &TypeExpr) -> Ty {
         match t.kind {
             TypeExprKind::Unit => Ty::UNIT,
-            TypeExprKind::Named(sym) => match self.name(sym) {
-                "int" | "i64" => Ty::INT,
-                "bool" => Ty::BOOL,
-                other => {
-                    let msg = format!("cannot find type `{other}` in this scope");
+            TypeExprKind::Named(sym) => match primitive_type(self.name(sym)) {
+                Some(ty) => ty,
+                None => {
+                    let msg = format!("cannot find type `{}` in this scope", self.name(sym));
                     self.err(Diagnostic::error("E0204", msg).primary(t.span, "not found"));
                     Ty::ERROR
                 }
@@ -97,7 +104,7 @@ impl Checker<'_> {
         }
     }
 
-    fn new_local(&mut self, name: Ident, ty: Ty, mutable: bool) -> LocalId {
+    pub(crate) fn new_local(&mut self, name: Ident, ty: Ty, mutable: bool) -> LocalId {
         let id = LocalId(self.t.locals.len() as u32);
         self.t.locals.push(LocalInfo {
             name: name.sym,
@@ -108,10 +115,6 @@ impl Checker<'_> {
         id
     }
 
-    fn ty_name(&self, ty: Ty) -> String {
-        self.t.tcx.display(ty)
-    }
-
     fn collect_fns(&mut self) {
         for (i, item) in self.m.items.iter().enumerate() {
             let Item::Fn(f) = item;
@@ -202,7 +205,7 @@ impl Checker<'_> {
             scope.insert(self.t.local(*local).name, *local);
         }
         self.scopes = vec![scope];
-        let body_ty = self.block(&f.body);
+        let body_ty = self.block(&f.body, Some(info.sig.ret));
         let span = f.body.tail.map(|t| self.span(t)).unwrap_or(f.body.span);
         self.coerce(body_ty, info.sig.ret, span);
     }
@@ -211,7 +214,7 @@ impl Checker<'_> {
 
     /// Checks that a value of type `found` can be used where `expected` is
     /// required, reporting E0202 if not. `Never` and `Error` fit anywhere.
-    fn coerce(&mut self, found: Ty, expected: Ty, span: Span) -> bool {
+    pub(crate) fn coerce(&mut self, found: Ty, expected: Ty, span: Span) -> bool {
         if found == expected || matches!(found, Ty::NEVER | Ty::ERROR) || expected == Ty::ERROR {
             return true;
         }
@@ -226,7 +229,7 @@ impl Checker<'_> {
 
     /// Joins two branch/break types. `Never` and `Error` are absorbed by the
     /// other side; two concrete types must agree (E0202 at `span` otherwise).
-    fn join(&mut self, cur: Ty, new: Ty, span: Span) -> Ty {
+    pub(crate) fn join(&mut self, cur: Ty, new: Ty, span: Span) -> Ty {
         if matches!(cur, Ty::NEVER | Ty::ERROR) {
             new
         } else if matches!(new, Ty::NEVER | Ty::ERROR) {
@@ -237,34 +240,10 @@ impl Checker<'_> {
         }
     }
 
-    fn expect(&mut self, e: ExprId, expected: Ty) -> Ty {
-        let ty = self.expr(e);
-        let span = self.span(e);
-        self.coerce(ty, expected, span);
-        ty
-    }
-
-    fn lookup(&self, sym: Symbol) -> Option<Res> {
-        for scope in self.scopes.iter().rev() {
-            if let Some(&l) = scope.get(&sym) {
-                return Some(Res::Local(l));
-            }
-        }
-        if let Some(&f) = self.fn_by_name.get(&sym) {
-            return Some(Res::Fn(f));
-        }
-        Some(Res::Builtin(match self.name(sym) {
-            "print" => Builtin::Print,
-            "println" => Builtin::Println,
-            "eprintln" => Builtin::Eprintln,
-            "panic" => Builtin::Panic,
-            _ => return None,
-        }))
-    }
-
-    // ----- blocks and expressions ----------------------------------------
+    // ----- blocks and patterns -------------------------------------------
 
-    fn block(&mut self, b: &Block) -> Ty {
+    /// Checks a block; `expected` is the type the context wants for its value.
+    pub(crate) fn block(&mut self, b: &Block, expected: Option<Ty>) -> Ty {
         self.scopes.push(HashMap::new());
         let mut diverges = false;
         for stmt in &b.stmts {
@@ -276,19 +255,23 @@ impl Checker<'_> {
                     init,
                     ..
                 } => {
-                    let init_ty = self.expr(*init);
                     let local_ty = match ty {
                         Some(t) => {
                             let ann = self.resolve_type(t);
-                            let span = self.span(*init);
-                            self.coerce(init_ty, ann, span);
+                            let init_ty = self.expect(*init, ann);
+                            if init_ty == Ty::NEVER {
+                                diverges = true;
+                            }
                             ann
                         }
-                        None => init_ty,
+                        None => {
+                            let init_ty = self.expr(*init);
+                            if init_ty == Ty::NEVER {
+                                diverges = true;
+                            }
+                            init_ty
+                        }
                     };
-                    if init_ty == Ty::NEVER {
-                        diverges = true;
-                    }
                     self.bind_pat(*pat, local_ty, *mutable);
                 }
                 Stmt::Expr(e) => {
@@ -299,7 +282,7 @@ impl Checker<'_> {
             }
         }
         let ty = match b.tail {
-            Some(t) => self.expr(t),
+            Some(t) => self.expr_with(t, expected),
             None if diverges => Ty::NEVER,
             None => Ty::UNIT,
         };
@@ -309,7 +292,7 @@ impl Checker<'_> {
 
     /// Checks an irrefutable pattern against `ty` and brings its bindings
     /// into the innermost scope.
-    fn bind_pat(&mut self, p: PatId, ty: Ty, mutable: bool) {
+    pub(crate) fn bind_pat(&mut self, p: PatId, ty: Ty, mutable: bool) {
         self.t.pat_ty[p.0 as usize] = ty;
         match &self.m.pat(p).kind {
             PatKind::Wild => {}
@@ -320,366 +303,26 @@ impl Checker<'_> {
             }
         }
     }
+}
 
-    fn expr(&mut self, e: ExprId) -> Ty {
-        let ty = self.expr_inner(e);
-        self.t.expr_ty[e.0 as usize] = ty;
-        ty
-    }
-
-    fn unsupported(&mut self, e: ExprId, what: &str) -> Ty {
-        let span = self.span(e);
-        self.err(
-            Diagnostic::error("E0299", format!("{what} are not supported yet"))
-                .primary(span, "not supported in this version of ferro"),
-        );
-        Ty::ERROR
-    }
-
-    fn expr_inner(&mut self, e: ExprId) -> Ty {
-        let span = self.span(e);
-        match &self.m.expr(e).kind {
-            ExprKind::Int(v) => {
-                if *v > i64::MAX as u64 {
-                    self.err(
-                        Diagnostic::error("E0205", "integer literal is out of range for `i64`")
-                            .primary(span, format!("the maximum is {}", i64::MAX)),
-                    );
-                }
-                Ty::INT
-            }
-            ExprKind::Float(_) => self.unsupported(e, "float values"),
-            ExprKind::Char(_) => self.unsupported(e, "char values"),
-            ExprKind::Str(_) => self.unsupported(e, "string values outside of `println`"),
-            ExprKind::Bool(_) => Ty::BOOL,
-            ExprKind::Unit => Ty::UNIT,
-            ExprKind::Name(sym) => self.name_expr(e, *sym),
-            ExprKind::Unary(op, a) => match op {
-                UnOp::Neg => {
-                    self.expect(*a, Ty::INT);
-                    Ty::INT
-                }
-                UnOp::Not => {
-                    let ty = self.expr(*a);
-                    if !matches!(ty, Ty::INT | Ty::BOOL | Ty::ERROR | Ty::NEVER) {
-                        let msg = format!("expected `i64` or `bool`, found `{}`", self.ty_name(ty));
-                        self.err(
-                            Diagnostic::error("E0202", "mismatched types")
-                                .primary(self.span(*a), msg),
-                        );
-                        return Ty::ERROR;
-                    }
-                    if ty == Ty::NEVER { Ty::BOOL } else { ty }
-                }
-            },
-            ExprKind::Binary(op, a, b) => self.binary(*op, *a, *b),
-            ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
-            ExprKind::Call(callee, args) => self.call(e, *callee, args),
-            ExprKind::If(cond, then, els) => {
-                self.expect(*cond, Ty::BOOL);
-                let then_ty = self.block(then);
-                match els {
-                    Some(els) => {
-                        let else_ty = self.expr(*els);
-                        let span = self.span(*els);
-                        self.join(then_ty, else_ty, span)
-                    }
-                    None => {
-                        let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
-                        self.coerce(then_ty, Ty::UNIT, span);
-                        Ty::UNIT
-                    }
-                }
-            }
-            ExprKind::While(cond, body) => {
-                self.expect(*cond, Ty::BOOL);
-                self.loops.push(LoopCx {
-                    kind: LoopKind::While,
-                    break_ty: None,
-                });
-                let ty = self.block(body);
-                self.loops.pop();
-                self.coerce(ty, Ty::UNIT, body.span);
-                Ty::UNIT
-            }
-            ExprKind::Loop(body) => {
-                self.loops.push(LoopCx {
-                    kind: LoopKind::Loop,
-                    break_ty: None,
-                });
-                let ty = self.block(body);
-                let cx = self.loops.pop().unwrap();
-                self.coerce(ty, Ty::UNIT, body.span);
-                cx.break_ty.unwrap_or(Ty::NEVER)
-            }
-            ExprKind::Block(b) => self.block(b),
-            ExprKind::Break(value) => {
-                let value_ty = value.map(|v| self.expr(v)).unwrap_or(Ty::UNIT);
-                let Some(cx) = self.loops.last() else {
-                    self.err(
-                        Diagnostic::error("E0209", "`break` outside of a loop").primary(span, ""),
-                    );
-                    return Ty::NEVER;
-                };
-                if value.is_some() && cx.kind == LoopKind::While {
-                    self.err(
-                        Diagnostic::error(
-                            "E0210",
-                            "`break` with a value is only allowed inside `loop`",
-                        )
-                        .primary(span, "cannot break with a value from `while`"),
-                    );
-                    return Ty::NEVER;
-                }
-                let cur = cx.break_ty.unwrap_or(Ty::NEVER);
-                let joined = self.join(cur, value_ty, span);
-                if !matches!(joined, Ty::NEVER | Ty::ERROR) {
-                    self.loops.last_mut().unwrap().break_ty = Some(joined);
-                }
-                Ty::NEVER
-            }
-            ExprKind::Continue => {
-                if self.loops.is_empty() {
-                    self.err(
-                        Diagnostic::error("E0209", "`continue` outside of a loop")
-                            .primary(span, ""),
-                    );
-                }
-                Ty::NEVER
-            }
-            ExprKind::Return(value) => {
-                let ty = value.map(|v| self.expr(v)).unwrap_or(Ty::UNIT);
-                let span = value.map(|v| self.span(v)).unwrap_or(span);
-                self.coerce(ty, self.ret_ty, span);
-                Ty::NEVER
-            }
-            ExprKind::Error => Ty::ERROR,
-        }
-    }
-
-    fn name_expr(&mut self, e: ExprId, sym: Symbol) -> Ty {
-        let span = self.span(e);
-        match self.lookup(sym) {
-            Some(Res::Local(l)) => {
-                self.t.res.insert(e, Res::Local(l));
-                self.t.local(l).ty
-            }
-            Some(_) => {
-                let msg = format!(
-                    "`{}` is a function and cannot be used as a value yet",
-                    self.name(sym)
-                );
-                self.err(
-                    Diagnostic::error("E0207", msg)
-                        .primary(span, "")
-                        .hint("did you mean to call it?"),
-                );
-                Ty::ERROR
-            }
-            None => {
-                let msg = format!("cannot find value `{}` in this scope", self.name(sym));
-                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
-                Ty::ERROR
-            }
-        }
-    }
-
-    fn binary(&mut self, op: BinOp, a: ExprId, b: ExprId) -> Ty {
-        use BinOp::*;
-        match op {
-            Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor | Shl | Shr => {
-                self.expect(a, Ty::INT);
-                self.expect(b, Ty::INT);
-                Ty::INT
-            }
-            And | Or => {
-                self.expect(a, Ty::BOOL);
-                self.expect(b, Ty::BOOL);
-                Ty::BOOL
-            }
-            Eq | Ne => {
-                let lt = self.expr(a);
-                let lt = if lt == Ty::NEVER { Ty::ERROR } else { lt };
-                self.expect(b, lt);
-                Ty::BOOL
-            }
-            Lt | Le | Gt | Ge => {
-                self.expect(a, Ty::INT);
-                self.expect(b, Ty::INT);
-                Ty::BOOL
-            }
-        }
-    }
-
-    fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
-        let lhs_span = self.span(lhs);
-        let ExprKind::Name(sym) = self.m.expr(lhs).kind else {
-            self.expr(rhs);
-            self.err(
-                Diagnostic::error("E0213", "invalid left-hand side of assignment")
-                    .primary(lhs_span, "cannot assign to this expression"),
-            );
-            return Ty::UNIT;
-        };
-        let lhs_ty = self.name_expr(lhs, sym);
-        self.t.expr_ty[lhs.0 as usize] = lhs_ty;
-        if let Some(Res::Local(l)) = self.t.res.get(&lhs).copied() {
-            let info = self.t.local(l).clone();
-            if !info.mutable {
-                let msg = format!("cannot assign to immutable variable `{}`", self.name(sym));
-                self.err(
-                    Diagnostic::error("E0208", msg)
-                        .primary(lhs_span, "cannot assign")
-                        .secondary(info.span, "declared here")
-                        .hint("declare it with `var` to make it mutable"),
-                );
-            }
-        }
-        match op {
-            Some(_) => {
-                let span = lhs_span;
-                self.coerce(lhs_ty, Ty::INT, span);
-                self.expect(rhs, Ty::INT);
-            }
-            None => {
-                self.expect(rhs, lhs_ty);
-            }
-        }
-        Ty::UNIT
-    }
-
-    fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId]) -> Ty {
-        let span = self.span(callee);
-        let ExprKind::Name(sym) = self.m.expr(callee).kind else {
-            for a in args {
-                self.expr(*a);
-            }
-            self.err(
-                Diagnostic::error("E0214", "this expression cannot be called").primary(span, ""),
-            );
-            return Ty::ERROR;
-        };
-        self.t.expr_ty[callee.0 as usize] = Ty::UNIT;
-        match self.lookup(sym) {
-            None => {
-                for a in args {
-                    self.expr(*a);
-                }
-                let msg = format!("cannot find function `{}` in this scope", self.name(sym));
-                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
-                Ty::ERROR
-            }
-            Some(Res::Local(_)) => {
-                for a in args {
-                    self.expr(*a);
-                }
-                let msg = format!("`{}` is a variable, not a function", self.name(sym));
-                self.err(Diagnostic::error("E0214", msg).primary(span, "not a function"));
-                Ty::ERROR
-            }
-            Some(Res::Fn(id)) => {
-                self.t.res.insert(callee, Res::Fn(id));
-                let sig = self.t.fns[id.0 as usize].sig.clone();
-                if sig.params.len() != args.len() {
-                    let msg = format!(
-                        "function `{}` takes {} argument(s) but {} were supplied",
-                        self.name(sym),
-                        sig.params.len(),
-                        args.len()
-                    );
-                    let call_span = self.span(call);
-                    self.err(Diagnostic::error("E0203", msg).primary(call_span, ""));
-                }
-                for (i, a) in args.iter().enumerate() {
-                    match sig.params.get(i) {
-                        Some(&p) => {
-                            self.expect(*a, p);
-                        }
-                        None => {
-                            self.expr(*a);
-                        }
-                    }
-                }
-                sig.ret
-            }
-            Some(Res::Builtin(b)) => {
-                self.t.res.insert(callee, Res::Builtin(b));
-                self.builtin_call(call, b, sym, args)
-            }
-        }
-    }
-
-    fn builtin_call(&mut self, call: ExprId, b: Builtin, sym: Symbol, args: &[ExprId]) -> Ty {
-        let call_span = self.span(call);
-        let fname = self.name(sym).to_string();
-        let lit = args.first().and_then(|a| match &self.m.expr(*a).kind {
-            ExprKind::Str(s) => Some(s.clone()),
-            _ => None,
-        });
-        let Some(lit) = lit else {
-            for a in args {
-                self.expr(*a);
-            }
-            self.err(
-                Diagnostic::error(
-                    "E0215",
-                    format!("the first argument to `{fname}` must be a string literal"),
-                )
-                .primary(call_span, ""),
-            );
-            return if b == Builtin::Panic {
-                Ty::NEVER
-            } else {
-                Ty::UNIT
-            };
-        };
-        self.t.expr_ty[args[0].0 as usize] = Ty::UNIT;
-        let fmt_span = self.span(args[0]);
-        if b == Builtin::Panic {
-            for a in &args[1..] {
-                self.expr(*a);
-            }
-            if args.len() != 1 {
-                self.err(
-                    Diagnostic::error("E0217", "`panic` takes exactly one string literal")
-                        .primary(call_span, ""),
-                );
-            }
-            return Ty::NEVER;
-        }
-        let pieces = match parse_format(&lit) {
-            Ok(p) => p,
-            Err(msg) => {
-                for a in &args[1..] {
-                    self.expr(*a);
-                }
-                self.err(
-                    Diagnostic::error("E0216", format!("invalid format string: {msg}"))
-                        .primary(fmt_span, ""),
-                );
-                return Ty::UNIT;
-            }
-        };
-        let placeholders = pieces.iter().filter(|p| **p == FmtPiece::Arg).count();
-        if placeholders != args.len() - 1 {
-            self.err(
-                Diagnostic::error(
-                    "E0217",
-                    format!("format string has {placeholders} placeholder(s) but {} argument(s) were supplied", args.len() - 1),
-                )
-                .primary(call_span, ""),
-            );
-        }
-        for a in &args[1..] {
-            let ty = self.expr(*a);
-            if ty == Ty::UNIT {
-                let span = self.span(*a);
-                self.err(Diagnostic::error("E0218", "`()` cannot be formatted").primary(span, ""));
-            }
-        }
-        self.t.fmt.insert(call, pieces);
-        Ty::UNIT
-    }
+/// The built-in scalar types by name. `int` and `uint` are other names for
+/// `i64` and `u64`.
+pub(crate) fn primitive_type(name: &str) -> Option<Ty> {
+    Some(match name {
+        "i8" => Ty::I8,
+        "i16" => Ty::I16,
+        "i32" => Ty::I32,
+        "i64" | "int" => Ty::I64,
+        "u8" => Ty::U8,
+        "u16" => Ty::U16,
+        "u32" => Ty::U32,
+        "u64" | "uint" => Ty::U64,
+        "f32" => Ty::F32,
+        "f64" => Ty::F64,
+        "bool" => Ty::BOOL,
+        "char" => Ty::CHAR,
+        _ => return None,
+    })
 }
 
 #[cfg(test)]
@@ -704,6 +347,11 @@ mod tests {
         assert_eq!(codes(src), Vec::<&str>::new(), "in:\n{src}");
     }
 
+    /// Checks `fn main() { <body> }` and returns the error codes.
+    fn body_codes(body: &str) -> Vec<&'static str> {
+        codes(&format!("fn main() {{\n{body}\n}}"))
+    }
+
     #[test]
     fn well_typed_programs() {
         ok("fn main() {}");
@@ -810,6 +458,73 @@ mod tests {
         assert_eq!(codes("fn main() { println(\"{\") }"), ["E0216"]);
         assert_eq!(codes("fn main() { println(\"{}\", ()) }"), ["E0218"]);
         assert_eq!(codes("fn main() { let s = \"hi\" }"), ["E0299"]);
-        assert_eq!(codes("fn main() { let f = 1.5 }"), ["E0299"]);
+        ok("fn main() { println(\"{:?}\", ()) }");
+    }
+
+    #[test]
+    fn literals_take_their_type_from_context() {
+        ok("fn main() { let a: u8 = 255\n let b: i8 = -128\n let c: f32 = 1.5 }");
+        ok("fn f(x: u16) -> u16 { x }\nfn main() { let _ = f(7) }");
+        ok("fn main() { let a: u8 = 1\n let b = a + 2\n let c = 2 + a\n let _: u8 = b * c }");
+        ok("fn main() { let a: i32 = 5\n let _ = a < 7 }");
+        ok("fn main() { let x: f64 = 1.0 + 2.5 * 3.0\n let _ = x / 2.0 }");
+        ok("fn main() { let x = -9223372036854775808\n let _: i64 = x }");
+        ok("fn main() { let x: u64 = 18446744073709551615\n let _ = x }");
+        ok("fn main() { let c = 'x'\n let _ = c == 'y' }");
+        assert_eq!(body_codes("let _: u8 = 256"), ["E0205"]);
+        assert_eq!(body_codes("let _: i8 = -129"), ["E0205"]);
+        assert_eq!(body_codes("let _ = 9223372036854775808"), ["E0205"]);
+        assert_eq!(body_codes("let _: f64 = 1"), ["E0202"]);
+        assert_eq!(body_codes("let _: i32 = 1.5"), ["E0202"]);
+    }
+
+    #[test]
+    fn mixed_numeric_types_are_errors() {
+        assert_eq!(
+            body_codes("let a: u8 = 1\n let b: i32 = 2\n let _ = a + b"),
+            ["E0202"]
+        );
+        assert_eq!(
+            body_codes("let a: f32 = 1.0\n let b: f64 = 2.0\n let _ = a + b"),
+            ["E0202"]
+        );
+        assert_eq!(
+            body_codes("let a: i64 = 1\n let b: f64 = 2.0\n let _ = a < b"),
+            ["E0202"]
+        );
+    }
+
+    #[test]
+    fn operator_applicability() {
+        assert_eq!(body_codes("let _ = true + true"), ["E0219"]);
+        assert_eq!(body_codes("let a: u8 = 1\n let _ = -a"), ["E0219"]);
+        assert_eq!(body_codes("let _: u32 = -1"), ["E0219"]);
+        assert_eq!(body_codes("let _ = -true"), ["E0219"]);
+        assert_eq!(body_codes("let _ = !1.5"), ["E0219"]);
+        assert_eq!(body_codes("let _ = 1.5 << 2"), ["E0219"]);
+        assert_eq!(body_codes("let _ = 'a' + 'b'"), ["E0219"]);
+        assert_eq!(body_codes("let _ = () < ()"), ["E0219"]);
+        ok("fn main() { let _ = 1.5 % 2.0\n let _ = true & false\n let _ = 'a' < 'b' }");
+        ok("fn main() { let a: u8 = 1\n let _ = a << 3\n let _ = 1 << a }");
+        ok("fn main() { var f = 1.5\n f *= 2.0\n var b: u16 = 1\n b %= 2 }");
+        assert_eq!(body_codes("var b = true\n b += true"), ["E0219"]);
+    }
+
+    #[test]
+    fn conversions() {
+        ok("fn main() { let a: u8 = 200\n let _: i64 = a.as_i64()\n let _: f32 = a.as_f32() }");
+        ok(
+            "fn main() { let _: i32 = 2.7.as_i32()\n let _: u32 = 'a'.as_u32()\n let _: char = 65.as_u8().as_char() }",
+        );
+        ok("fn main() { let _: int = true.as_int()\n let _: uint = 1.as_uint() }");
+        assert_eq!(body_codes("let _ = 1.as_char()"), ["E0226"]);
+        assert_eq!(body_codes("let _ = true.as_f64()"), ["E0226"]);
+        assert_eq!(body_codes("let _ = 1.5.as_char()"), ["E0226"]);
+        assert_eq!(body_codes("let _ = 'a'.as_f64()"), ["E0226"]);
+        assert_eq!(body_codes("let _ = 1.as_bool()"), ["E0226"]);
+        assert_eq!(body_codes("let _ = 1.as_foo()"), ["E0225"]);
+        assert_eq!(body_codes("let _ = 1.abs()"), ["E0225"]);
+        assert_eq!(body_codes("let _ = 1.as_i8(2)"), ["E0203"]);
+        assert_eq!(body_codes("let x = 1\n let _ = x.y"), ["E0224"]);
     }
 }
```

Create `crates/ferro_sema/src/expr.rs`:

```rust
//! Expression checking. Every expression is checked with an optional
//! *expected type* from its context (`expr_with`); number literals take their
//! type from it, and it flows into block tails, branches and `break` values.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::{Checker, LoopCx, LoopKind};
use crate::format::parse_format;
use crate::{Builtin, FmtPiece, MethodRes, Res, Ty, TyKind};

impl Checker<'_> {
    /// Checks `e` with no expected type.
    pub(crate) fn expr(&mut self, e: ExprId) -> Ty {
        self.expr_with(e, None)
    }

    /// Checks `e`, then requires its type to be `expected` (E0202).
    pub(crate) fn expect(&mut self, e: ExprId, expected: Ty) -> Ty {
        let ty = self.expr_with(e, Some(expected));
        let span = self.span(e);
        self.coerce(ty, expected, span);
        ty
    }

    /// Checks `e` and records its type. `expected` is a hint only: callers
    /// that require a type use `expect`.
    pub(crate) fn expr_with(&mut self, e: ExprId, expected: Option<Ty>) -> Ty {
        let ty = self.expr_inner(e, expected);
        self.t.expr_ty[e.0 as usize] = ty;
        ty
    }

    fn unsupported(&mut self, e: ExprId, what: &str) -> Ty {
        let span = self.span(e);
        self.err(
            Diagnostic::error("E0299", format!("{what} are not supported yet"))
                .primary(span, "not supported in this version of ferro"),
        );
        Ty::ERROR
    }

    fn expr_inner(&mut self, e: ExprId, expected: Option<Ty>) -> Ty {
        let span = self.span(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(v) => self.int_literal(*v as i128, span, expected),
            ExprKind::Float(_) => match expected {
                Some(Ty::F32) => Ty::F32,
                _ => Ty::F64,
            },
            ExprKind::Char(_) => Ty::CHAR,
            ExprKind::Str(_) => self.unsupported(e, "string values outside of `println`"),
            ExprKind::Bool(_) => Ty::BOOL,
            ExprKind::Unit => Ty::UNIT,
            ExprKind::Name(sym) => self.name_expr(e, *sym),
            ExprKind::Unary(op, a) => self.unary(e, *op, *a, expected),
            ExprKind::Binary(op, a, b) => self.binary(e, *op, *a, *b, expected),
            ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
            ExprKind::Call(callee, args) => self.call(e, *callee, args),
            ExprKind::MethodCall(recv, name, args) => self.method_call(e, *recv, *name, args),
            ExprKind::Field(base, name) => {
                let base_ty = self.expr(*base);
                if base_ty != Ty::ERROR {
                    let msg = format!(
                        "no field `{}` on type `{}`",
                        self.name(name.sym),
                        self.ty_name(base_ty)
                    );
                    self.err(Diagnostic::error("E0224", msg).primary(name.span, "unknown field"));
                }
                Ty::ERROR
            }
            ExprKind::If(cond, then, els) => {
                self.expect(*cond, Ty::BOOL);
                let then_ty = self.block(then, expected);
                match els {
                    Some(els) => {
                        let hint = if then_ty == Ty::NEVER {
                            expected
                        } else {
                            Some(then_ty)
                        };
                        let else_ty = self.expr_with(*els, hint);
                        let span = self.span(*els);
                        self.join(then_ty, else_ty, span)
                    }
                    None => {
                        let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
                        self.coerce(then_ty, Ty::UNIT, span);
                        Ty::UNIT
                    }
                }
            }
            ExprKind::While(cond, body) => {
                self.expect(*cond, Ty::BOOL);
                self.loops.push(LoopCx {
                    kind: LoopKind::While,
                    break_ty: None,
                    expected: None,
                });
                let ty = self.block(body, Some(Ty::UNIT));
                self.loops.pop();
                self.coerce(ty, Ty::UNIT, body.span);
                Ty::UNIT
            }
            ExprKind::Loop(body) => {
                self.loops.push(LoopCx {
                    kind: LoopKind::Loop,
                    break_ty: None,
                    expected,
                });
                let ty = self.block(body, Some(Ty::UNIT));
                let cx = self.loops.pop().unwrap();
                self.coerce(ty, Ty::UNIT, body.span);
                cx.break_ty.unwrap_or(Ty::NEVER)
            }
            ExprKind::Block(b) => self.block(b, expected),
            ExprKind::Break(value) => self.break_expr(span, *value),
            ExprKind::Continue => {
                if self.loops.is_empty() {
                    self.err(
                        Diagnostic::error("E0209", "`continue` outside of a loop")
                            .primary(span, ""),
                    );
                }
                Ty::NEVER
            }
            ExprKind::Return(value) => {
                let ret = self.ret_ty;
                match value {
                    Some(v) => {
                        self.expect(*v, ret);
                    }
                    None => {
                        self.coerce(Ty::UNIT, ret, span);
                    }
                }
                Ty::NEVER
            }
            ExprKind::Error => Ty::ERROR,
        }
    }

    // ----- literals ------------------------------------------------------

    /// An integer literal with value `value` (already negated for `-5`).
    /// Its type is the expected integer type, or `i64`.
    fn int_literal(&mut self, value: i128, span: Span, expected: Option<Ty>) -> Ty {
        let ty = match expected {
            Some(t) if self.t.tcx.is_int(t) => t,
            _ => Ty::I64,
        };
        let it = self.t.tcx.int_ty(ty).unwrap();
        // A negative literal of an unsigned type is reported as E0219 by
        // the caller, not as out of range.
        let negative_unsigned = !it.signed() && value < 0;
        if !negative_unsigned && (value < it.min() || value > it.max()) {
            let msg = format!("integer literal is out of range for `{}`", it.name());
            let label = format!(
                "the range of `{}` is {}..={}",
                it.name(),
                it.min(),
                it.max()
            );
            self.err(Diagnostic::error("E0205", msg).primary(span, label));
        }
        ty
    }

    /// True for literals whose type comes from context: `1`, `-1`, `1.5`.
    fn is_number_literal(&self, e: ExprId) -> bool {
        match &self.m.expr(e).kind {
            ExprKind::Int(_) | ExprKind::Float(_) => true,
            ExprKind::Unary(UnOp::Neg, a) => self.is_number_literal(*a),
            _ => false,
        }
    }

    // ----- operators -----------------------------------------------------

    fn op_error(&mut self, span: Span, op: &str, ty: Ty) {
        let msg = format!(
            "cannot apply operator `{op}` to type `{}`",
            self.ty_name(ty)
        );
        self.err(Diagnostic::error("E0219", msg).primary(span, ""));
    }

    fn unary(&mut self, e: ExprId, op: UnOp, a: ExprId, expected: Option<Ty>) -> Ty {
        let span = self.span(e);
        if op == UnOp::Neg
            && let ExprKind::Int(v) = self.m.expr(a).kind
        {
            // `-5` is one literal, so `-128` fits in `i8`.
            let ty = self.int_literal(-(v as i128), span, expected);
            self.t.expr_ty[a.0 as usize] = ty;
            if !self.t.tcx.int_ty(ty).unwrap().signed() {
                self.op_error(span, "-", ty);
            }
            return ty;
        }
        let ty = self.expr_with(a, expected);
        if matches!(ty, Ty::ERROR | Ty::NEVER) {
            return Ty::ERROR;
        }
        let ok = match (op, self.t.tcx.kind(ty)) {
            (UnOp::Neg, TyKind::Int(it)) => it.signed(),
            (UnOp::Neg, TyKind::Float(_)) => true,
            (UnOp::Not, TyKind::Int(_) | TyKind::Bool) => true,
            _ => false,
        };
        if !ok {
            self.op_error(span, op.as_str(), ty);
            return Ty::ERROR;
        }
        ty
    }

    /// Checks the two operands of a binary operator that must have the same
    /// type. A number literal on the left takes its type from the right
    /// (`2 + x`). Returns the operand type, or `None` after an error.
    fn same_type_operands(
        &mut self,
        e: ExprId,
        op: BinOp,
        a: ExprId,
        b: ExprId,
        expected: Option<Ty>,
    ) -> Option<Ty> {
        let swapped = self.is_number_literal(a) && !self.is_number_literal(b);
        let (first, second) = if swapped { (b, a) } else { (a, b) };
        let ty = self.expr_with(first, expected);
        if ty == Ty::ERROR {
            self.expr(second);
            return None;
        }
        if ty == Ty::NEVER {
            let other = self.expr_with(second, expected);
            return (other != Ty::ERROR).then_some(other);
        }
        if !self.operator_applies(op, ty) {
            // For `1 + true`, blame the right operand, as if the literal
            // had been checked first.
            let lit_ty = if swapped {
                self.expr(second)
            } else {
                Ty::ERROR
            };
            if swapped && self.operator_applies(op, lit_ty) {
                let span = self.span(first);
                self.coerce(ty, lit_ty, span);
            } else {
                let span = self.span(e);
                self.op_error(span, op.as_str(), ty);
                if !swapped {
                    self.expr(second);
                }
            }
            return None;
        }
        self.expect(second, ty);
        Some(ty)
    }

    fn operator_applies(&self, op: BinOp, ty: Ty) -> bool {
        use BinOp::*;
        let kind = self.t.tcx.kind(ty);
        match op {
            Add | Sub | Mul | Div | Rem => matches!(kind, TyKind::Int(_) | TyKind::Float(_)),
            BitAnd | BitOr | BitXor => matches!(kind, TyKind::Int(_) | TyKind::Bool),
            Shl | Shr => matches!(kind, TyKind::Int(_)),
            Lt | Le | Gt | Ge => matches!(
                kind,
                TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool
            ),
            Eq | Ne => matches!(
                kind,
                TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool | TyKind::Unit
            ),
            And | Or => matches!(kind, TyKind::Bool),
        }
    }

    fn binary(&mut self, e: ExprId, op: BinOp, a: ExprId, b: ExprId, expected: Option<Ty>) -> Ty {
        use BinOp::*;
        match op {
            And | Or => {
                self.expect(a, Ty::BOOL);
                self.expect(b, Ty::BOOL);
                Ty::BOOL
            }
            Shl | Shr => {
                // The shift amount may be any integer type.
                let ty = self.expr_with(a, expected);
                let amount = self.expr(b);
                let mut result = ty;
                if !matches!(ty, Ty::ERROR | Ty::NEVER) && !self.t.tcx.is_int(ty) {
                    let span = self.span(e);
                    self.op_error(span, op.as_str(), ty);
                    result = Ty::ERROR;
                }
                if !matches!(amount, Ty::ERROR | Ty::NEVER) && !self.t.tcx.is_int(amount) {
                    let span = self.span(b);
                    self.op_error(span, op.as_str(), amount);
                    result = Ty::ERROR;
                }
                result
            }
            Eq | Ne | Lt | Le | Gt | Ge => {
                self.same_type_operands(e, op, a, b, None);
                Ty::BOOL
            }
            Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor => self
                .same_type_operands(e, op, a, b, expected)
                .unwrap_or(Ty::ERROR),
        }
    }

    fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
        let lhs_span = self.span(lhs);
        let ExprKind::Name(sym) = self.m.expr(lhs).kind else {
            self.expr(rhs);
            self.err(
                Diagnostic::error("E0213", "invalid left-hand side of assignment")
                    .primary(lhs_span, "cannot assign to this expression"),
            );
            return Ty::UNIT;
        };
        let lhs_ty = self.name_expr(lhs, sym);
        self.t.expr_ty[lhs.0 as usize] = lhs_ty;
        if let Some(Res::Local(l)) = self.t.res.get(&lhs).copied() {
            let info = self.t.local(l).clone();
            if !info.mutable {
                let msg = format!("cannot assign to immutable variable `{}`", self.name(sym));
                self.err(
                    Diagnostic::error("E0208", msg)
                        .primary(lhs_span, "cannot assign")
                        .secondary(info.span, "declared here")
                        .hint("declare it with `var` to make it mutable"),
                );
            }
        }
        // Compound assignment exists only for `+ - * / %` (see the lexer).
        match op {
            Some(op) if lhs_ty != Ty::ERROR && !self.operator_applies(op, lhs_ty) => {
                self.op_error(lhs_span, &format!("{}=", op.as_str()), lhs_ty);
                self.expr(rhs);
            }
            _ => {
                self.expect(rhs, lhs_ty);
            }
        }
        Ty::UNIT
    }

    // ----- control flow --------------------------------------------------

    fn break_expr(&mut self, span: Span, value: Option<ExprId>) -> Ty {
        let hint = self
            .loops
            .last()
            .and_then(|cx| cx.break_ty.filter(|t| *t != Ty::NEVER).or(cx.expected));
        let value_ty = value.map(|v| self.expr_with(v, hint)).unwrap_or(Ty::UNIT);
        let Some(cx) = self.loops.last() else {
            self.err(Diagnostic::error("E0209", "`break` outside of a loop").primary(span, ""));
            return Ty::NEVER;
        };
        if value.is_some() && cx.kind == LoopKind::While {
            self.err(
                Diagnostic::error(
                    "E0210",
                    "`break` with a value is only allowed inside `loop`",
                )
                .primary(span, "cannot break with a value from `while`"),
            );
            return Ty::NEVER;
        }
        let cur = cx.break_ty.unwrap_or(Ty::NEVER);
        let joined = self.join(cur, value_ty, span);
        if !matches!(joined, Ty::NEVER | Ty::ERROR) {
            self.loops.last_mut().unwrap().break_ty = Some(joined);
        }
        Ty::NEVER
    }

    // ----- names and calls -----------------------------------------------

    pub(crate) fn lookup(&self, sym: Symbol) -> Option<Res> {
        for scope in self.scopes.iter().rev() {
            if let Some(&l) = scope.get(&sym) {
                return Some(Res::Local(l));
            }
        }
        if let Some(&f) = self.fn_by_name.get(&sym) {
            return Some(Res::Fn(f));
        }
        Some(Res::Builtin(match self.name(sym) {
            "print" => Builtin::Print,
            "println" => Builtin::Println,
            "eprintln" => Builtin::Eprintln,
            "panic" => Builtin::Panic,
            _ => return None,
        }))
    }

    fn name_expr(&mut self, e: ExprId, sym: Symbol) -> Ty {
        let span = self.span(e);
        match self.lookup(sym) {
            Some(Res::Local(l)) => {
                self.t.res.insert(e, Res::Local(l));
                self.t.local(l).ty
            }
            Some(_) => {
                let msg = format!(
                    "`{}` is a function and cannot be used as a value yet",
                    self.name(sym)
                );
                self.err(
                    Diagnostic::error("E0207", msg)
                        .primary(span, "")
                        .hint("did you mean to call it?"),
                );
                Ty::ERROR
            }
            None => {
                let msg = format!("cannot find value `{}` in this scope", self.name(sym));
                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
                Ty::ERROR
            }
        }
    }

    fn check_args_only(&mut self, args: &[ExprId]) {
        for a in args {
            self.expr(*a);
        }
    }

    fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId]) -> Ty {
        let span = self.span(callee);
        let ExprKind::Name(sym) = self.m.expr(callee).kind else {
            self.check_args_only(args);
            self.err(
                Diagnostic::error("E0214", "this expression cannot be called").primary(span, ""),
            );
            return Ty::ERROR;
        };
        self.t.expr_ty[callee.0 as usize] = Ty::UNIT;
        match self.lookup(sym) {
            None => {
                self.check_args_only(args);
                let msg = format!("cannot find function `{}` in this scope", self.name(sym));
                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
                Ty::ERROR
            }
            Some(Res::Local(_)) => {
                self.check_args_only(args);
                let msg = format!("`{}` is a variable, not a function", self.name(sym));
                self.err(Diagnostic::error("E0214", msg).primary(span, "not a function"));
                Ty::ERROR
            }
            Some(Res::Fn(id)) => {
                self.t.res.insert(callee, Res::Fn(id));
                let sig = self.t.fns[id.0 as usize].sig.clone();
                let what = format!("function `{}`", self.name(sym));
                self.check_call_args(call, &what, &sig.params, args);
                sig.ret
            }
            Some(Res::Builtin(b)) => {
                self.t.res.insert(callee, Res::Builtin(b));
                self.builtin_call(call, b, sym, args)
            }
        }
    }

    /// Checks call arguments against parameter types (E0203 on a count
    /// mismatch; extra arguments are still checked).
    fn check_call_args(&mut self, call: ExprId, what: &str, params: &[Ty], args: &[ExprId]) {
        if params.len() != args.len() {
            let msg = format!(
                "{what} takes {} argument(s) but {} were supplied",
                params.len(),
                args.len()
            );
            let call_span = self.span(call);
            self.err(Diagnostic::error("E0203", msg).primary(call_span, ""));
        }
        for (i, a) in args.iter().enumerate() {
            match params.get(i) {
                Some(&p) => {
                    self.expect(*a, p);
                }
                None => {
                    self.expr(*a);
                }
            }
        }
    }

    fn method_call(&mut self, e: ExprId, recv: ExprId, name: Ident, args: &[ExprId]) -> Ty {
        let recv_ty = self.expr(recv);
        if recv_ty == Ty::ERROR {
            self.check_args_only(args);
            return Ty::ERROR;
        }
        let method = self.name(name.sym).to_string();
        if let Some(target) = method
            .strip_prefix("as_")
            .and_then(crate::check::primitive_type)
        {
            self.check_call_args(e, &format!("method `{method}`"), &[], args);
            if !self.can_convert(recv_ty, target) {
                let msg = format!(
                    "cannot convert `{}` to `{}`",
                    self.ty_name(recv_ty),
                    self.ty_name(target)
                );
                self.err(Diagnostic::error("E0226", msg).primary(name.span, ""));
                return Ty::ERROR;
            }
            self.t.method.insert(e, MethodRes::Cast(target));
            return target;
        }
        self.check_args_only(args);
        let msg = format!(
            "no method named `{method}` found for type `{}`",
            self.ty_name(recv_ty)
        );
        self.err(Diagnostic::error("E0225", msg).primary(name.span, "method not found"));
        Ty::ERROR
    }

    /// The conversions `x.as_T()` allows (the same set as Rust's `as`
    /// between primitive types).
    fn can_convert(&self, from: Ty, to: Ty) -> bool {
        let numeric = |k: &TyKind| matches!(k, TyKind::Int(_) | TyKind::Float(_));
        match (self.t.tcx.kind(from), self.t.tcx.kind(to)) {
            (TyKind::Never, _) => true,
            (f, t) if numeric(f) && numeric(t) => true,
            (TyKind::Bool | TyKind::Char, TyKind::Int(_)) => true,
            (_, TyKind::Char) => from == Ty::U8 || from == Ty::CHAR,
            (TyKind::Bool, TyKind::Bool) => true,
            _ => false,
        }
    }

    fn builtin_call(&mut self, call: ExprId, b: Builtin, sym: Symbol, args: &[ExprId]) -> Ty {
        let call_span = self.span(call);
        let fname = self.name(sym).to_string();
        let lit = args.first().and_then(|a| match &self.m.expr(*a).kind {
            ExprKind::Str(s) => Some(s.clone()),
            _ => None,
        });
        let Some(lit) = lit else {
            self.check_args_only(args);
            self.err(
                Diagnostic::error(
                    "E0215",
                    format!("the first argument to `{fname}` must be a string literal"),
                )
                .primary(call_span, ""),
            );
            return if b == Builtin::Panic {
                Ty::NEVER
            } else {
                Ty::UNIT
            };
        };
        self.t.expr_ty[args[0].0 as usize] = Ty::UNIT;
        let fmt_span = self.span(args[0]);
        if b == Builtin::Panic {
            self.check_args_only(&args[1..]);
            if args.len() != 1 {
                self.err(
                    Diagnostic::error("E0217", "`panic` takes exactly one string literal")
                        .primary(call_span, ""),
                );
            }
            return Ty::NEVER;
        }
        let pieces = match parse_format(&lit) {
            Ok(p) => p,
            Err(msg) => {
                self.check_args_only(&args[1..]);
                self.err(
                    Diagnostic::error("E0216", format!("invalid format string: {msg}"))
                        .primary(fmt_span, ""),
                );
                return Ty::UNIT;
            }
        };
        let placeholders: Vec<bool> = pieces
            .iter()
            .filter_map(|p| match p {
                FmtPiece::Arg { debug } => Some(*debug),
                FmtPiece::Lit(_) => None,
            })
            .collect();
        if placeholders.len() != args.len() - 1 {
            self.err(
                Diagnostic::error(
                    "E0217",
                    format!(
                        "format string has {} placeholder(s) but {} argument(s) were supplied",
                        placeholders.len(),
                        args.len() - 1
                    ),
                )
                .primary(call_span, ""),
            );
        }
        for (i, a) in args[1..].iter().enumerate() {
            let ty = self.expr(*a);
            let debug = placeholders.get(i).copied().unwrap_or(true);
            if !debug && !self.displayable(ty) {
                let span = self.span(*a);
                let msg = format!("`{}` cannot be formatted with `{{}}`", self.ty_name(ty));
                self.err(
                    Diagnostic::error("E0218", msg)
                        .primary(span, "")
                        .hint("use `{:?}` for debug output"),
                );
            }
        }
        self.t.fmt.insert(call, pieces);
        Ty::UNIT
    }

    /// Types that `{}` can print: numbers, `bool` and `char`.
    fn displayable(&self, ty: Ty) -> bool {
        matches!(
            self.t.tcx.kind(ty),
            TyKind::Int(_)
                | TyKind::Float(_)
                | TyKind::Bool
                | TyKind::Char
                | TyKind::Never
                | TyKind::Error
        )
    }
}
```

Modify `crates/ferro_sema/src/format.rs`:

```diff
diff --git a/crates/ferro_sema/src/format.rs b/crates/ferro_sema/src/format.rs
index f056d76..e5ca3c8 100644
--- a/crates/ferro_sema/src/format.rs
+++ b/crates/ferro_sema/src/format.rs
@@ -4,7 +4,10 @@
 #[derive(Clone, Debug, PartialEq)]
 pub enum FmtPiece {
     Lit(String),
-    Arg,
+    /// A placeholder: `{}` (`debug: false`) or `{:?}` (`debug: true`).
+    Arg {
+        debug: bool,
+    },
 }
 
 pub fn parse_format(s: &str) -> Result<Vec<FmtPiece>, String> {
@@ -38,7 +41,9 @@ pub fn parse_format(s: &str) -> Result<Vec<FmtPiece>, String> {
                 if !lit.is_empty() {
                     pieces.push(FmtPiece::Lit(std::mem::take(&mut lit)));
                 }
-                pieces.push(FmtPiece::Arg);
+                pieces.push(FmtPiece::Arg {
+                    debug: !spec.is_empty(),
+                });
             }
             '}' => {
                 return Err("unmatched `}` in format string; use `}}` for a literal brace".into());
@@ -61,7 +66,12 @@ mod tests {
     fn parses_placeholders_and_escapes() {
         assert_eq!(
             parse_format("a {} b {:?}"),
-            Ok(vec![Lit("a ".into()), Arg, Lit(" b ".into()), Arg])
+            Ok(vec![
+                Lit("a ".into()),
+                Arg { debug: false },
+                Lit(" b ".into()),
+                Arg { debug: true }
+            ])
         );
         assert_eq!(parse_format("{{}}"), Ok(vec![Lit("{}".into())]));
         assert_eq!(parse_format(""), Ok(vec![]));
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 61690ac..1ee493a 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -2,11 +2,14 @@
 //! by `ExprId` that later stages read alongside the AST.
 
 mod check;
+mod expr;
 pub mod format;
 mod tables;
 mod ty;
 
 pub use check::{check, check_with};
 pub use format::FmtPiece;
-pub use tables::{Builtin, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Res, Tables};
-pub use ty::{Ty, TyCtx, TyKind};
+pub use tables::{
+    Builtin, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, MethodRes, Res, Tables,
+};
+pub use ty::{FloatTy, IntTy, Ty, TyCtx, TyKind};
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index b799c86..f82fc90 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -48,6 +48,13 @@ pub enum Res {
     Builtin(Builtin),
 }
 
+/// What a `receiver.name(args)` expression does.
+#[derive(Clone, Copy, Debug, PartialEq, Eq)]
+pub enum MethodRes {
+    /// `x.as_T()`: a primitive conversion to the given type.
+    Cast(Ty),
+}
+
 #[derive(Clone, Debug)]
 pub struct LocalInfo {
     pub name: Symbol,
@@ -81,6 +88,8 @@ pub struct Tables {
     pub expr_ty: Vec<Ty>,
     /// Resolution of every `Name` expression.
     pub res: HashMap<ExprId, Res>,
+    /// Resolution of every `MethodCall` expression.
+    pub method: HashMap<ExprId, MethodRes>,
     /// Type of every pattern, indexed by `PatId`.
     pub pat_ty: Vec<Ty>,
     /// The local introduced by each binding pattern.
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index c2313df..c18512c 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -8,25 +8,120 @@ use std::collections::HashMap;
 #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
 pub struct Ty(pub u32);
 
+#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
+pub enum IntTy {
+    I8,
+    I16,
+    I32,
+    I64,
+    U8,
+    U16,
+    U32,
+    U64,
+}
+
+impl IntTy {
+    pub const ALL: [IntTy; 8] = [
+        IntTy::I8,
+        IntTy::I16,
+        IntTy::I32,
+        IntTy::I64,
+        IntTy::U8,
+        IntTy::U16,
+        IntTy::U32,
+        IntTy::U64,
+    ];
+
+    pub fn name(self) -> &'static str {
+        match self {
+            IntTy::I8 => "i8",
+            IntTy::I16 => "i16",
+            IntTy::I32 => "i32",
+            IntTy::I64 => "i64",
+            IntTy::U8 => "u8",
+            IntTy::U16 => "u16",
+            IntTy::U32 => "u32",
+            IntTy::U64 => "u64",
+        }
+    }
+
+    pub fn bits(self) -> u32 {
+        match self {
+            IntTy::I8 | IntTy::U8 => 8,
+            IntTy::I16 | IntTy::U16 => 16,
+            IntTy::I32 | IntTy::U32 => 32,
+            IntTy::I64 | IntTy::U64 => 64,
+        }
+    }
+
+    pub fn signed(self) -> bool {
+        matches!(self, IntTy::I8 | IntTy::I16 | IntTy::I32 | IntTy::I64)
+    }
+
+    pub fn min(self) -> i128 {
+        if self.signed() {
+            -(1i128 << (self.bits() - 1))
+        } else {
+            0
+        }
+    }
+
+    pub fn max(self) -> i128 {
+        if self.signed() {
+            (1i128 << (self.bits() - 1)) - 1
+        } else {
+            (1i128 << self.bits()) - 1
+        }
+    }
+}
+
+#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
+pub enum FloatTy {
+    F32,
+    F64,
+}
+
+impl FloatTy {
+    pub fn name(self) -> &'static str {
+        match self {
+            FloatTy::F32 => "f32",
+            FloatTy::F64 => "f64",
+        }
+    }
+}
+
 /// The structure of a type. `Never` is the type of `return`, `break`,
 /// `continue` and `panic(...)`; it coerces to every type. `Error` marks an
 /// expression whose type could not be determined (an error was already
 /// reported).
 #[derive(Clone, Debug, PartialEq, Eq, Hash)]
 pub enum TyKind {
-    Int,
+    Int(IntTy),
+    Float(FloatTy),
     Bool,
+    /// A Unicode scalar value.
+    Char,
     Unit,
     Never,
     Error,
 }
 
 impl Ty {
-    pub const INT: Ty = Ty(0);
-    pub const BOOL: Ty = Ty(1);
-    pub const UNIT: Ty = Ty(2);
-    pub const NEVER: Ty = Ty(3);
-    pub const ERROR: Ty = Ty(4);
+    pub const I8: Ty = Ty(0);
+    pub const I16: Ty = Ty(1);
+    pub const I32: Ty = Ty(2);
+    pub const I64: Ty = Ty(3);
+    pub const U8: Ty = Ty(4);
+    pub const U16: Ty = Ty(5);
+    pub const U32: Ty = Ty(6);
+    pub const U64: Ty = Ty(7);
+    pub const F32: Ty = Ty(8);
+    pub const F64: Ty = Ty(9);
+    pub const BOOL: Ty = Ty(10);
+    pub const CHAR: Ty = Ty(11);
+    pub const UNIT: Ty = Ty(12);
+    pub const NEVER: Ty = Ty(13);
+    pub const ERROR: Ty = Ty(14);
 }
 
 /// Owns every type in a program. `TyCtx::new` pre-interns the primitive
@@ -49,9 +144,14 @@ impl TyCtx {
             kinds: vec![],
             map: HashMap::new(),
         };
+        for it in IntTy::ALL {
+            tcx.intern(TyKind::Int(it));
+        }
         for kind in [
-            TyKind::Int,
+            TyKind::Float(FloatTy::F32),
+            TyKind::Float(FloatTy::F64),
             TyKind::Bool,
+            TyKind::Char,
             TyKind::Unit,
             TyKind::Never,
             TyKind::Error,
@@ -75,11 +175,28 @@ impl TyCtx {
         &self.kinds[ty.0 as usize]
     }
 
-    /// The type as written in error messages, e.g. `i64`.
+    pub fn int_ty(&self, ty: Ty) -> Option<IntTy> {
+        match self.kind(ty) {
+            TyKind::Int(it) => Some(*it),
+            _ => None,
+        }
+    }
+
+    pub fn is_int(&self, ty: Ty) -> bool {
+        self.int_ty(ty).is_some()
+    }
+
+    pub fn is_float(&self, ty: Ty) -> bool {
+        matches!(self.kind(ty), TyKind::Float(_))
+    }
+
+    /// The type as written in error messages, e.g. `i64` or `f32`.
     pub fn display(&self, ty: Ty) -> String {
         match self.kind(ty) {
-            TyKind::Int => "i64".into(),
+            TyKind::Int(it) => it.name().into(),
+            TyKind::Float(ft) => ft.name().into(),
             TyKind::Bool => "bool".into(),
+            TyKind::Char => "char".into(),
             TyKind::Unit => "()".into(),
             TyKind::Never => "!".into(),
             TyKind::Error => "{error}".into(),
@@ -94,12 +211,25 @@ mod tests {
     #[test]
     fn primitives_have_fixed_ids() {
         let mut tcx = TyCtx::new();
-        assert_eq!(tcx.intern(TyKind::Int), Ty::INT);
+        assert_eq!(tcx.intern(TyKind::Int(IntTy::I64)), Ty::I64);
+        assert_eq!(tcx.intern(TyKind::Int(IntTy::U8)), Ty::U8);
+        assert_eq!(tcx.intern(TyKind::Float(FloatTy::F64)), Ty::F64);
         assert_eq!(tcx.intern(TyKind::Bool), Ty::BOOL);
+        assert_eq!(tcx.intern(TyKind::Char), Ty::CHAR);
         assert_eq!(tcx.intern(TyKind::Unit), Ty::UNIT);
         assert_eq!(tcx.intern(TyKind::Never), Ty::NEVER);
         assert_eq!(tcx.intern(TyKind::Error), Ty::ERROR);
-        assert_eq!(tcx.display(Ty::INT), "i64");
+        assert_eq!(tcx.display(Ty::I64), "i64");
+        assert_eq!(tcx.display(Ty::F32), "f32");
         assert_eq!(tcx.display(Ty::UNIT), "()");
     }
+
+    #[test]
+    fn integer_ranges() {
+        assert_eq!(IntTy::I8.min(), -128);
+        assert_eq!(IntTy::I8.max(), 127);
+        assert_eq!(IntTy::U8.max(), 255);
+        assert_eq!(IntTy::I64.min(), i64::MIN as i128);
+        assert_eq!(IntTy::U64.max(), u64::MAX as i128);
+    }
 }
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index 3ae3ae4..35b0f34 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -135,6 +135,10 @@ pub enum ExprKind {
     /// `lhs = rhs` (op is `None`) or `lhs op= rhs`.
     Assign(Option<BinOp>, ExprId, ExprId),
     Call(ExprId, Vec<ExprId>),
+    /// `receiver.name(args)`
+    MethodCall(ExprId, Ident, Vec<ExprId>),
+    /// `base.name`
+    Field(ExprId, Ident),
     /// `if cond { then } else <else>` where `else` is a `Block` or `If` expr.
     If(ExprId, Block, Option<ExprId>),
     While(ExprId, Block),
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index ed22616..de39b40 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -118,6 +118,18 @@ impl Dumper<'_> {
                 parts.extend(args.iter().map(|a| self.expr(*a)));
                 format!("({})", parts.join(" "))
             }
+            ExprKind::MethodCall(recv, name, args) => {
+                let mut parts = vec![
+                    "method".to_string(),
+                    self.expr(*recv),
+                    self.name(name.sym).to_string(),
+                ];
+                parts.extend(args.iter().map(|a| self.expr(*a)));
+                format!("({})", parts.join(" "))
+            }
+            ExprKind::Field(base, name) => {
+                format!("(. {} {})", self.expr(*base), self.name(name.sym))
+            }
             ExprKind::If(c, then, els) => match els {
                 Some(e) => format!(
                     "(if {} {} {})",
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index 0d50624..fc97ea4 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -411,26 +411,49 @@ impl Parser<'_> {
 
     fn parse_postfix(&mut self) -> Option<ExprId> {
         let mut expr = self.parse_primary()?;
-        while self.at(&TokenKind::LParen) {
-            self.bump();
-            let mut args = vec![];
-            loop {
-                self.skip_newlines();
-                if self.at(&TokenKind::RParen) {
-                    break;
+        loop {
+            match self.peek() {
+                TokenKind::LParen => {
+                    let (args, end) = self.parse_args()?;
+                    let span = self.span_of(expr).to(end);
+                    expr = self.alloc(ExprKind::Call(expr, args), span);
                 }
-                args.push(self.parse_expr()?);
-                self.skip_newlines();
-                if !self.eat(&TokenKind::Comma) {
-                    break;
+                TokenKind::Dot => {
+                    self.bump();
+                    let name = self.expect_ident("a field or method name")?;
+                    if self.at(&TokenKind::LParen) {
+                        let (args, end) = self.parse_args()?;
+                        let span = self.span_of(expr).to(end);
+                        expr = self.alloc(ExprKind::MethodCall(expr, name, args), span);
+                    } else {
+                        let span = self.span_of(expr).to(name.span);
+                        expr = self.alloc(ExprKind::Field(expr, name), span);
+                    }
                 }
+                _ => return Some(expr),
+            }
+        }
+    }
+
+    /// `( expr, ... )` with optional newlines and a trailing comma. Returns
+    /// the arguments and the span of the closing `)`.
+    fn parse_args(&mut self) -> Option<(Vec<ExprId>, Span)> {
+        self.expect(TokenKind::LParen)?;
+        let mut args = vec![];
+        loop {
+            self.skip_newlines();
+            if self.at(&TokenKind::RParen) {
+                break;
             }
+            args.push(self.parse_expr()?);
             self.skip_newlines();
-            let end = self.expect(TokenKind::RParen)?;
-            let span = self.span_of(expr).to(end);
-            expr = self.alloc(ExprKind::Call(expr, args), span);
+            if !self.eat(&TokenKind::Comma) {
+                break;
+            }
         }
-        Some(expr)
+        self.skip_newlines();
+        let end = self.expect(TokenKind::RParen)?;
+        Some((args, end))
     }
 
     fn parse_primary(&mut self) -> Option<ExprId> {
@@ -606,6 +629,12 @@ mod tests {
         );
         assert_eq!(body("f(\n  1,\n  2,\n)"), "(block => (call f 1 2))");
         assert_eq!(body("f()"), "(block => (call f))");
+        assert_eq!(body("x.as_u8()"), "(block => (method x as_u8))");
+        assert_eq!(
+            body("f(x).a.b(1, 2)"),
+            "(block => (method (. (call f x) a) b 1 2))"
+        );
+        assert_eq!(body("x\n  .as_f64()"), "(block => (method x as_f64))");
     }
 
     #[test]
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including the six new run tests (under cc, tcc and the sanitizers) and `numeric_errors.fe`.

- [ ] **Step 5: Update the language documentation**

Update the lexical, values, expressions, printing and errors chapters, and the README status table.

Modify `docs/language/01-lexical-structure.md`:

```diff
diff --git a/docs/language/01-lexical-structure.md b/docs/language/01-lexical-structure.md
index ced8d12..220f16c 100644
--- a/docs/language/01-lexical-structure.md
+++ b/docs/language/01-lexical-structure.md
@@ -51,13 +51,13 @@ else {
 | Kind | Examples |
 |---|---|
 | Integer | `42`, `1_000_000`, `0xff`, `0b1010`, `0o17` |
-| Float (*planned*) | `1.5`, `2e3`, `1e-9` |
+| Float | `1.5`, `2e3`, `1e-9` |
 | Boolean | `true`, `false` |
-| Character (*planned*) | `'a'`, `'\n'`, `'\u{e9}'` |
+| Character | `'a'`, `'\n'`, `'\u{e9}'` |
 | String | `"hello"`, `"tab\there"`, `"quote: \""` |
 | Unit | `()` |
 
-`_` may separate digits anywhere in a number. An integer literal must fit in 64 bits (otherwise you get error E0003). `0..10` lexes as a range, not as a float.
+`_` may separate digits anywhere in a number. An integer literal must fit in 64 bits (otherwise you get error E0003), and its type must be able to hold it (E0205; see [number literals](02-values-and-variables.md#number-literals-take-their-type-from-context)). `0..10` lexes as a range, not as a float, and `1.abs()` is a method call on `1`, because a `.` starts a fraction only when a digit follows it.
 
 String and character escapes: `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, `\'` and `\u{XXXX}` (1–6 hex digits giving a Unicode scalar value).
 
```

Modify `docs/language/02-values-and-variables.md`:

````diff
diff --git a/docs/language/02-values-and-variables.md b/docs/language/02-values-and-variables.md
index db80aaf..193d856 100644
--- a/docs/language/02-values-and-variables.md
+++ b/docs/language/02-values-and-variables.md
@@ -4,13 +4,52 @@
 
 | Type | Values | Notes |
 |---|---|---|
-| `int` | −2⁶³ … 2⁶³−1 | Another name for `i64` |
+| `i8` `i16` `i32` `i64` | signed integers of 8 to 64 bits | `int` is another name for `i64` |
+| `u8` `u16` `u32` `u64` | unsigned integers of 8 to 64 bits | `uint` is another name for `u64` |
+| `f32` `f64` | IEEE 754 floating point | |
 | `bool` | `true`, `false` | |
+| `char` | one Unicode scalar value, e.g. `'a'`, `'é'`, `'\u{1F600}'` | 32 bits |
 | `()` | `()` | "Unit": the type of expressions that produce no useful value |
 
-Error messages print `int` as `i64`, because they are the same type. The smallest `int` can't be written as a single literal (the literal `9223372036854775808` is out of range before the `-` applies), so write `-9223372036854775807 - 1`.
+Error messages print `int` as `i64` and `uint` as `u64`, because they are the same types.
 
-There is **no nil** and there are **no implicit conversions**: an `int` is never silently treated as a `bool`, or the other way round. Other integer widths, `f64`, `char`, structs, enums, `String`, `Vec`, `Option` and `Result` are *planned*.
+### Number literals take their type from context
+
+A literal such as `5` or `2.5` has no fixed type. It takes the type its context expects, and defaults to `i64` (integers) or `f64` (floats) when nothing constrains it:
+
+```ferro
+let a = 5             // i64
+let b: u8 = 5         // u8
+let c: f32 = 2.5      // f32
+let d = b + 1         // u8: `1` takes the type of `b`
+let e = 1 + b         // u8 as well
+fn half(x: u16) -> u16 { x / 2 }
+let f = half(10)      // `10` is a u16 argument
+```
+
+A literal that doesn't fit its type is an error (E0205): `let x: u8 = 256`. A minus sign in front of a literal is part of the literal, so `let x: i8 = -128` and `let m = -9223372036854775808` (the smallest `i64`) both work. An integer literal can never be a float: `let x: f64 = 1` is an error; write `1.0`.
+
+### No implicit conversions
+
+There is **no nil** and there are **no implicit conversions**. Both operands of an arithmetic operator must have the same type, so `a + b` with `a: u8` and `b: i32` is an error (E0202). Convert explicitly with an `as_` method:
+
+| Method | Converts to |
+|---|---|
+| `x.as_i8()` … `x.as_i64()`, `x.as_int()` | a signed integer |
+| `x.as_u8()` … `x.as_u64()`, `x.as_uint()` | an unsigned integer |
+| `x.as_f32()`, `x.as_f64()` | a float |
+| `x.as_char()` | a `char`; only from `u8` |
+
+The conversions behave like Rust's `as`:
+
+- Integer to integer keeps the low bits: `300.as_u8()` is `44` and `(-1).as_u32()` is `4294967295`.
+- Float to integer drops the fraction (rounding toward zero) and saturates at the target's limits: `2.9.as_i64()` is `2`, `1e10.as_i32()` is `2147483647`, `(-5.0).as_u8()` is `0`. NaN becomes `0`.
+- Integer to float rounds to the nearest representable value.
+- `bool` and `char` convert to any integer type (`true.as_int()` is `1`, `'A'.as_u32()` is `65`).
+
+Other conversions, such as `bool` to `f64` or `char` to `f64`, are errors (E0226). A method call binds tighter than a minus sign, so `-5.0.as_u8()` means `-(5.0.as_u8())`; write `(-5.0).as_u8()`.
+
+Structs, enums, tuples, `String`, `Vec`, `Option` and `Result` are *planned*.
 
 ## `let` and `var`
 
@@ -28,6 +67,7 @@ The compiler infers the type from the initializer. You can also write it out:
 ```ferro
 let limit: int = 100
 let done: bool = false
+let ratio: f64 = 0.75
 ```
 
 Every variable must be initialized when it is declared.
````

Modify `docs/language/03-expressions-and-operators.md`:

````diff
diff --git a/docs/language/03-expressions-and-operators.md b/docs/language/03-expressions-and-operators.md
index b677fc7..e13b273 100644
--- a/docs/language/03-expressions-and-operators.md
+++ b/docs/language/03-expressions-and-operators.md
@@ -6,17 +6,19 @@
 |---|---|---|---|
 | 1 | `\|\|` | `bool` | `bool` (short-circuit) |
 | 2 | `&&` | `bool` | `bool` (short-circuit) |
-| 3 | `==` `!=` | two values of the same type | `bool` |
-| 3 | `<` `<=` `>` `>=` | `int` | `bool` |
-| 4 | `\|` | `int` | `int` (bitwise or) |
-| 5 | `^` | `int` | `int` (bitwise xor) |
-| 6 | `&` | `int` | `int` (bitwise and) |
-| 7 | `<<` `>>` | `int` | `int` (shifts; `>>` is arithmetic) |
-| 8 | `+` `-` | `int` | `int` |
-| 9 | `*` `/` `%` | `int` | `int` |
-| prefix | `-` | `int` | `int` |
-| prefix | `!` | `bool` or `int` | logical not for `bool`, bitwise not for `int` |
-| postfix | `f(args)` | | a function call |
+| 3 | `==` `!=` | two values of the same number type, `bool`, `char` or `()` | `bool` |
+| 3 | `<` `<=` `>` `>=` | two values of the same number type, `bool` or `char` | `bool` |
+| 4 | `\|` | integers or `bool` | same type (bitwise or) |
+| 5 | `^` | integers or `bool` | same type (bitwise xor) |
+| 6 | `&` | integers or `bool` | same type (bitwise and) |
+| 7 | `<<` `>>` | an integer, shifted by any integer type | the left type (`>>` is arithmetic for signed types) |
+| 8 | `+` `-` | numbers of the same type | same type |
+| 9 | `*` `/` `%` | numbers of the same type | same type |
+| prefix | `-` | a signed integer or a float | same type |
+| prefix | `!` | `bool` or an integer | logical not for `bool`, bitwise not for integers |
+| postfix | `f(args)`, `x.method(args)` | | a call; see [conversions](02-values-and-variables.md#no-implicit-conversions) for the `as_` methods |
+
+Using an operator on a type it doesn't support, such as `true + true` or `-x` with `x: u8`, is error E0219. Both sides of a binary operator must have the same type, except for the shift amount.
 
 Binary operators group left to right: `10 - 4 - 3` is `(10 - 4) - 3`. Use parentheses to override precedence.
 
@@ -28,7 +30,7 @@ Assignment is an expression of type `()`, so assignments don't chain: `a = b = 1
 if n != 0 && total / n > 10 { ... }   // no division when n is 0
 ```
 
-Integer `/` truncates toward zero and `%` takes the sign of the left operand: `-7 / 2` is `-3` and `-7 % 2` is `-1`. For what happens on overflow or division by zero, see [chapter 5](05-printing-panics-and-overflow.md#runtime-checks).
+Integer `/` truncates toward zero and `%` takes the sign of the left operand: `-7 / 2` is `-3` and `-7 % 2` is `-1`. Float `%` is the remainder of truncated division too: `7.5 % 2.0` is `1.5`. Float division by zero doesn't panic; it produces `inf`, `-inf` or `NaN` as IEEE 754 specifies. For what happens on overflow or division by zero, see [chapter 5](05-printing-panics-and-overflow.md#runtime-checks).
 
 ## Evaluation order
 
````

Modify `docs/language/05-printing-panics-and-overflow.md`:

````diff
diff --git a/docs/language/05-printing-panics-and-overflow.md b/docs/language/05-printing-panics-and-overflow.md
index 5c60671..d932c9b 100644
--- a/docs/language/05-printing-panics-and-overflow.md
+++ b/docs/language/05-printing-panics-and-overflow.md
@@ -10,8 +10,8 @@
 
 The first argument must be a **string literal** containing a format string:
 
-- `{}` is replaced by the next argument;
-- `{:?}` is accepted too, and today prints the same as `{}` (it will show debug output for structs and enums once those exist);
+- `{}` is replaced by the next argument, formatted for display;
+- `{:?}` is replaced by the next argument, formatted for debugging;
 - `{{` and `}}` print a literal `{` or `}`.
 
 ```ferro
@@ -19,7 +19,20 @@ println("{} + {} = {}", 2, 3, 2 + 3)    // 2 + 3 = 5
 println("{{}} {}", true)                 // {} true
 ```
 
-The number of placeholders must match the number of arguments (E0217). Arguments can be `int` or `bool`; `()` cannot be printed (E0218).
+The number of placeholders must match the number of arguments (E0217). `{}` accepts numbers, `bool` and `char`; `{:?}` also accepts `()`. Using `{}` on any other type is error E0218.
+
+### How values print
+
+| Type | `{}` | `{:?}` |
+|---|---|---|
+| integers | `42`, `-7` | same |
+| `bool` | `true` | same |
+| `char` | `a` | `'a'`, with escapes: `'\n'`, `'\''` |
+| floats | shortest form that reads back exactly, never in scientific notation: `2`, `0.1`, `100000000000000000000`, `0.0000001` | always has a fractional part: `2.0`; scientific notation below `1e-4` or from `1e16` up: `1e20`, `1e-7` |
+| special floats | `inf`, `-inf`, `NaN`, `-0` | `inf`, `-inf`, `NaN`, `-0.0` |
+| `()` | (not allowed) | `()` |
+
+These match what Rust prints for the same values.
 
 ## `panic`
 
@@ -45,8 +58,10 @@ Integer overflow depends on the build mode:
 | Operation | Debug build (default) | Release build (`--release`) |
 |---|---|---|
 | `+` `-` `*` overflow | panics (`attempt to add with overflow`, ...) | wraps around (two's complement) |
-| `-x` where `x` is the minimum `int` | panics | wraps (stays the minimum) |
+| `-x` where `x` is the type's minimum | panics | wraps (stays the minimum) |
 | `minimum / -1`, `minimum % -1` | panics | `minimum` / `0` |
-| shift by a negative amount or by ≥ 64 | panics | the amount is masked to 0–63 |
+| shift by a negative amount or by at least the type's width | panics | the amount is masked to the width (e.g. 0–7 for `u8`) |
+
+The checks apply to every integer type at its own width: `var x: u8 = 255; x += 1` panics in a debug build and gives `0` in a release build. Float arithmetic never panics. Conversions with `as_` never panic either (they truncate or saturate; see [chapter 2](02-values-and-variables.md#no-implicit-conversions)).
 
 Like Rust, debug builds catch overflow bugs while you develop, and release builds don't pay for the checks.
````

Modify `docs/language/07-errors.md`:

```diff
diff --git a/docs/language/07-errors.md b/docs/language/07-errors.md
index 591e200..8aeabe4 100644
--- a/docs/language/07-errors.md
+++ b/docs/language/07-errors.md
@@ -38,8 +38,8 @@ The compiler reports as many independent errors as it can in one run.
 | E0201 | Unknown variable or function name |
 | E0202 | Mismatched types: the message says what was expected and what was found |
 | E0203 | Wrong number of arguments in a function call |
-| E0204 | Unknown type name (today only `int`, `i64`, `bool` and `()` exist) |
-| E0205 | An integer literal larger than the maximum `int` |
+| E0204 | Unknown type name |
+| E0205 | An integer literal out of range for its type, e.g. `let x: u8 = 256` |
 | E0206 | The same name used for two parameters of one function |
 | E0207 | A function name used as a value without calling it |
 | E0208 | Assignment to a `let` variable; declare it with `var` to make it mutable |
@@ -52,7 +52,11 @@ The compiler reports as many independent errors as it can in one run.
 | E0215 | `print`/`println`/`eprintln`/`panic` whose first argument isn't a string literal |
 | E0216 | A malformed format string (an unclosed `{`, or a stray `}`) |
 | E0217 | The number of placeholders doesn't match the number of arguments, or `panic` got more than one argument |
-| E0218 | Trying to print `()` |
-| E0299 | A feature that isn't supported yet (e.g. float or string values) |
+| E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()` |
+| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true` or `-x` with `x: u8` |
+| E0224 | Accessing a field that doesn't exist |
+| E0225 | Calling a method that doesn't exist |
+| E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
+| E0299 | A feature that isn't supported yet (e.g. string values) |
 
 Ownership errors (E03xx) and pattern errors (E04xx) arrive with Plans 3 and 2.
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index d184ecf..0d063b4 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -30,7 +30,7 @@ $ ferro run fib.fe
 ## Chapters
 
 1. [Lexical structure](01-lexical-structure.md): source files, comments, line breaks, literals, keywords
-2. [Values and variables](02-values-and-variables.md): types, `let` and `var`, assignment, scope
+2. [Values and variables](02-values-and-variables.md): types, number literals, conversions, `let` and `var`, assignment, scope
 3. [Expressions and operators](03-expressions-and-operators.md): arithmetic, comparison, logic, precedence, blocks
 4. [Functions and control flow](04-functions-and-control-flow.md): `fn`, `if`, `while`, `loop`, `break`, `continue`, `return`
 5. [Printing, panics and overflow](05-printing-panics-and-overflow.md): `print`, `println`, format strings, `panic`, runtime checks
@@ -43,6 +43,7 @@ $ ferro run fib.fe
 |---|---|
 | Lexer: comments, newline rules, all literal forms | Implemented |
 | `int` (`i64`), `bool`, `()` | Implemented |
+| All integer widths, `f32`/`f64`, `char`, `as_` conversions | Implemented |
 | Functions, `let`/`var`, `if`/`while`/`loop` | Implemented |
 | `print`/`println`/`eprintln`, `panic` | Implemented |
 | Overflow and division checks | Implemented |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: all integer widths, f32/f64, char, literal inference, as_ conversions"
```

---

### Task 3: Tuples, places with projections in FIR, and `{:?}` for compound types

Adds tuple values, tuple types and tuple patterns, and the machinery every compound type uses.

- **Syntax:** `(a, b)`, `(a,)`, `()`, types `(int, bool)`, patterns `let (a, (b, _)) = t`, and field access `t.0` (the lexer produces an integer token after `.`, so `t.0.1` works).
- **FIR places:** `Place { local, proj: Vec<Proj> }` with `Proj::Field(u32)`. Expressions that denote memory (`t.1.0`) lower to places, so assignment to a field works (`t.1 = 5`). Values are built with `Rvalue::Aggregate(Ty, Vec<Operand>)`.
- **Codegen:** the new `types.rs` gives each tuple type a C struct (`ferro_tup<id>` with fields `f0, f1, ...`), emitted in dependency order, and a generated `{:?}` printer `ferro_dbg_<type>`. Aggregates are C compound literals, so `t = (t.1, t.0)` reads both fields before writing.
- **Docs:** chapters 06/07 move to 10/11 to make room for the data-type chapters.

**Files:**
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Create: `crates/ferro_codegen_c/src/types.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lib.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/lexer.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Create: `docs/language/06-tuples.md`
- Rename: `docs/language/06-the-ferro-tool.md` → `docs/language/10-the-ferro-tool.md`
- Rename: `docs/language/07-errors.md` → `docs/language/11-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/tuple_errors.fe`
- Test: `tests/run/tuples.fe`

**Interfaces:**
- Consumes: Task 2's typed expressions and `{:?}` (`FmtPiece::Arg { debug }`).
- Produces:
  - `TyKind::Tuple(Vec<Ty>)`, `TyCtx::{tuple_elems(Ty) -> Option<&[Ty]>, all() -> impl Iterator<Item = Ty>}`.
  - AST: `ExprKind::{Tuple(Vec<ExprId>), TupleField(ExprId, u32, Span)}`, `PatKind::Tuple(Vec<PatId>)`, `TypeExprKind::Tuple(Vec<TypeExpr>)`; parser helper `parse_parenthesized(item) -> Option<(Vec<T>, bool /*trailing comma*/, Span)>`.
  - FIR: `Proj::Field(u32)`, `Place { local, proj }` with `Place::{local(Local), project(Proj)}`, `Rvalue::Aggregate(Ty, Vec<Operand>)`, `FirFn::{place_ty, operand_ty}`, `fir::{project_ty(&TyCtx, Ty, Proj) -> Option<Ty>, field_tys(&TyCtx, Ty) -> Option<Vec<Ty>>}`.
  - Lowering: `place_of(ExprId) -> Place`, `lower_into(&Place, ExprId)`, `bind_irrefutable(PatId, &Place)`.
  - Codegen `types.rs`: `c_type(&FirModule, Ty) -> String`, `field_name(&FirModule, Ty, u32) -> String`, `emit_types(&FirModule, &mut String)`, `write_value(&FirModule, stream, value, Ty, debug) -> String`.

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below.

Create `tests/fail/tuple_errors.fe`:

```ferro
fn main() {
    let t = (1, true)
    let _ = t.2 // error: E0224 @ 3
    t.0 = 5 // error: E0208 @ 4
    let (a, b, c) = t // error: E0202 @ 5
    println("{}", t) // error: E0218 @ 6
    let _: (int, int) = t // error: E0202 @ 7
}
```

Create `tests/run/tuples.fe`:

```ferro
fn divmod(a: int, b: int) -> (int, int) {
    (a / b, a % b)
}

fn swap(p: (int, bool)) -> (bool, int) {
    (p.1, p.0)
}

fn main() {
    let (q, r) = divmod(17, 5)
    println("{} {}", q, r)
    let t = divmod(9, 4)
    println("{} {}", t.0, t.1)
    println("{:?}", swap((7, true)))
    var pair = (1, 2)
    pair = (pair.1, pair.0)
    println("{:?}", pair)
    pair.0 += 10
    println("{:?}", pair)
    let nested: (u8, (f64, char), ()) = (255, (2.5, 'z'), ())
    println("{:?} {}", nested, nested.1.0)
    let one = (42,)
    println("{:?} {}", one, one.0)
    let (_, (x, _), _) = nested
    println("{:?}", x)
}

// expect:
// 3 2
// 2 1
// (true, 7)
// (2, 1)
// (12, 1)
// (255, (2.5, 'z'), ()) 2.5
// (42,) 42
// 2.5
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: the new `tests/run` / `tests/fail` programs fail (`failed to compile`, or an `expected [...] got [...]` mismatch); existing tests still pass.

- [ ] **Step 3: Implement**

Apply the changes below; `crates/ferro_codegen_c/src/types.rs` is new.

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 3da3083..1e0e0f3 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -5,6 +5,10 @@ use std::fmt::Write;
 use ferro_diag::{SourceFile, Span};
 use ferro_fir::*;
 
+mod types;
+
+use types::{c_type, field_name, int_c_type, write_value};
+
 pub struct CodegenOptions {
     /// Panic on integer overflow (debug builds). When false, arithmetic wraps.
     pub checked: bool,
@@ -15,6 +19,7 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
     out.push_str("/* Generated by ferro. Do not edit. */\n");
     let _ = writeln!(out, "#define FERRO_CHECKED {}", opts.checked as u8);
     out.push_str("#include \"ferro_rt.h\"\n\n");
+    types::emit_types(m, &mut out);
     for f in &m.fns {
         let _ = writeln!(out, "{};", signature(m, f));
     }
@@ -36,30 +41,6 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
     out
 }
 
-fn c_type(m: &FirModule, ty: Ty) -> &'static str {
-    match m.tcx.kind(ty) {
-        TyKind::Int(it) => int_c_type(*it),
-        TyKind::Float(FloatTy::F32) => "float",
-        TyKind::Float(FloatTy::F64) => "double",
-        TyKind::Bool => "bool",
-        TyKind::Char => "uint32_t",
-        TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit",
-    }
-}
-
-fn int_c_type(it: IntTy) -> &'static str {
-    match it {
-        IntTy::I8 => "int8_t",
-        IntTy::I16 => "int16_t",
-        IntTy::I32 => "int32_t",
-        IntTy::I64 => "int64_t",
-        IntTy::U8 => "uint8_t",
-        IntTy::U16 => "uint16_t",
-        IntTy::U32 => "uint32_t",
-        IntTy::U64 => "uint64_t",
-    }
-}
-
 /// A C expression for an integer constant of type `it`.
 fn int_const(it: IntTy, v: i128) -> String {
     match it {
@@ -147,9 +128,24 @@ impl FnGen<'_> {
         c_string(&self.file.location(span.lo))
     }
 
+    /// The C lvalue for a place, e.g. `_3.f1.f0`.
+    fn place(&self, p: &Place) -> String {
+        let mut out = format!("_{}", p.local.0);
+        let mut ty = self.f.local_ty(p.local);
+        for proj in &p.proj {
+            match proj {
+                Proj::Field(i) => {
+                    let _ = write!(out, ".{}", field_name(self.m, ty, *i));
+                }
+            }
+            ty = project_ty(&self.m.tcx, ty, *proj).expect("projection checked by validate");
+        }
+        out
+    }
+
     fn operand(&self, op: &Operand) -> String {
         match op {
-            Operand::Copy(p) => format!("_{}", p.local.0),
+            Operand::Copy(p) => self.place(p),
             Operand::Const(c, ty) => match (c, self.m.tcx.kind(*ty)) {
                 (Const::Int(v), TyKind::Int(it)) => int_const(*it, *v),
                 (Const::Float(v), TyKind::Float(ft)) => float_const(*ft, *v),
@@ -162,7 +158,7 @@ impl FnGen<'_> {
     }
 
     fn ty(&self, op: &Operand) -> Ty {
-        self.f.operand_ty(op)
+        self.f.operand_ty(&self.m.tcx, op)
     }
 
     /// The `ferro_<op>_<suffix>` helper suffix for an integer type.
@@ -186,6 +182,12 @@ impl FnGen<'_> {
         match rv {
             Rvalue::Use(op) => self.operand(op),
             Rvalue::Cast(op, ty) => self.cast(op, *ty),
+            Rvalue::Aggregate(ty, ops) => {
+                // A compound literal evaluates every operand before the
+                // assignment, so `t = (t.1, t.0)` works.
+                let ops: Vec<String> = ops.iter().map(|o| self.operand(o)).collect();
+                format!("(({}){{ {} }})", c_type(self.m, *ty), ops.join(", "))
+            }
             Rvalue::Unary(UnOp::Neg, a) => match self.int_suffix(self.ty(a)) {
                 Some(sfx) => format!("ferro_neg_{sfx}({}, {})", self.operand(a), self.loc(span)),
                 None => format!("(-{})", self.operand(a)),
@@ -234,26 +236,10 @@ impl FnGen<'_> {
         }
     }
 
-    /// A C statement that prints `op` with `{}` (`debug: false`) or `{:?}`.
-    fn write_value(&self, stream: &str, op: &Operand, debug: bool) -> String {
-        let v = self.operand(op);
-        match self.m.tcx.kind(self.ty(op)) {
-            TyKind::Int(it) if it.signed() => format!("ferro_write_i64({stream}, (int64_t){v});"),
-            TyKind::Int(_) => format!("ferro_write_u64({stream}, (uint64_t){v});"),
-            TyKind::Float(FloatTy::F64) => format!("ferro_write_f64({stream}, {v}, {debug});"),
-            TyKind::Float(FloatTy::F32) => format!("ferro_write_f32({stream}, {v}, {debug});"),
-            TyKind::Char => format!("ferro_write_char({stream}, {v}, {debug});"),
-            TyKind::Bool => format!("ferro_write_bool({stream}, {v});"),
-            TyKind::Unit | TyKind::Never | TyKind::Error => {
-                format!("ferro_write_str({stream}, \"()\", 2);")
-            }
-        }
-    }
-
     fn statement(&mut self, s: &Statement) {
         let StatementKind::Assign(place, rv) = &s.kind;
         let rhs = self.rvalue(rv, s.span);
-        let _ = writeln!(self.out, "    _{} = {rhs};", place.local.0);
+        let _ = writeln!(self.out, "    {} = {rhs};", self.place(place));
     }
 
     fn terminator(&mut self, t: &Terminator) {
@@ -296,8 +282,8 @@ impl FnGen<'_> {
                         let args: Vec<String> = args.iter().map(|a| self.operand(a)).collect();
                         let _ = writeln!(
                             self.out,
-                            "    _{} = f_{}({});",
-                            dest.local.0,
+                            "    {} = f_{}({});",
+                            self.place(dest),
                             self.m.fns[*i].name,
                             args.join(", ")
                         );
@@ -320,7 +306,13 @@ impl FnGen<'_> {
                                 }
                                 FmtPiece::Arg { debug } => {
                                     let a = args.next().expect("placeholder count checked by sema");
-                                    self.write_value(stream, a, *debug)
+                                    write_value(
+                                        self.m,
+                                        stream,
+                                        &self.operand(a),
+                                        self.ty(a),
+                                        *debug,
+                                    )
                                 }
                             };
                             let _ = writeln!(self.out, "    {line}");
@@ -328,7 +320,7 @@ impl FnGen<'_> {
                         if *newline {
                             let _ = writeln!(self.out, "    ferro_write_newline({stream});");
                         }
-                        let _ = writeln!(self.out, "    _{} = 0;", dest.local.0);
+                        let _ = writeln!(self.out, "    {} = 0;", self.place(dest));
                     }
                     Callee::Panic { message } => {
                         let _ = writeln!(
```

Create `crates/ferro_codegen_c/src/types.rs`:

```rust
//! C representations of Ferro types: type names, type definitions for
//! compound types, and the generated `{:?}` printers.

use std::collections::HashSet;
use std::fmt::Write;

use ferro_fir::*;

/// The C type that represents `ty`.
pub(crate) fn c_type(m: &FirModule, ty: Ty) -> String {
    match m.tcx.kind(ty) {
        TyKind::Int(it) => int_c_type(*it).to_string(),
        TyKind::Float(FloatTy::F32) => "float".to_string(),
        TyKind::Float(FloatTy::F64) => "double".to_string(),
        TyKind::Bool => "bool".to_string(),
        TyKind::Char => "uint32_t".to_string(),
        TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit".to_string(),
        TyKind::Tuple(_) => format!("ferro_tup{}", ty.0),
    }
}

pub(crate) fn int_c_type(it: IntTy) -> &'static str {
    match it {
        IntTy::I8 => "int8_t",
        IntTy::I16 => "int16_t",
        IntTy::I32 => "int32_t",
        IntTy::I64 => "int64_t",
        IntTy::U8 => "uint8_t",
        IntTy::U16 => "uint16_t",
        IntTy::U32 => "uint32_t",
        IntTy::U64 => "uint64_t",
    }
}

/// The C member name of field `i` of a value of type `ty`.
pub(crate) fn field_name(_m: &FirModule, _ty: Ty, i: u32) -> String {
    format!("f{i}")
}

/// The compound types (those needing a C definition) that `ty` contains
/// directly, i.e. that must be defined before it.
fn components(m: &FirModule, ty: Ty) -> Vec<Ty> {
    match m.tcx.kind(ty) {
        TyKind::Tuple(elems) => elems.clone(),
        _ => vec![],
    }
}

fn is_compound(m: &FirModule, ty: Ty) -> bool {
    matches!(m.tcx.kind(ty), TyKind::Tuple(_))
}

/// Every compound type in the program, each after the types it contains.
fn compound_types_in_order(m: &FirModule) -> Vec<Ty> {
    fn visit(m: &FirModule, ty: Ty, seen: &mut HashSet<Ty>, order: &mut Vec<Ty>) {
        if !is_compound(m, ty) || !seen.insert(ty) {
            return;
        }
        for c in components(m, ty) {
            visit(m, c, seen, order);
        }
        order.push(ty);
    }
    let mut seen = HashSet::new();
    let mut order = vec![];
    for ty in m.tcx.all() {
        visit(m, ty, &mut seen, &mut order);
    }
    order
}

/// The name of the generated `{:?}` printer for a compound type.
fn debug_fn(m: &FirModule, ty: Ty) -> String {
    format!("ferro_dbg_{}", c_type(m, ty))
}

/// Emits the C definitions of all compound types and their `{:?}`
/// printers.
pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
    let order = compound_types_in_order(m);
    for &ty in &order {
        let name = c_type(m, ty);
        let _ = writeln!(out, "typedef struct {name} {{");
        for (i, c) in components(m, ty).into_iter().enumerate() {
            let _ = writeln!(out, "    {} {};", c_type(m, c), field_name(m, ty, i as u32));
        }
        let _ = writeln!(out, "}} {name};");
    }
    for &ty in &order {
        let _ = writeln!(
            out,
            "static void {}(FILE *f, {} v);",
            debug_fn(m, ty),
            c_type(m, ty)
        );
    }
    for &ty in &order {
        emit_debug_fn(m, ty, out);
    }
    if !order.is_empty() {
        out.push('\n');
    }
}

fn write_lit(stream: &str, s: &str) -> String {
    format!(
        "ferro_write_str({stream}, {}, {});",
        crate::c_string(s),
        s.len()
    )
}

fn emit_debug_fn(m: &FirModule, ty: Ty, out: &mut String) {
    let _ = writeln!(
        out,
        "static void {}(FILE *f, {} v) {{",
        debug_fn(m, ty),
        c_type(m, ty)
    );
    let mut body = vec![];
    match m.tcx.kind(ty) {
        TyKind::Tuple(elems) => {
            body.push(write_lit("f", "("));
            for (i, &e) in elems.iter().enumerate() {
                if i > 0 {
                    body.push(write_lit("f", ", "));
                }
                let field = format!("v.{}", field_name(m, ty, i as u32));
                body.push(write_value(m, "f", &field, e, true));
            }
            body.push(write_lit("f", if elems.len() == 1 { ",)" } else { ")" }));
        }
        _ => unreachable!("not a compound type"),
    }
    for line in body {
        let _ = writeln!(out, "    {line}");
    }
    out.push_str("}\n");
}

/// A C statement that prints the C expression `v` of type `ty` to
/// `stream`, with `{}` (`debug: false`) or `{:?}` formatting.
pub(crate) fn write_value(m: &FirModule, stream: &str, v: &str, ty: Ty, debug: bool) -> String {
    match m.tcx.kind(ty) {
        TyKind::Int(it) if it.signed() => format!("ferro_write_i64({stream}, (int64_t){v});"),
        TyKind::Int(_) => format!("ferro_write_u64({stream}, (uint64_t){v});"),
        TyKind::Float(FloatTy::F64) => format!("ferro_write_f64({stream}, {v}, {debug});"),
        TyKind::Float(FloatTy::F32) => format!("ferro_write_f32({stream}, {v}, {debug});"),
        TyKind::Char => format!("ferro_write_char({stream}, {v}, {debug});"),
        TyKind::Bool => format!("ferro_write_bool({stream}, {v});"),
        TyKind::Unit | TyKind::Never | TyKind::Error => write_lit(stream, "()"),
        TyKind::Tuple(_) => format!("{}({stream}, {v});", debug_fn(m, ty)),
    }
}
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index 76eafbb..affb5f5 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -10,10 +10,38 @@ pub struct Local(pub u32);
 #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
 pub struct BlockId(pub u32);
 
-/// A memory location. Plan 2 adds field and index projections.
+/// One step from a value to a part of it.
 #[derive(Clone, Copy, Debug, PartialEq, Eq)]
+pub enum Proj {
+    /// The n-th field of a tuple.
+    Field(u32),
+}
+
+/// A memory location: a local, followed by projections into it
+/// (`_3.1.0` is field 0 of field 1 of `_3`).
+#[derive(Clone, Debug, PartialEq, Eq)]
 pub struct Place {
     pub local: Local,
+    pub proj: Vec<Proj>,
+}
+
+impl Place {
+    pub fn local(local: Local) -> Place {
+        Place {
+            local,
+            proj: vec![],
+        }
+    }
+
+    /// This place followed by one more projection.
+    pub fn project(&self, p: Proj) -> Place {
+        let mut proj = self.proj.clone();
+        proj.push(p);
+        Place {
+            local: self.local,
+            proj,
+        }
+    }
 }
 
 /// A constant value. Its type is carried by the enclosing `Operand::Const`.
@@ -52,6 +80,8 @@ pub enum Rvalue {
     Unary(UnOp, Operand),
     /// A primitive conversion (`x.as_T()`) to the given type.
     Cast(Operand, Ty),
+    /// Builds a value of type `ty` from its fields, in order. `ty` is a tuple.
+    Aggregate(Ty, Vec<Operand>),
 }
 
 #[derive(Clone, Debug)]
@@ -127,14 +157,30 @@ impl FirFn {
         self.locals[l.0 as usize].ty
     }
 
-    pub fn operand_ty(&self, op: &Operand) -> Ty {
+    /// The type of `place`. Panics if a projection doesn't fit its type
+    /// (`validate` reports that as an error instead).
+    pub fn place_ty(&self, tcx: &TyCtx, place: &Place) -> Ty {
+        place.proj.iter().fold(self.local_ty(place.local), |ty, p| {
+            project_ty(tcx, ty, *p).expect("invalid projection")
+        })
+    }
+
+    pub fn operand_ty(&self, tcx: &TyCtx, op: &Operand) -> Ty {
         match op {
-            Operand::Copy(p) => self.local_ty(p.local),
+            Operand::Copy(p) => self.place_ty(tcx, p),
             Operand::Const(_, ty) => *ty,
         }
     }
 }
 
+/// The type reached by applying `p` to a value of type `ty`, if valid.
+pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
+    match (tcx.kind(ty), p) {
+        (TyKind::Tuple(elems), Proj::Field(i)) => elems.get(i as usize).copied(),
+        _ => None,
+    }
+}
+
 #[derive(Clone, Debug)]
 pub struct FirModule {
     /// Indexed by `FnId`.
```

Modify `crates/ferro_fir/src/lib.rs`:

```diff
diff --git a/crates/ferro_fir/src/lib.rs b/crates/ferro_fir/src/lib.rs
index 58e8bff..66e067b 100644
--- a/crates/ferro_fir/src/lib.rs
+++ b/crates/ferro_fir/src/lib.rs
@@ -3,7 +3,7 @@
 
 mod fir;
 mod lower;
-mod pretty;
+pub mod pretty;
 mod validate;
 
 pub use fir::*;
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index 29bc595..c2c470c 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -11,7 +11,7 @@ use std::collections::HashMap;
 use ferro_diag::Span;
 use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
 use ferro_syntax::Interner;
-use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatKind};
+use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatId, PatKind};
 
 use crate::fir::*;
 
@@ -50,7 +50,9 @@ struct FnLowerer<'a> {
     loops: Vec<LoopFrame>,
 }
 
-const RETURN_PLACE: Place = Place { local: Local(0) };
+fn return_place() -> Place {
+    Place::local(Local(0))
+}
 
 impl<'a> FnLowerer<'a> {
     fn new(m: &'a Module, t: &'a Tables, interner: &'a Interner, id: FnId) -> Self {
@@ -79,7 +81,7 @@ impl<'a> FnLowerer<'a> {
             self.local_map.insert(p, local);
         }
         self.cur = self.new_block();
-        self.lower_block_into(RETURN_PLACE, &decl.body);
+        self.lower_block_into(&return_place(), &decl.body);
         self.terminate(Terminator::Return);
         FirFn {
             name: self.interner.get(info.name).to_string(),
@@ -98,9 +100,7 @@ impl<'a> FnLowerer<'a> {
     }
 
     fn temp(&mut self, ty: Ty) -> Place {
-        Place {
-            local: self.new_local(ty, None),
-        }
+        Place::local(self.new_local(ty, None))
     }
 
     fn new_block(&mut self) -> BlockId {
@@ -111,15 +111,15 @@ impl<'a> FnLowerer<'a> {
         BlockId(self.blocks.len() as u32 - 1)
     }
 
-    fn assign(&mut self, place: Place, rvalue: Rvalue, span: Span) {
+    fn assign(&mut self, place: &Place, rvalue: Rvalue, span: Span) {
         let stmt = Statement {
-            kind: StatementKind::Assign(place, rvalue),
+            kind: StatementKind::Assign(place.clone(), rvalue),
             span,
         };
         self.blocks[self.cur.0 as usize].stmts.push(stmt);
     }
 
-    fn assign_unit(&mut self, place: Place, span: Span) {
+    fn assign_unit(&mut self, place: &Place, span: Span) {
         self.assign(place, Rvalue::Use(Operand::unit()), span);
     }
 
@@ -143,43 +143,108 @@ impl<'a> FnLowerer<'a> {
         self.terminate(Terminator::Goto(target));
     }
 
-    // ----- lowering ------------------------------------------------------
+    fn place_is_unit(&self, place: &Place) -> bool {
+        place.proj.is_empty() && self.locals[place.local.0 as usize].ty == Ty::UNIT
+    }
+
+    // ----- blocks and patterns -------------------------------------------
 
-    fn lower_block_into(&mut self, dest: Place, b: &ast::Block) {
+    fn lower_block_into(&mut self, dest: &Place, b: &ast::Block) {
         for stmt in &b.stmts {
             match stmt {
-                ast::Stmt::Let { pat, init, .. } => match &self.m.pat(*pat).kind {
-                    PatKind::Binding(name) => {
-                        let id = self.t.pat_local[pat];
-                        let ty = self.t.local(id).ty;
-                        let name = self.interner.get(name.sym).to_string();
-                        let local = self.new_local(ty, Some(name));
-                        self.local_map.insert(id, local);
-                        self.lower_into(Place { local }, *init);
-                    }
-                    PatKind::Wild => {
-                        let tmp = self.temp(self.t.ty(*init));
-                        self.lower_into(tmp, *init);
-                    }
-                },
+                ast::Stmt::Let { pat, init, .. } => self.lower_let(*pat, *init),
                 ast::Stmt::Expr(e) => {
                     let tmp = self.temp(self.t.ty(*e));
-                    self.lower_into(tmp, *e);
+                    self.lower_into(&tmp, *e);
                 }
             }
         }
         match b.tail {
             Some(tail) => self.lower_into(dest, tail),
             None => {
-                if self.locals[dest.local.0 as usize].ty == Ty::UNIT {
+                if self.place_is_unit(dest) {
                     self.assign_unit(dest, b.span);
                 }
             }
         }
     }
 
-    /// Lowers `e` to an operand. Literals become constants and variables
-    /// are read in place; everything else is computed into a temporary.
+    fn lower_let(&mut self, pat: PatId, init: ExprId) {
+        if let PatKind::Binding(_) = self.m.pat(pat).kind {
+            // Common case: evaluate straight into the new variable.
+            let local = self.binding_local(pat);
+            self.lower_into(&local, init);
+            return;
+        }
+        let tmp = self.temp(self.t.ty(init));
+        self.lower_into(&tmp, init);
+        self.bind_irrefutable(pat, &tmp);
+    }
+
+    /// Creates the FIR local for a binding pattern.
+    fn binding_local(&mut self, pat: PatId) -> Place {
+        let PatKind::Binding(name) = self.m.pat(pat).kind else {
+            unreachable!("binding_local on a non-binding pattern")
+        };
+        let id = self.t.pat_local[&pat];
+        let ty = self.t.local(id).ty;
+        let name = self.interner.get(name.sym).to_string();
+        let local = self.new_local(ty, Some(name));
+        self.local_map.insert(id, local);
+        Place::local(local)
+    }
+
+    /// Binds the variables of an irrefutable pattern to the parts of `place`.
+    fn bind_irrefutable(&mut self, pat: PatId, place: &Place) {
+        let span = self.m.pat(pat).span;
+        match &self.m.pat(pat).kind {
+            PatKind::Wild => {}
+            PatKind::Binding(_) => {
+                let local = self.binding_local(pat);
+                self.assign(&local, Rvalue::Use(Operand::Copy(place.clone())), span);
+            }
+            PatKind::Tuple(elems) => {
+                for (i, sub) in elems.iter().enumerate() {
+                    self.bind_irrefutable(*sub, &place.project(Proj::Field(i as u32)));
+                }
+            }
+        }
+    }
+
+    // ----- operands and places -------------------------------------------
+
+    /// True for expressions that name a memory location: `x`, `x.0`.
+    fn is_place_expr(&self, e: ExprId) -> bool {
+        match &self.m.expr(e).kind {
+            ExprKind::Name(_) => true,
+            ExprKind::TupleField(base, _, _) => self.is_place_expr(*base),
+            _ => false,
+        }
+    }
+
+    /// The place `e` denotes. Expressions that aren't places (`f().0`) are
+    /// first evaluated into a temporary.
+    fn place_of(&mut self, e: ExprId) -> Place {
+        match &self.m.expr(e).kind {
+            ExprKind::Name(_) => match self.t.res.get(&e) {
+                Some(Res::Local(id)) => Place::local(self.local_map[id]),
+                other => panic!("name expression {e:?} does not resolve to a local: {other:?}"),
+            },
+            ExprKind::TupleField(base, index, _) => {
+                self.place_of(*base).project(Proj::Field(*index))
+            }
+            _ => self.temp_of(e),
+        }
+    }
+
+    fn temp_of(&mut self, e: ExprId) -> Place {
+        let tmp = self.temp(self.t.ty(e));
+        self.lower_into(&tmp, e);
+        tmp
+    }
+
+    /// Lowers `e` to an operand. Literals become constants and places are
+    /// read in place; everything else is computed into a temporary.
     fn operand(&mut self, e: ExprId) -> Operand {
         let ty = self.t.ty(e);
         match &self.m.expr(e).kind {
@@ -192,30 +257,22 @@ impl<'a> FnLowerer<'a> {
             ExprKind::Unary(ast::UnOp::Neg, a) => match self.m.expr(*a).kind {
                 ExprKind::Int(v) => Operand::Const(Const::Int(-(v as i128)), ty),
                 ExprKind::Float(v) => Operand::Const(Const::Float(-v), ty),
-                _ => self.operand_via_temp(e),
+                _ => Operand::Copy(self.temp_of(e)),
             },
-            ExprKind::Name(_) => Operand::Copy(self.place_of_name(e)),
-            _ => self.operand_via_temp(e),
+            _ => Operand::Copy(self.place_of(e)),
         }
     }
 
-    fn operand_via_temp(&mut self, e: ExprId) -> Operand {
-        let tmp = self.temp(self.t.ty(e));
-        self.lower_into(tmp, e);
-        Operand::Copy(tmp)
-    }
-
-    /// Like `operand`, but copies variables into a temporary so the value is
+    /// Like `operand`, but copies places into a temporary so the value is
     /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
     fn stable_operand(&mut self, e: ExprId) -> Operand {
-        match self.operand(e) {
-            Operand::Copy(p) if matches!(self.m.expr(e).kind, ExprKind::Name(_)) => {
-                let tmp = self.temp(self.locals[p.local.0 as usize].ty);
-                self.assign(tmp, Rvalue::Use(Operand::Copy(p)), self.m.expr(e).span);
-                Operand::Copy(tmp)
-            }
-            op => op,
+        if self.is_place_expr(e) {
+            let place = self.place_of(e);
+            let tmp = self.temp(self.t.ty(e));
+            self.assign(&tmp, Rvalue::Use(Operand::Copy(place)), self.m.expr(e).span);
+            return Operand::Copy(tmp);
         }
+        self.operand(e)
     }
 
     /// Lowers a list of operands left to right; all but the last are stable.
@@ -233,16 +290,9 @@ impl<'a> FnLowerer<'a> {
             .collect()
     }
 
-    fn place_of_name(&self, e: ExprId) -> Place {
-        match self.t.res.get(&e) {
-            Some(Res::Local(id)) => Place {
-                local: self.local_map[id],
-            },
-            other => panic!("name expression {e:?} does not resolve to a local: {other:?}"),
-        }
-    }
+    // ----- expressions ---------------------------------------------------
 
-    fn lower_into(&mut self, dest: Place, e: ExprId) {
+    fn lower_into(&mut self, dest: &Place, e: ExprId) {
         let span = self.m.expr(e).span;
         match &self.m.expr(e).kind {
             ExprKind::Int(_)
@@ -250,7 +300,8 @@ impl<'a> FnLowerer<'a> {
             | ExprKind::Char(_)
             | ExprKind::Bool(_)
             | ExprKind::Unit
-            | ExprKind::Name(_) => {
+            | ExprKind::Name(_)
+            | ExprKind::TupleField(..) => {
                 let op = self.operand(e);
                 self.assign(dest, Rvalue::Use(op), span);
             }
@@ -264,6 +315,10 @@ impl<'a> FnLowerer<'a> {
                 let a = self.operand(*a);
                 self.assign(dest, Rvalue::Unary(*op, a), span);
             }
+            ExprKind::Tuple(elems) => {
+                let ops = self.operands(elems);
+                self.assign(dest, Rvalue::Aggregate(self.t.ty(e), ops), span);
+            }
             ExprKind::MethodCall(recv, _, _) => match self.t.method[&e] {
                 MethodRes::Cast(ty) => {
                     let op = self.operand(*recv);
@@ -278,13 +333,13 @@ impl<'a> FnLowerer<'a> {
                 self.assign(dest, Rvalue::Binary(*op, l, r), span);
             }
             ExprKind::Assign(op, lhs, rhs) => {
-                let place = self.place_of_name(*lhs);
+                let place = self.place_of(*lhs);
                 let value = self.operand(*rhs);
                 let rvalue = match op {
                     None => Rvalue::Use(value),
-                    Some(op) => Rvalue::Binary(*op, Operand::Copy(place), value),
+                    Some(op) => Rvalue::Binary(*op, Operand::Copy(place.clone()), value),
                 };
-                self.assign(place, rvalue, span);
+                self.assign(&place, rvalue, span);
                 self.assign_unit(dest, span);
             }
             ExprKind::Call(callee, args) => self.call(dest, e, *callee, args),
@@ -328,7 +383,7 @@ impl<'a> FnLowerer<'a> {
                     dest: None,
                 });
                 let tmp = self.temp(Ty::UNIT);
-                self.lower_block_into(tmp, body);
+                self.lower_block_into(&tmp, body);
                 self.loops.pop();
                 self.goto(head);
                 self.switch_to(exit);
@@ -342,10 +397,10 @@ impl<'a> FnLowerer<'a> {
                 self.loops.push(LoopFrame {
                     break_bb: exit,
                     continue_bb: body_bb,
-                    dest: Some(dest),
+                    dest: Some(dest.clone()),
                 });
                 let tmp = self.temp(Ty::UNIT);
-                self.lower_block_into(tmp, body);
+                self.lower_block_into(&tmp, body);
                 self.loops.pop();
                 self.goto(body_bb);
                 self.switch_to(exit);
@@ -356,12 +411,10 @@ impl<'a> FnLowerer<'a> {
                     .loops
                     .last()
                     .expect("`break` outside loop after type checking");
-                let (break_bb, loop_dest) = (frame.break_bb, frame.dest);
+                let (break_bb, loop_dest) = (frame.break_bb, frame.dest.clone());
                 match (value, loop_dest) {
-                    (Some(v), Some(d)) => self.lower_into(d, *v),
-                    (None, Some(d)) if self.locals[d.local.0 as usize].ty == Ty::UNIT => {
-                        self.assign_unit(d, span)
-                    }
+                    (Some(v), Some(d)) => self.lower_into(&d, *v),
+                    (None, Some(d)) if self.place_is_unit(&d) => self.assign_unit(&d, span),
                     (Some(_), None) => {
                         unreachable!("break with a value outside `loop` after type checking")
                     }
@@ -380,8 +433,8 @@ impl<'a> FnLowerer<'a> {
             }
             ExprKind::Return(value) => {
                 match value {
-                    Some(v) => self.lower_into(RETURN_PLACE, *v),
-                    None => self.assign_unit(RETURN_PLACE, span),
+                    Some(v) => self.lower_into(&return_place(), *v),
+                    None => self.assign_unit(&return_place(), span),
                 }
                 self.diverge(Terminator::Return);
             }
@@ -394,7 +447,7 @@ impl<'a> FnLowerer<'a> {
     }
 
     /// `a && b` (is_and) or `a || b`, evaluating `b` only when needed.
-    fn short_circuit(&mut self, dest: Place, a: ExprId, b: ExprId, is_and: bool) {
+    fn short_circuit(&mut self, dest: &Place, a: ExprId, b: ExprId, is_and: bool) {
         let span = self.m.expr(b).span;
         let cond = self.operand(a);
         let rhs_bb = self.new_block();
@@ -419,7 +472,7 @@ impl<'a> FnLowerer<'a> {
         self.switch_to(join);
     }
 
-    fn call(&mut self, dest: Place, call: ExprId, callee: ExprId, args: &[ExprId]) {
+    fn call(&mut self, dest: &Place, call: ExprId, callee: ExprId, args: &[ExprId]) {
         let span = self.m.expr(call).span;
         let (callee, args) = match self.t.res[&callee] {
             Res::Fn(id) => (Callee::Fn(id.0 as usize), self.operands(args)),
@@ -433,7 +486,7 @@ impl<'a> FnLowerer<'a> {
                 self.diverge(Terminator::Call {
                     callee,
                     args: vec![],
-                    dest,
+                    dest: dest.clone(),
                     target: None,
                     span,
                 });
@@ -454,7 +507,7 @@ impl<'a> FnLowerer<'a> {
         self.terminate(Terminator::Call {
             callee,
             args,
-            dest,
+            dest: dest.clone(),
             target: Some(next),
             span,
         });
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index 48a2999..d40a101 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -4,9 +4,22 @@ use std::fmt::Write;
 
 use crate::fir::*;
 
+/// `_3`, `_3.1.0`.
+pub fn place(p: &Place) -> String {
+    let mut out = format!("_{}", p.local.0);
+    for proj in &p.proj {
+        match proj {
+            Proj::Field(i) => {
+                let _ = write!(out, ".{i}");
+            }
+        }
+    }
+    out
+}
+
 fn operand(op: &Operand) -> String {
     match op {
-        Operand::Copy(p) => format!("_{}", p.local.0),
+        Operand::Copy(p) => place(p),
         Operand::Const(c, _) => match c {
             Const::Int(v) => v.to_string(),
             Const::Float(v) => format!("{v:?}"),
@@ -20,6 +33,10 @@ fn operand(op: &Operand) -> String {
 fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
     match rv {
         Rvalue::Cast(op, ty) => format!("{} as {}", operand(op), m.tcx.display(*ty)),
+        Rvalue::Aggregate(ty, ops) => {
+            let ops: Vec<String> = ops.iter().map(operand).collect();
+            format!("{} {{ {} }}", m.tcx.display(*ty), ops.join(", "))
+        }
         Rvalue::Use(op) => operand(op),
         Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
         Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
@@ -50,7 +67,7 @@ pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
         let _ = writeln!(out, "  bb{i}:");
         for s in &bb.stmts {
             let StatementKind::Assign(p, rv) = &s.kind;
-            let _ = writeln!(out, "    _{} = {}", p.local.0, rvalue(m, rv));
+            let _ = writeln!(out, "    {} = {}", place(p), rvalue(m, rv));
         }
         let term = match &bb.term {
             Terminator::Goto(t) => format!("goto bb{}", t.0),
@@ -91,13 +108,7 @@ pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
                     Callee::Panic { message } => format!("panic[{message:?}]"),
                 };
                 let target = target.map(|t| format!(" -> bb{}", t.0)).unwrap_or_default();
-                format!(
-                    "_{} = {}({}){}",
-                    dest.local.0,
-                    name,
-                    args.join(", "),
-                    target
-                )
+                format!("{} = {}({}){}", place(dest), name, args.join(", "), target)
             }
             Terminator::Return => "return".to_string(),
             Terminator::Unreachable => "unreachable".to_string(),
@@ -226,6 +237,33 @@ fn main() -> () {
         assert_eq!(got, expected);
     }
 
+    #[test]
+    fn tuples_and_projections() {
+        let got = pretty(
+            "fn main() {\n  var t = (1, (true, 2.5))\n  t.1.1 = 0.5\n  let (a, _) = t\n}",
+            0,
+        );
+        let expected = "\
+fn main() -> () {
+    let _1: (i64, (bool, f64)) // t
+    let _2: (bool, f64)
+    let _3: ()
+    let _4: (i64, (bool, f64))
+    let _5: i64 // a
+  bb0:
+    _2 = (bool, f64) { true, 2.5 }
+    _1 = (i64, (bool, f64)) { 1, _2 }
+    _1.1.1 = 0.5
+    _3 = ()
+    _4 = _1
+    _5 = _4.0
+    _0 = ()
+    return
+}
+";
+        assert_eq!(got, expected);
+    }
+
     #[test]
     fn loop_with_break_value() {
         let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index 20f2f7c..ab3159d 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -54,7 +54,17 @@ impl Validator<'_> {
         if l >= self.f.locals.len() {
             return Err(format!("local _{l} out of range"));
         }
-        Ok(self.f.locals[l].ty)
+        let mut ty = self.f.locals[l].ty;
+        for proj in &p.proj {
+            ty = project_ty(&self.m.tcx, ty, *proj).ok_or_else(|| {
+                format!(
+                    "projection {proj:?} does not apply to `{}` in `{}`",
+                    self.ty_name(ty),
+                    crate::pretty::place(p)
+                )
+            })?;
+        }
+        Ok(ty)
     }
 
     fn operand_ty(&self, op: &Operand) -> Result<Ty, String> {
@@ -92,6 +102,26 @@ impl Validator<'_> {
                 self.operand_ty(a)?;
                 Ok(*ty)
             }
+            Rvalue::Aggregate(ty, ops) => {
+                let Some(fields) = self.m.tcx.tuple_elems(*ty) else {
+                    return Err(format!("aggregate of non-tuple `{}`", self.ty_name(*ty)));
+                };
+                if fields.len() != ops.len() {
+                    return Err(format!(
+                        "aggregate `{}` has {} operand(s)",
+                        self.ty_name(*ty),
+                        ops.len()
+                    ));
+                }
+                for (i, (op, field_ty)) in ops.iter().zip(fields).enumerate() {
+                    self.expect_ty(
+                        &format!("aggregate field {i}"),
+                        self.operand_ty(op)?,
+                        *field_ty,
+                    )?;
+                }
+                Ok(*ty)
+            }
             Rvalue::Binary(op, a, b) => {
                 let (ta, tb) = (self.operand_ty(a)?, self.operand_ty(b)?);
                 if matches!(op, BinOp::Shl | BinOp::Shr) {
@@ -235,12 +265,7 @@ mod tests {
 
     fn assign(local: u32, rv: Rvalue) -> Statement {
         Statement {
-            kind: StatementKind::Assign(
-                Place {
-                    local: Local(local),
-                },
-                rv,
-            ),
+            kind: StatementKind::Assign(Place::local(Local(local)), rv),
             span: Span::new(0, 0),
         }
     }
@@ -282,5 +307,20 @@ mod tests {
             validate(&module(f)),
             Err("invalid FIR in `main`: bb0: local _9 out of range".into())
         );
+        let bad_proj = Place::local(Local(1)).project(Proj::Field(0));
+        let f = unit_fn(
+            vec![Statement {
+                kind: StatementKind::Assign(bad_proj, Rvalue::Use(Operand::unit())),
+                span: Span::new(0, 0),
+            }],
+            Terminator::Return,
+        );
+        assert_eq!(
+            validate(&module(f)),
+            Err(
+                "invalid FIR in `main`: bb0: projection Field(0) does not apply to `i64` in `_1.0`"
+                    .into()
+            )
+        );
     }
 }
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 22937ad..ffab6b8 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -7,7 +7,7 @@ use ferro_diag::{Diagnostic, Diagnostics, Span};
 use ferro_syntax::ast::*;
 use ferro_syntax::{Interner, Symbol};
 
-use crate::{FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables, Ty};
+use crate::{FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables, Ty, TyKind};
 
 pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
     check_with(module, interner, diags, true)
@@ -91,9 +91,13 @@ impl Checker<'_> {
 
     /// Resolves a type written in the source. Unknown names report E0204.
     pub(crate) fn resolve_type(&mut self, t: &TypeExpr) -> Ty {
-        match t.kind {
+        match &t.kind {
             TypeExprKind::Unit => Ty::UNIT,
-            TypeExprKind::Named(sym) => match primitive_type(self.name(sym)) {
+            TypeExprKind::Tuple(elems) => {
+                let elems = elems.iter().map(|e| self.resolve_type(e)).collect();
+                self.t.tcx.intern(TyKind::Tuple(elems))
+            }
+            &TypeExprKind::Named(sym) => match primitive_type(self.name(sym)) {
                 Some(ty) => ty,
                 None => {
                     let msg = format!("cannot find type `{}` in this scope", self.name(sym));
@@ -301,6 +305,28 @@ impl Checker<'_> {
                 self.t.pat_local.insert(p, local);
                 self.scopes.last_mut().unwrap().insert(name.sym, local);
             }
+            PatKind::Tuple(elems) => {
+                let elem_tys = match self.t.tcx.tuple_elems(ty) {
+                    Some(tys) if tys.len() == elems.len() => tys.to_vec(),
+                    _ => {
+                        if !matches!(ty, Ty::ERROR | Ty::NEVER) {
+                            let msg = format!(
+                                "expected `{}`, found a tuple pattern with {} element(s)",
+                                self.ty_name(ty),
+                                elems.len()
+                            );
+                            let span = self.m.pat(p).span;
+                            self.err(
+                                Diagnostic::error("E0202", "mismatched types").primary(span, msg),
+                            );
+                        }
+                        vec![Ty::ERROR; elems.len()]
+                    }
+                };
+                for (sub, sub_ty) in elems.iter().zip(elem_tys) {
+                    self.bind_pat(*sub, sub_ty, mutable);
+                }
+            }
         }
     }
 }
@@ -527,4 +553,24 @@ mod tests {
         assert_eq!(body_codes("let _ = 1.as_i8(2)"), ["E0203"]);
         assert_eq!(body_codes("let x = 1\n let _ = x.y"), ["E0224"]);
     }
+
+    #[test]
+    fn tuples() {
+        ok(
+            "fn swap(p: (int, bool)) -> (bool, int) { (p.1, p.0) }\nfn main() { let _ = swap((1, true)) }",
+        );
+        ok("fn main() { let t: (u8, (f32, char)) = (1, (2.5, 'x'))\n let _: f32 = t.1.0 }");
+        ok("fn main() { var t = (1, 2)\n t.0 = 5\n t.1 += t.0 }");
+        ok("fn main() { let (a, (b, _)) = (1, (true, 'c'))\n let _: bool = b\n let _ = a + 1 }");
+        ok("fn main() { var (x, y) = (1, 2)\n x += y }");
+        ok("fn main() { let one = (5,)\n println(\"{:?} {:?}\", one, (1, (true, 'x'), ())) }");
+        assert_eq!(body_codes("let t = (1, 2)\n let _ = t.2"), ["E0224"]);
+        assert_eq!(body_codes("let t = (1, 2)\n t.0 = 3"), ["E0208"]);
+        assert_eq!(body_codes("let (a, b) = (1, 2, 3)"), ["E0202"]);
+        assert_eq!(body_codes("let (a, b) = 5"), ["E0202"]);
+        assert_eq!(body_codes("let _: (int, bool) = (1, 2)"), ["E0202"]);
+        assert_eq!(body_codes("println(\"{}\", (1, 2))"), ["E0218"]);
+        assert_eq!(body_codes("let _ = (1, 2) == (1, 2)"), ["E0219"]);
+        assert_eq!(body_codes("(1, 2).0 = 5"), ["E0213"]);
+    }
 }
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index 5397eef..d831f1a 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -59,6 +59,36 @@ impl Checker<'_> {
             ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
             ExprKind::Call(callee, args) => self.call(e, *callee, args),
             ExprKind::MethodCall(recv, name, args) => self.method_call(e, *recv, *name, args),
+            ExprKind::Tuple(elems) => {
+                let hints: Vec<Option<Ty>> = match expected.and_then(|t| self.t.tcx.tuple_elems(t))
+                {
+                    Some(tys) if tys.len() == elems.len() => tys.iter().map(|t| Some(*t)).collect(),
+                    _ => vec![None; elems.len()],
+                };
+                let tys = elems
+                    .iter()
+                    .zip(hints)
+                    .map(|(e, hint)| self.expr_with(*e, hint))
+                    .collect();
+                self.t.tcx.intern(TyKind::Tuple(tys))
+            }
+            ExprKind::TupleField(base, index, index_span) => {
+                let base_ty = self.expr(*base);
+                if base_ty == Ty::ERROR {
+                    return Ty::ERROR;
+                }
+                if let Some(&ty) = self
+                    .t
+                    .tcx
+                    .tuple_elems(base_ty)
+                    .and_then(|tys| tys.get(*index as usize))
+                {
+                    return ty;
+                }
+                let msg = format!("no field `{index}` on type `{}`", self.ty_name(base_ty));
+                self.err(Diagnostic::error("E0224", msg).primary(*index_span, "unknown field"));
+                Ty::ERROR
+            }
             ExprKind::Field(base, name) => {
                 let base_ty = self.expr(*base);
                 if base_ty != Ty::ERROR {
@@ -317,9 +347,19 @@ impl Checker<'_> {
         }
     }
 
+    /// The variable at the root of a place expression (`x`, `x.0.1`), or
+    /// `None` if `e` is not a place.
+    fn place_root(&self, e: ExprId) -> Option<(ExprId, Symbol)> {
+        match &self.m.expr(e).kind {
+            ExprKind::Name(sym) => Some((e, *sym)),
+            ExprKind::TupleField(base, _, _) => self.place_root(*base),
+            _ => None,
+        }
+    }
+
     fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
         let lhs_span = self.span(lhs);
-        let ExprKind::Name(sym) = self.m.expr(lhs).kind else {
+        let Some((root, sym)) = self.place_root(lhs) else {
             self.expr(rhs);
             self.err(
                 Diagnostic::error("E0213", "invalid left-hand side of assignment")
@@ -327,9 +367,8 @@ impl Checker<'_> {
             );
             return Ty::UNIT;
         };
-        let lhs_ty = self.name_expr(lhs, sym);
-        self.t.expr_ty[lhs.0 as usize] = lhs_ty;
-        if let Some(Res::Local(l)) = self.t.res.get(&lhs).copied() {
+        let lhs_ty = self.expr(lhs);
+        if let Some(Res::Local(l)) = self.t.res.get(&root).copied() {
             let info = self.t.local(l).clone();
             if !info.mutable {
                 let msg = format!("cannot assign to immutable variable `{}`", self.name(sym));
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index c18512c..ffce437 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -102,6 +102,8 @@ pub enum TyKind {
     /// A Unicode scalar value.
     Char,
     Unit,
+    /// `(A, B)`; never empty (the empty tuple is `Unit`).
+    Tuple(Vec<Ty>),
     Never,
     Error,
 }
@@ -171,6 +173,11 @@ impl TyCtx {
         ty
     }
 
+    /// Every interned type, in id order.
+    pub fn all(&self) -> impl Iterator<Item = Ty> + use<> {
+        (0..self.kinds.len() as u32).map(Ty)
+    }
+
     pub fn kind(&self, ty: Ty) -> &TyKind {
         &self.kinds[ty.0 as usize]
     }
@@ -186,6 +193,14 @@ impl TyCtx {
         self.int_ty(ty).is_some()
     }
 
+    /// The element types if `ty` is a tuple.
+    pub fn tuple_elems(&self, ty: Ty) -> Option<&[Ty]> {
+        match self.kind(ty) {
+            TyKind::Tuple(elems) => Some(elems),
+            _ => None,
+        }
+    }
+
     pub fn is_float(&self, ty: Ty) -> bool {
         matches!(self.kind(ty), TyKind::Float(_))
     }
@@ -198,6 +213,14 @@ impl TyCtx {
             TyKind::Bool => "bool".into(),
             TyKind::Char => "char".into(),
             TyKind::Unit => "()".into(),
+            TyKind::Tuple(elems) => {
+                let elems: Vec<String> = elems.iter().map(|t| self.display(*t)).collect();
+                if elems.len() == 1 {
+                    format!("({},)", elems[0])
+                } else {
+                    format!("({})", elems.join(", "))
+                }
+            }
             TyKind::Never => "!".into(),
             TyKind::Error => "{error}".into(),
         }
@@ -224,6 +247,18 @@ mod tests {
         assert_eq!(tcx.display(Ty::UNIT), "()");
     }
 
+    #[test]
+    fn tuples_are_interned_structurally() {
+        let mut tcx = TyCtx::new();
+        let a = tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::BOOL]));
+        let b = tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::BOOL]));
+        let one = tcx.intern(TyKind::Tuple(vec![Ty::CHAR]));
+        let nested = tcx.intern(TyKind::Tuple(vec![a, one]));
+        assert_eq!(a, b);
+        assert_eq!(tcx.display(nested), "((i64, bool), (char,))");
+        assert_eq!(tcx.tuple_elems(a), Some(&[Ty::I64, Ty::BOOL][..]));
+    }
+
     #[test]
     fn integer_ranges() {
         assert_eq!(IntTy::I8.min(), -128);
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index 35b0f34..940c1b0 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -77,6 +77,8 @@ pub struct TypeExpr {
 pub enum TypeExprKind {
     Named(Symbol),
     Unit,
+    /// `(A, B)`; `(A,)` is a one-element tuple.
+    Tuple(Vec<TypeExpr>),
 }
 
 #[derive(Debug)]
@@ -113,6 +115,8 @@ pub enum PatKind {
     Wild,
     /// A name that binds the matched value.
     Binding(Ident),
+    /// `(p, q)`; `(p,)` is a one-element tuple pattern.
+    Tuple(Vec<PatId>),
 }
 
 #[derive(Debug)]
@@ -139,6 +143,10 @@ pub enum ExprKind {
     MethodCall(ExprId, Ident, Vec<ExprId>),
     /// `base.name`
     Field(ExprId, Ident),
+    /// `(a, b)`; `(a,)` is a one-element tuple.
+    Tuple(Vec<ExprId>),
+    /// `base.0`; the span is that of the index.
+    TupleField(ExprId, u32, Span),
     /// `if cond { then } else <else>` where `else` is a `Block` or `If` expr.
     If(ExprId, Block, Option<ExprId>),
     While(ExprId, Block),
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index de39b40..0a80bf9 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -54,6 +54,14 @@ impl Dumper<'_> {
         match &t.kind {
             TypeExprKind::Named(s) => self.name(*s).to_string(),
             TypeExprKind::Unit => "()".to_string(),
+            TypeExprKind::Tuple(elems) => {
+                let elems: Vec<String> = elems.iter().map(|t| self.ty(t)).collect();
+                if elems.len() == 1 {
+                    format!("({},)", elems[0])
+                } else {
+                    format!("({})", elems.join(", "))
+                }
+            }
         }
     }
 
@@ -93,6 +101,11 @@ impl Dumper<'_> {
         match &self.m.pat(id).kind {
             PatKind::Wild => "_".to_string(),
             PatKind::Binding(name) => self.name(name.sym).to_string(),
+            PatKind::Tuple(elems) => {
+                let mut parts = vec!["tuple".to_string()];
+                parts.extend(elems.iter().map(|p| self.pat(*p)));
+                format!("({})", parts.join(" "))
+            }
         }
     }
 
@@ -130,6 +143,12 @@ impl Dumper<'_> {
             ExprKind::Field(base, name) => {
                 format!("(. {} {})", self.expr(*base), self.name(name.sym))
             }
+            ExprKind::Tuple(elems) => {
+                let mut parts = vec!["tuple".to_string()];
+                parts.extend(elems.iter().map(|e| self.expr(*e)));
+                format!("({})", parts.join(" "))
+            }
+            ExprKind::TupleField(base, index, _) => format!("(.{index} {})", self.expr(*base)),
             ExprKind::If(c, then, els) => match els {
                 Some(e) => format!(
                     "(if {} {} {})",
```

Modify `crates/ferro_syntax/src/lexer.rs`:

```diff
diff --git a/crates/ferro_syntax/src/lexer.rs b/crates/ferro_syntax/src/lexer.rs
index 5b4ef72..9ff2b29 100644
--- a/crates/ferro_syntax/src/lexer.rs
+++ b/crates/ferro_syntax/src/lexer.rs
@@ -155,8 +155,11 @@ impl Lexer<'_> {
             // Stop before an exponent sign is handled below for floats.
             self.pos += 1;
         }
+        // After a `.`, a number is a tuple index: `t.0.1` is `t . 0 . 1`.
+        let tuple_index = self.tokens.last().is_some_and(|t| t.kind == TokenKind::Dot);
         let mut is_float = false;
         if radix == 10
+            && !tuple_index
             && self.byte_at(self.pos) == Some(b'.')
             && matches!(self.byte_at(self.pos + 1), Some(b) if b.is_ascii_digit())
         {
@@ -181,7 +184,7 @@ impl Lexer<'_> {
             .chars()
             .filter(|&c| c != '_')
             .collect();
-        let is_exp_float = radix == 10 && text.contains(['e', 'E']);
+        let is_exp_float = radix == 10 && !tuple_index && text.contains(['e', 'E']);
         if is_float || is_exp_float {
             match text.parse::<f64>() {
                 Ok(v) => self.push(TokenKind::Float(v), start),
@@ -441,6 +444,9 @@ mod tests {
             vec![Float(1.5), Float(2000.0), Float(0.01), Eof]
         );
         assert_eq!(ok("0..10"), vec![Int(0), DotDot, Int(10), Eof]);
+        // Tuple indexes: no fraction after a `.`.
+        assert_eq!(ok("t.0.1"), vec![ident(0), Dot, Int(0), Dot, Int(1), Eof]);
+        assert_eq!(ok("1.5.0"), vec![Float(1.5), Dot, Int(0), Eof]);
         assert_eq!(kinds("99999999999999999999").1, vec!["E0003"]);
     }
 
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index fc97ea4..1350965 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -218,10 +218,15 @@ impl Parser<'_> {
                 })
             }
             TokenKind::LParen => {
-                let start = self.bump().span;
-                let end = self.expect(TokenKind::RParen)?;
+                let start = self.peek_span();
+                let (elems, trailing_comma, end) = self.parse_parenthesized(Self::parse_type)?;
+                let kind = match elems.len() {
+                    0 => TypeExprKind::Unit,
+                    1 if !trailing_comma => return elems.into_iter().next(),
+                    _ => TypeExprKind::Tuple(elems),
+                };
                 Some(TypeExpr {
-                    kind: TypeExprKind::Unit,
+                    kind,
                     span: start.to(end),
                 })
             }
@@ -320,9 +325,43 @@ impl Parser<'_> {
 
     // ----- patterns ------------------------------------------------------
 
+    /// `( item, ... )` with newlines allowed inside and an optional trailing
+    /// comma. Returns the items, whether a trailing comma was present, and
+    /// the span of the closing `)`.
+    fn parse_parenthesized<T>(
+        &mut self,
+        mut item: impl FnMut(&mut Self) -> Option<T>,
+    ) -> Option<(Vec<T>, bool, Span)> {
+        self.expect(TokenKind::LParen)?;
+        let mut items = vec![];
+        let mut trailing_comma = false;
+        loop {
+            self.skip_newlines();
+            if self.at(&TokenKind::RParen) {
+                break;
+            }
+            items.push(item(self)?);
+            self.skip_newlines();
+            trailing_comma = self.eat(&TokenKind::Comma);
+            if !trailing_comma {
+                break;
+            }
+        }
+        self.skip_newlines();
+        let end = self.expect(TokenKind::RParen)?;
+        Some((items, trailing_comma, end))
+    }
+
     fn parse_pattern(&mut self) -> Option<PatId> {
         let span = self.peek_span();
         match *self.peek() {
+            TokenKind::LParen => {
+                let (elems, trailing_comma, end) = self.parse_parenthesized(Self::parse_pattern)?;
+                if elems.len() == 1 && !trailing_comma {
+                    return elems.into_iter().next();
+                }
+                Some(self.module.alloc_pat(PatKind::Tuple(elems), span.to(end)))
+            }
             TokenKind::Ident(sym) => {
                 self.bump();
                 let kind = if sym == self.underscore {
@@ -420,6 +459,13 @@ impl Parser<'_> {
                 }
                 TokenKind::Dot => {
                     self.bump();
+                    if let TokenKind::Int(index) = *self.peek() {
+                        let index_span = self.bump().span;
+                        let span = self.span_of(expr).to(index_span);
+                        let index = u32::try_from(index).unwrap_or(u32::MAX);
+                        expr = self.alloc(ExprKind::TupleField(expr, index, index_span), span);
+                        continue;
+                    }
                     let name = self.expect_ident("a field or method name")?;
                     if self.at(&TokenKind::LParen) {
                         let (args, end) = self.parse_args()?;
@@ -435,24 +481,9 @@ impl Parser<'_> {
         }
     }
 
-    /// `( expr, ... )` with optional newlines and a trailing comma. Returns
-    /// the arguments and the span of the closing `)`.
+    /// Call arguments: `( expr, ... )`. Returns them and the span of `)`.
     fn parse_args(&mut self) -> Option<(Vec<ExprId>, Span)> {
-        self.expect(TokenKind::LParen)?;
-        let mut args = vec![];
-        loop {
-            self.skip_newlines();
-            if self.at(&TokenKind::RParen) {
-                break;
-            }
-            args.push(self.parse_expr()?);
-            self.skip_newlines();
-            if !self.eat(&TokenKind::Comma) {
-                break;
-            }
-        }
-        self.skip_newlines();
-        let end = self.expect(TokenKind::RParen)?;
+        let (args, _, end) = self.parse_parenthesized(Self::parse_expr)?;
         Some((args, end))
     }
 
@@ -532,17 +563,16 @@ impl Parser<'_> {
         }
     }
 
+    /// `()`, `(e)` (grouping), or a tuple `(a, b)` / `(a,)`.
     fn parse_paren(&mut self) -> Option<ExprId> {
-        let start = self.bump().span; // (
-        self.skip_newlines();
-        if self.at(&TokenKind::RParen) {
-            let end = self.bump().span;
-            return Some(self.alloc(ExprKind::Unit, start.to(end)));
+        let start = self.peek_span();
+        let (elems, trailing_comma, end) = self.parse_parenthesized(Self::parse_expr)?;
+        let span = start.to(end);
+        match elems.len() {
+            0 => Some(self.alloc(ExprKind::Unit, span)),
+            1 if !trailing_comma => Some(elems[0]),
+            _ => Some(self.alloc(ExprKind::Tuple(elems), span)),
         }
-        let inner = self.parse_expr()?;
-        self.skip_newlines();
-        self.expect(TokenKind::RParen)?;
-        Some(inner)
     }
 
     fn parse_if(&mut self) -> Option<ExprId> {
@@ -618,6 +648,9 @@ mod tests {
             "(block => (| 1 (^ 2 (& 3 (<< 4 5)))))"
         );
         assert_eq!(body("(1 + 2) * 3"), "(block => (* (+ 1 2) 3))");
+        assert_eq!(body("(1, (2, 3))"), "(block => (tuple 1 (tuple 2 3)))");
+        assert_eq!(body("(1,)"), "(block => (tuple 1))");
+        assert_eq!(body("t.0.1 + t.2"), "(block => (+ (.1 (.0 t)) (.2 t)))");
     }
 
     #[test]
@@ -648,6 +681,11 @@ mod tests {
         assert_eq!(body("return\n"), "(block => (return))");
         assert_eq!(body("()"), "(block => ())");
         assert_eq!(body("let _ = f()"), "(block (let _ (call f)))");
+        assert_eq!(
+            body("let (a, (b, _)) = t"),
+            "(block (let (tuple a (tuple b _)) t))"
+        );
+        assert_eq!(body("let (a,) = t"), "(block (let (tuple a) t))");
     }
 
     #[test]
@@ -684,6 +722,10 @@ mod tests {
             ok("fn f(\n  a: int,\n) -> () { }"),
             "(fn f (a: int) -> () (block))"
         );
+        assert_eq!(
+            ok("fn f(p: (int, (bool, u8)), q: (int,), r: (int)) {}"),
+            "(fn f (p: (int, (bool, u8)) q: (int,) r: int) (block))"
+        );
     }
 
     #[test]
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `tuples.fe` and `tuple_errors.fe`, and the FIR pretty-printer test for projections.

- [ ] **Step 5: Update the language documentation**

Add chapter 6 (tuples) and renumber the tool and error chapters to 10 and 11 (`git mv`), then update the README.

Create `docs/language/06-tuples.md`:

````markdown
# 6. Tuples

A tuple groups a fixed number of values, which may have different types:

```ferro
let point = (3, -4)              // (i64, i64)
let entry = ('x', 2.5, true)     // (char, f64, bool)
```

The type of a tuple is written the same way: `(i64, i64)`, `(char, f64, bool)`. A tuple with one element needs a trailing comma, `(5,)`, because `(5)` is just `5` in parentheses. The empty tuple `()` is the unit type from [chapter 2](02-values-and-variables.md).

## Reading and writing fields

Fields are numbered from 0 and accessed with `.0`, `.1` and so on:

```ferro
let t = (1, (2.5, 'z'))
println("{} {}", t.0, t.1.1)     // 1 z
```

Asking for a field that doesn't exist (`t.2` on a pair) is error E0224. Fields of a `var` tuple can be assigned:

```ferro
var pair = (1, 2)
pair.0 = 10
pair.1 += pair.0                 // pair is now (10, 12)
pair = (pair.1, pair.0)          // swap: the right side is built before the assignment
```

## Destructuring with `let`

The left side of `let` is a pattern, so a tuple can be taken apart into variables:

```ferro
fn divmod(a: int, b: int) -> (int, int) {
    (a / b, a % b)
}

let (q, r) = divmod(17, 5)       // q == 3, r == 2
let (_, (x, _)) = (1, (2.5, 'z'))  // x == 2.5; `_` skips a part
var (lo, hi) = (0, 10)           // with `var`, every variable it binds is mutable
```

The pattern must have the same shape as the value: `let (a, b) = (1, 2, 3)` is a type error (E0202).

## Tuples in functions

Tuples can be passed to and returned from functions like any other value. This is the usual way to return more than one result:

```ferro
fn swap(p: (int, bool)) -> (bool, int) {
    (p.1, p.0)
}
```

## Printing

Tuples can't be printed with `{}` (E0218), but `{:?}` prints them, recursively, the same way Rust does:

```ferro
println("{:?}", (255, (2.5, 'z'), ()))   // (255, (2.5, 'z'), ())
println("{:?}", (42,))                   // (42,)
```

## What tuples can't do yet

- `==` and `<` don't work on tuples (E0219); compare the fields.
- For now a tuple is always copied when it is assigned or passed. Once ownership arrives (Plan 3), a tuple that contains a non-copyable value will move instead.
````

Rename `docs/language/06-the-ferro-tool.md` to `docs/language/10-the-ferro-tool.md` by applying this diff (`git apply` performs the rename; or `git mv` and edit by hand):

````diff
diff --git a/docs/language/06-the-ferro-tool.md b/docs/language/10-the-ferro-tool.md
similarity index 98%
rename from docs/language/06-the-ferro-tool.md
rename to docs/language/10-the-ferro-tool.md
index 5ca5acd..3abc145 100644
--- a/docs/language/06-the-ferro-tool.md
+++ b/docs/language/10-the-ferro-tool.md
@@ -1,4 +1,4 @@
-# 6. The `ferro` tool
+# 10. The `ferro` tool
 
 ```
 ferro <command> <file.fe> [options]
````

Rename `docs/language/07-errors.md` to `docs/language/11-errors.md` by applying this diff (`git apply` performs the rename; or `git mv` and edit by hand):

```diff
diff --git a/docs/language/07-errors.md b/docs/language/11-errors.md
similarity index 99%
rename from docs/language/07-errors.md
rename to docs/language/11-errors.md
index 8aeabe4..54f6ec2 100644
--- a/docs/language/07-errors.md
+++ b/docs/language/11-errors.md
@@ -1,4 +1,4 @@
-# 7. Error reference
+# 11. Error reference
 
 Every compiler error has a code. Errors print in this format:
 
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 0d063b4..3197659 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -34,8 +34,11 @@ $ ferro run fib.fe
 3. [Expressions and operators](03-expressions-and-operators.md): arithmetic, comparison, logic, precedence, blocks
 4. [Functions and control flow](04-functions-and-control-flow.md): `fn`, `if`, `while`, `loop`, `break`, `continue`, `return`
 5. [Printing, panics and overflow](05-printing-panics-and-overflow.md): `print`, `println`, format strings, `panic`, runtime checks
-6. [The `ferro` tool](06-the-ferro-tool.md): `run`, `build`, `check`, and their flags
-7. [Error reference](07-errors.md): every compiler error code and what it means
+6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
+10. [The `ferro` tool](10-the-ferro-tool.md): `run`, `build`, `check`, and their flags
+11. [Error reference](11-errors.md): every compiler error code and what it means
+
+Chapters 7 to 9 (structs and methods, enums, pattern matching) are being written as those features land.
 
 ## Status
 
@@ -44,10 +47,11 @@ $ ferro run fib.fe
 | Lexer: comments, newline rules, all literal forms | Implemented |
 | `int` (`i64`), `bool`, `()` | Implemented |
 | All integer widths, `f32`/`f64`, `char`, `as_` conversions | Implemented |
+| Tuples, `{:?}` debug printing | Implemented |
 | Functions, `let`/`var`, `if`/`while`/`loop` | Implemented |
 | `print`/`println`/`eprintln`, `panic` | Implemented |
 | Overflow and division checks | Implemented |
-| Structs, enums, `match`, tuples, methods | Planned (Plan 2) |
+| Structs, enums, `match`, methods | Planned (Plan 2) |
 | Ownership, borrows (`&T`, `&mut T`), `Box` | Planned (Plan 3) |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: tuples, field projections in FIR, {:?} for compound types"
```

---

### Task 4: Structs: declarations, literals, field access and assignment, `{:?}`

Adds `type Name struct { field: Type ... }`.

- **Types:** a struct is an *ADT* (`TyKind::Adt(AdtId)`), defined in `TyCtx.adts`. All type declarations are collected before any field type is resolved, so structs can refer to types declared later. A struct that contains itself by value is E0229.
- **Literals:** `Point { x: 1, y }` (shorthand for `y: y`). Initializers run in source order and the value is built in declaration order. Missing fields are E0221, duplicates E0223, unknown fields E0224. In `if`/`while` conditions, `Name {` starts the block, as in Rust (parenthesize a literal to use it there).
- **Fields:** `p.x` reads a field and `p.x = 1` assigns one (through `var`).
- **Codegen:** a C struct `ferro_adt<id>_<Name>` with members `f_<field>`; `{:?}` prints `Point { x: 1, y: 2 }`, or just `Empty` for a struct with no fields.

**Files:**
- Modify: `crates/ferro_codegen_c/src/types.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Modify: `docs/language/01-lexical-structure.md`
- Create: `docs/language/07-structs-and-methods.md`
- Modify: `docs/language/11-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/struct_errors.fe`
- Test: `tests/run/struct_init_order.fe`
- Test: `tests/run/structs.fe`

**Interfaces:**
- Consumes: Task 3's places, aggregates and `types.rs`.
- Produces:
  - `AdtId(pub u32)`, `AdtDef { name: String, span: Span, fields: Vec<FieldDef> }` (Task 6 replaces `fields` with `kind`), `FieldDef { name: String, sym: Symbol, ty: Ty }`, `AdtDef::field_index(Symbol) -> Option<usize>`.
  - `TyKind::Adt(AdtId)`, `TyCtx::{add_adt(AdtDef) -> Ty, adt(AdtId) -> &AdtDef, adt_of(Ty) -> Option<(AdtId, &AdtDef)>}`, `TyCtx.adts: Vec<AdtDef>`.
  - AST: `Item::Struct(StructDecl { name, fields: Vec<FieldDecl { name, ty }>, span })`, `ExprKind::StructLit(Ident, Vec<FieldInit { name, value }>)`. Parser: the `no_struct_lit` flag with `parse_cond` and `with_struct_lits(bool, f)`.
  - Sema: `Checker.type_by_name: HashMap<Symbol, Ty>`, `collect_types()`, `resolve_fields(&[FieldDecl]) -> Vec<FieldDef>`, `contains_adt`.
  - Error codes: E0212 now also for types, E0221, E0223, E0228 (duplicate field declaration), E0229.

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below.

Create `tests/fail/struct_errors.fe`:

```ferro
type Point struct {
    x: int
    y: int
}

type Node struct { // error: E0229 @ 6
    next: Node
}

type Point struct {} // error: E0212 @ 10

fn main() {
    let p = Point { x: 1 } // error: E0221 @ 13
    let q = Point { x: 1, y: 2, z: 3 } // error: E0224 @ 14
    let _ = q.w // error: E0224 @ 15
    q.x = 5 // error: E0208 @ 16
    let _ = Point { x: true, y: 1 } // error: E0202 @ 17
}
```

Create `tests/run/struct_init_order.fe`:

```ferro
// Field initializers run in the order they are written, not the order the
// fields are declared.
type Pair struct {
    a: int
    b: int
}

fn note(tag: int) -> int {
    println("eval {}", tag)
    tag
}

fn main() {
    let p = Pair { b: note(2), a: note(1) }
    println("{:?}", p)
    var q = Pair { a: 1, b: 2 }
    q = Pair { a: q.b, b: q.a }
    println("{:?}", q)
}

// expect:
// eval 2
// eval 1
// Pair { a: 1, b: 2 }
// Pair { a: 2, b: 1 }
```

Create `tests/run/structs.fe`:

```ferro
type Point struct {
    x: int
    y: int
}

type Rect struct {
    min: Point
    max: Point
    label: (char, u8)
}

type Empty struct {}

fn area(r: Rect) -> int {
    (r.max.x - r.min.x) * (r.max.y - r.min.y)
}

fn origin() -> Point {
    Point { x: 0, y: 0 }
}

fn main() {
    let x = 3
    let p = Point { y: 4, x }
    println("{} {}", p.x, p.y)
    println("{:?}", p)
    var r = Rect { min: origin(), max: p, label: ('r', 1) }
    println("{}", area(r))
    r.max.x = 10
    r.min.y -= 2
    println("{:?}", r)
    println("{}", area(r))
    println("{:?}", Empty {})
    let sum = Point { x: r.max.x + r.min.x, y: r.max.y + r.min.y }
    println("{:?}", sum)
}

// expect:
// 3 4
// Point { x: 3, y: 4 }
// 12
// Rect { min: Point { x: 0, y: -2 }, max: Point { x: 10, y: 4 }, label: ('r', 1) }
// 60
// Empty
// Point { x: 10, y: 2 }
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: the new `tests/run` / `tests/fail` programs fail (`failed to compile`, or an `expected [...] got [...]` mismatch); existing tests still pass.

- [ ] **Step 3: Implement**

Apply the changes below.

Modify `crates/ferro_codegen_c/src/types.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/types.rs b/crates/ferro_codegen_c/src/types.rs
index 52f06b9..df09198 100644
--- a/crates/ferro_codegen_c/src/types.rs
+++ b/crates/ferro_codegen_c/src/types.rs
@@ -16,6 +16,7 @@ pub(crate) fn c_type(m: &FirModule, ty: Ty) -> String {
         TyKind::Char => "uint32_t".to_string(),
         TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit".to_string(),
         TyKind::Tuple(_) => format!("ferro_tup{}", ty.0),
+        TyKind::Adt(id) => format!("ferro_adt{}_{}", id.0, m.tcx.adt(*id).name),
     }
 }
 
@@ -32,22 +33,23 @@ pub(crate) fn int_c_type(it: IntTy) -> &'static str {
     }
 }
 
-/// The C member name of field `i` of a value of type `ty`.
-pub(crate) fn field_name(_m: &FirModule, _ty: Ty, i: u32) -> String {
-    format!("f{i}")
+/// The C member name of field `i` of a value of type `ty`. Struct fields
+/// keep their names (prefixed, so a field called `int` is valid C).
+pub(crate) fn field_name(m: &FirModule, ty: Ty, i: u32) -> String {
+    match m.tcx.kind(ty) {
+        TyKind::Adt(id) => format!("f_{}", m.tcx.adt(*id).fields[i as usize].name),
+        _ => format!("f{i}"),
+    }
 }
 
 /// The compound types (those needing a C definition) that `ty` contains
 /// directly, i.e. that must be defined before it.
 fn components(m: &FirModule, ty: Ty) -> Vec<Ty> {
-    match m.tcx.kind(ty) {
-        TyKind::Tuple(elems) => elems.clone(),
-        _ => vec![],
-    }
+    field_tys(&m.tcx, ty).unwrap_or_default()
 }
 
 fn is_compound(m: &FirModule, ty: Ty) -> bool {
-    matches!(m.tcx.kind(ty), TyKind::Tuple(_))
+    matches!(m.tcx.kind(ty), TyKind::Tuple(_) | TyKind::Adt(_))
 }
 
 /// Every compound type in the program, each after the types it contains.
@@ -81,7 +83,12 @@ pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
     for &ty in &order {
         let name = c_type(m, ty);
         let _ = writeln!(out, "typedef struct {name} {{");
-        for (i, c) in components(m, ty).into_iter().enumerate() {
+        let fields = components(m, ty);
+        if fields.is_empty() {
+            // C doesn't allow empty structs.
+            let _ = writeln!(out, "    uint8_t unused;");
+        }
+        for (i, c) in fields.into_iter().enumerate() {
             let _ = writeln!(out, "    {} {};", c_type(m, c), field_name(m, ty, i as u32));
         }
         let _ = writeln!(out, "}} {name};");
@@ -130,6 +137,22 @@ fn emit_debug_fn(m: &FirModule, ty: Ty, out: &mut String) {
             }
             body.push(write_lit("f", if elems.len() == 1 { ",)" } else { ")" }));
         }
+        TyKind::Adt(id) => {
+            // Like Rust's derived Debug: `Point { x: 1, y: 2 }`, `Empty`.
+            let def = m.tcx.adt(*id);
+            if def.fields.is_empty() {
+                body.push(write_lit("f", &def.name));
+            } else {
+                body.push(write_lit("f", &format!("{} {{ ", def.name)));
+                for (i, fd) in def.fields.iter().enumerate() {
+                    let sep = if i > 0 { ", " } else { "" };
+                    body.push(write_lit("f", &format!("{sep}{}: ", fd.name)));
+                    let field = format!("v.{}", field_name(m, ty, i as u32));
+                    body.push(write_value(m, "f", &field, fd.ty, true));
+                }
+                body.push(write_lit("f", " }"));
+            }
+        }
         _ => unreachable!("not a compound type"),
     }
     for line in body {
@@ -149,6 +172,6 @@ pub(crate) fn write_value(m: &FirModule, stream: &str, v: &str, ty: Ty, debug: b
         TyKind::Char => format!("ferro_write_char({stream}, {v}, {debug});"),
         TyKind::Bool => format!("ferro_write_bool({stream}, {v});"),
         TyKind::Unit | TyKind::Never | TyKind::Error => write_lit(stream, "()"),
-        TyKind::Tuple(_) => format!("{}({stream}, {v});", debug_fn(m, ty)),
+        TyKind::Tuple(_) | TyKind::Adt(_) => format!("{}({stream}, {v});", debug_fn(m, ty)),
     }
 }
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index affb5f5..05e4148 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -13,7 +13,7 @@ pub struct BlockId(pub u32);
 /// One step from a value to a part of it.
 #[derive(Clone, Copy, Debug, PartialEq, Eq)]
 pub enum Proj {
-    /// The n-th field of a tuple.
+    /// The n-th field of a tuple or struct (in declaration order).
     Field(u32),
 }
 
@@ -80,7 +80,8 @@ pub enum Rvalue {
     Unary(UnOp, Operand),
     /// A primitive conversion (`x.as_T()`) to the given type.
     Cast(Operand, Ty),
-    /// Builds a value of type `ty` from its fields, in order. `ty` is a tuple.
+    /// Builds a value of type `ty` (a tuple or struct) from its fields, in
+    /// declaration order.
     Aggregate(Ty, Vec<Operand>),
 }
 
@@ -177,6 +178,16 @@ impl FirFn {
 pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
     match (tcx.kind(ty), p) {
         (TyKind::Tuple(elems), Proj::Field(i)) => elems.get(i as usize).copied(),
+        (TyKind::Adt(id), Proj::Field(i)) => tcx.adt(*id).fields.get(i as usize).map(|f| f.ty),
+        _ => None,
+    }
+}
+
+/// The field types of a tuple or struct, in declaration order.
+pub fn field_tys(tcx: &TyCtx, ty: Ty) -> Option<Vec<Ty>> {
+    match tcx.kind(ty) {
+        TyKind::Tuple(elems) => Some(elems.clone()),
+        TyKind::Adt(id) => Some(tcx.adt(*id).fields.iter().map(|f| f.ty).collect()),
         _ => None,
     }
 }
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index c2c470c..800a262 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -10,8 +10,8 @@ use std::collections::HashMap;
 
 use ferro_diag::Span;
 use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
-use ferro_syntax::Interner;
 use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatId, PatKind};
+use ferro_syntax::{Interner, Symbol};
 
 use crate::fir::*;
 
@@ -217,7 +217,9 @@ impl<'a> FnLowerer<'a> {
     fn is_place_expr(&self, e: ExprId) -> bool {
         match &self.m.expr(e).kind {
             ExprKind::Name(_) => true,
-            ExprKind::TupleField(base, _, _) => self.is_place_expr(*base),
+            ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => {
+                self.is_place_expr(*base)
+            }
             _ => false,
         }
     }
@@ -233,10 +235,20 @@ impl<'a> FnLowerer<'a> {
             ExprKind::TupleField(base, index, _) => {
                 self.place_of(*base).project(Proj::Field(*index))
             }
+            ExprKind::Field(base, name) => {
+                let index = self.field_index(self.t.ty(*base), name.sym);
+                self.place_of(*base).project(Proj::Field(index))
+            }
             _ => self.temp_of(e),
         }
     }
 
+    /// The declaration-order index of field `sym` in struct type `ty`.
+    fn field_index(&self, ty: Ty, sym: Symbol) -> u32 {
+        let (_, def) = self.t.tcx.adt_of(ty).expect("field access on a struct");
+        def.field_index(sym).expect("field checked by sema") as u32
+    }
+
     fn temp_of(&mut self, e: ExprId) -> Place {
         let tmp = self.temp(self.t.ty(e));
         self.lower_into(&tmp, e);
@@ -301,7 +313,8 @@ impl<'a> FnLowerer<'a> {
             | ExprKind::Bool(_)
             | ExprKind::Unit
             | ExprKind::Name(_)
-            | ExprKind::TupleField(..) => {
+            | ExprKind::TupleField(..)
+            | ExprKind::Field(..) => {
                 let op = self.operand(e);
                 self.assign(dest, Rvalue::Use(op), span);
             }
@@ -319,6 +332,20 @@ impl<'a> FnLowerer<'a> {
                 let ops = self.operands(elems);
                 self.assign(dest, Rvalue::Aggregate(self.t.ty(e), ops), span);
             }
+            ExprKind::StructLit(_, fields) => {
+                // Evaluate in source order, then build in declaration order.
+                let ty = self.t.ty(e);
+                let values: Vec<ExprId> = fields.iter().map(|f| f.value).collect();
+                let ops = self.operands(&values);
+                let mut ordered: Vec<(u32, Operand)> = fields
+                    .iter()
+                    .zip(ops)
+                    .map(|(f, op)| (self.field_index(ty, f.name.sym), op))
+                    .collect();
+                ordered.sort_by_key(|(i, _)| *i);
+                let ops = ordered.into_iter().map(|(_, op)| op).collect();
+                self.assign(dest, Rvalue::Aggregate(ty, ops), span);
+            }
             ExprKind::MethodCall(recv, _, _) => match self.t.method[&e] {
                 MethodRes::Cast(ty) => {
                     let op = self.operand(*recv);
@@ -438,7 +465,7 @@ impl<'a> FnLowerer<'a> {
                 }
                 self.diverge(Terminator::Return);
             }
-            ExprKind::Str(_) | ExprKind::Field(..) | ExprKind::Error => {
+            ExprKind::Str(_) | ExprKind::Error => {
                 panic!(
                     "unexpected expression in lowering at {span:?}; type checking should have rejected it"
                 )
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index ab3159d..7697f42 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -103,8 +103,11 @@ impl Validator<'_> {
                 Ok(*ty)
             }
             Rvalue::Aggregate(ty, ops) => {
-                let Some(fields) = self.m.tcx.tuple_elems(*ty) else {
-                    return Err(format!("aggregate of non-tuple `{}`", self.ty_name(*ty)));
+                let Some(fields) = field_tys(&self.m.tcx, *ty) else {
+                    return Err(format!(
+                        "aggregate of `{}`, which has no fields",
+                        self.ty_name(*ty)
+                    ));
                 };
                 if fields.len() != ops.len() {
                     return Err(format!(
@@ -117,7 +120,7 @@ impl Validator<'_> {
                     self.expect_ty(
                         &format!("aggregate field {i}"),
                         self.operand_ty(op)?,
-                        *field_ty,
+                        field_ty,
                     )?;
                 }
                 Ok(*ty)
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index ffab6b8..05392f9 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -7,7 +7,9 @@ use ferro_diag::{Diagnostic, Diagnostics, Span};
 use ferro_syntax::ast::*;
 use ferro_syntax::{Interner, Symbol};
 
-use crate::{FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables, Ty, TyKind};
+use crate::{
+    AdtDef, AdtId, FieldDef, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables, Ty, TyKind,
+};
 
 pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
     check_with(module, interner, diags, true)
@@ -31,10 +33,12 @@ pub fn check_with(
             ..Tables::default()
         },
         fn_by_name: HashMap::new(),
+        type_by_name: HashMap::new(),
         scopes: vec![],
         ret_ty: Ty::UNIT,
         loops: vec![],
     };
+    cx.collect_types();
     cx.collect_fns();
     if require_main {
         cx.check_main();
@@ -65,6 +69,8 @@ pub(crate) struct Checker<'a> {
     pub(crate) diags: &'a mut Diagnostics,
     pub(crate) t: Tables,
     pub(crate) fn_by_name: HashMap<Symbol, FnId>,
+    /// User-defined types by name.
+    pub(crate) type_by_name: HashMap<Symbol, Ty>,
     pub(crate) scopes: Vec<HashMap<Symbol, LocalId>>,
     pub(crate) ret_ty: Ty,
     pub(crate) loops: Vec<LoopCx>,
@@ -97,7 +103,12 @@ impl Checker<'_> {
                 let elems = elems.iter().map(|e| self.resolve_type(e)).collect();
                 self.t.tcx.intern(TyKind::Tuple(elems))
             }
-            &TypeExprKind::Named(sym) => match primitive_type(self.name(sym)) {
+            &TypeExprKind::Named(sym) => match self
+                .type_by_name
+                .get(&sym)
+                .copied()
+                .or_else(|| primitive_type(self.name(sym)))
+            {
                 Some(ty) => ty,
                 None => {
                     let msg = format!("cannot find type `{}` in this scope", self.name(sym));
@@ -119,10 +130,104 @@ impl Checker<'_> {
         id
     }
 
+    /// Registers every struct, then resolves field types (so fields can
+    /// refer to types declared later), then rejects infinitely sized types.
+    fn collect_types(&mut self) {
+        let mut decls = vec![];
+        for item in &self.m.items {
+            let Item::Struct(st) = item else { continue };
+            let name = st.name;
+            if let Some(&prev) = self.type_by_name.get(&name.sym) {
+                let prev_span = self.t.tcx.adt_of(prev).unwrap().1.span;
+                let msg = format!(
+                    "the type `{}` is defined multiple times",
+                    self.name(name.sym)
+                );
+                self.err(
+                    Diagnostic::error("E0212", msg)
+                        .primary(name.span, "redefined here")
+                        .secondary(prev_span, "first defined here"),
+                );
+                continue;
+            }
+            let ty = self.t.tcx.add_adt(AdtDef {
+                name: self.name(name.sym).to_string(),
+                span: name.span,
+                fields: vec![],
+            });
+            self.type_by_name.insert(name.sym, ty);
+            decls.push((ty, st));
+        }
+        for (ty, st) in &decls {
+            let fields = self.resolve_fields(&st.fields);
+            let (id, _) = self.t.tcx.adt_of(*ty).unwrap();
+            self.t.tcx.adts[id.0 as usize].fields = fields;
+        }
+        for (ty, _) in &decls {
+            let (id, def) = self.t.tcx.adt_of(*ty).unwrap();
+            if self.contains_adt(*ty, id, &mut vec![]) {
+                let msg = format!("recursive type `{}` has infinite size", def.name);
+                let span = def.span;
+                self.err(
+                    Diagnostic::error("E0229", msg)
+                        .primary(span, "recursive without indirection")
+                        .hint("a type can't contain itself directly; `Box[T]` (coming with ownership) will allow this"),
+                );
+            }
+        }
+    }
+
+    /// Resolves field declarations, reporting duplicate names (E0228).
+    fn resolve_fields(&mut self, decls: &[FieldDecl]) -> Vec<FieldDef> {
+        let mut fields: Vec<FieldDef> = vec![];
+        for (j, f) in decls.iter().enumerate() {
+            if let Some(first) = decls[..j].iter().find(|g| g.name.sym == f.name.sym) {
+                let msg = format!(
+                    "field `{}` is declared more than once",
+                    self.name(f.name.sym)
+                );
+                self.err(
+                    Diagnostic::error("E0228", msg)
+                        .primary(f.name.span, "declared again here")
+                        .secondary(first.name.span, "first declared here"),
+                );
+                continue;
+            }
+            let ty = self.resolve_type(&f.ty);
+            fields.push(FieldDef {
+                name: self.name(f.name.sym).to_string(),
+                sym: f.name.sym,
+                ty,
+            });
+        }
+        fields
+    }
+
+    /// True if a value of type `ty` contains a value of ADT `target` by
+    /// value. `visiting` guards against cycles that don't involve `target`.
+    fn contains_adt(&self, ty: Ty, target: AdtId, visiting: &mut Vec<AdtId>) -> bool {
+        let field_tys: Vec<Ty> = match self.t.tcx.kind(ty) {
+            TyKind::Tuple(elems) => elems.clone(),
+            TyKind::Adt(id) => {
+                if visiting.contains(id) {
+                    return false;
+                }
+                visiting.push(*id);
+                self.t.tcx.adt(*id).fields.iter().map(|f| f.ty).collect()
+            }
+            _ => return false,
+        };
+        field_tys.into_iter().any(|t| {
+            matches!(self.t.tcx.kind(t), TyKind::Adt(id) if *id == target)
+                || self.contains_adt(t, target, visiting)
+        })
+    }
+
     fn collect_fns(&mut self) {
         for (i, item) in self.m.items.iter().enumerate() {
-            let Item::Fn(f) = item;
-            self.collect_fn(f, FnSource::Item(i));
+            if let Item::Fn(f) = item {
+                self.collect_fn(f, FnSource::Item(i));
+            }
         }
     }
 
@@ -573,4 +678,56 @@ mod tests {
         assert_eq!(body_codes("let _ = (1, 2) == (1, 2)"), ["E0219"]);
         assert_eq!(body_codes("(1, 2).0 = 5"), ["E0213"]);
     }
+
+    #[test]
+    fn structs() {
+        let point = "type Point struct {\n x: int\n y: int\n}\n";
+        ok(&format!(
+            "{point}fn main() {{ let p = Point {{ x: 1, y: 2 }}\n let _: int = p.x + p.y }}"
+        ));
+        ok(&format!(
+            "{point}fn main() {{ let x = 1\n let y = 2\n var p = Point {{ y, x }}\n p.x = 5\n p.y += p.x }}"
+        ));
+        ok(&format!(
+            "{point}type Line struct {{ a: Point, b: Point }}\nfn len(l: Line) -> int {{ l.b.x - l.a.x }}\nfn main() {{ let _ = len(Line {{ a: Point {{ x: 0, y: 0 }}, b: Point {{ x: 3, y: 4 }} }}) }}"
+        ));
+        // Field types can refer to types declared later.
+        ok(
+            "type A struct { b: B }\ntype B struct { x: u8 }\nfn main() { let a = A { b: B { x: 1 } }\n let _: u8 = a.b.x }",
+        );
+        ok("type Unit struct {}\nfn main() { let _ = Unit {} }");
+        let with = |body: &str| codes(&format!("{point}fn main() {{\n{body}\n}}"));
+        assert_eq!(with("let _ = Point { x: 1 }"), ["E0221"]);
+        assert_eq!(with("let _ = Point { x: 1, y: 2, z: 3 }"), ["E0224"]);
+        assert_eq!(with("let _ = Point { x: 1, x: 2, y: 3 }"), ["E0223"]);
+        assert_eq!(with("let _ = Point { x: true, y: 2 }"), ["E0202"]);
+        assert_eq!(with("let _ = Nope { x: 1 }"), ["E0204"]);
+        assert_eq!(
+            with("let p = Point { x: 1, y: 2 }\n let _ = p.z"),
+            ["E0224"]
+        );
+        assert_eq!(with("let p = Point { x: 1, y: 2 }\n p.x = 3"), ["E0208"]);
+        assert_eq!(
+            with("let p = Point { x: 1, y: 2 }\n println(\"{}\", p)"),
+            ["E0218"]
+        );
+        assert_eq!(
+            with("let p = Point { x: 1, y: 2 }\n let _ = p == p"),
+            ["E0219"]
+        );
+        assert_eq!(
+            codes("type P struct { x: int }\ntype P struct {}\nfn main() {}"),
+            ["E0212"]
+        );
+        assert_eq!(
+            codes("type P struct { x: int, x: bool }\nfn main() {}"),
+            ["E0228"]
+        );
+        assert_eq!(codes("type P struct { x: Nope }\nfn main() {}"), ["E0204"]);
+        assert_eq!(codes("type N struct { next: N }\nfn main() {}"), ["E0229"]);
+        assert_eq!(
+            codes("type A struct { b: (int, B) }\ntype B struct { a: A }\nfn main() {}"),
+            ["E0229", "E0229"]
+        );
+    }
 }
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index d831f1a..34d123a 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -91,16 +91,23 @@ impl Checker<'_> {
             }
             ExprKind::Field(base, name) => {
                 let base_ty = self.expr(*base);
-                if base_ty != Ty::ERROR {
-                    let msg = format!(
-                        "no field `{}` on type `{}`",
-                        self.name(name.sym),
-                        self.ty_name(base_ty)
-                    );
-                    self.err(Diagnostic::error("E0224", msg).primary(name.span, "unknown field"));
+                if base_ty == Ty::ERROR {
+                    return Ty::ERROR;
                 }
+                if let Some((_, def)) = self.t.tcx.adt_of(base_ty)
+                    && let Some(i) = def.field_index(name.sym)
+                {
+                    return def.fields[i].ty;
+                }
+                let msg = format!(
+                    "no field `{}` on type `{}`",
+                    self.name(name.sym),
+                    self.ty_name(base_ty)
+                );
+                self.err(Diagnostic::error("E0224", msg).primary(name.span, "unknown field"));
                 Ty::ERROR
             }
+            ExprKind::StructLit(name, fields) => self.struct_lit(e, *name, fields),
             ExprKind::If(cond, then, els) => {
                 self.expect(*cond, Ty::BOOL);
                 let then_ty = self.block(then, expected);
@@ -352,7 +359,7 @@ impl Checker<'_> {
     fn place_root(&self, e: ExprId) -> Option<(ExprId, Symbol)> {
         match &self.m.expr(e).kind {
             ExprKind::Name(sym) => Some((e, *sym)),
-            ExprKind::TupleField(base, _, _) => self.place_root(*base),
+            ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => self.place_root(*base),
             _ => None,
         }
     }
@@ -393,6 +400,59 @@ impl Checker<'_> {
         Ty::UNIT
     }
 
+    fn struct_lit(&mut self, e: ExprId, name: Ident, fields: &[FieldInit]) -> Ty {
+        let Some(ty) = self.type_by_name.get(&name.sym).copied() else {
+            for f in fields {
+                self.expr(f.value);
+            }
+            let msg = format!("cannot find struct `{}` in this scope", self.name(name.sym));
+            self.err(Diagnostic::error("E0204", msg).primary(name.span, "not found"));
+            return Ty::ERROR;
+        };
+        let def = self.t.tcx.adt_of(ty).unwrap().1.clone();
+        let mut seen: Vec<(Symbol, Span)> = vec![];
+        for f in fields {
+            let Some(i) = def.field_index(f.name.sym) else {
+                self.expr(f.value);
+                let msg = format!(
+                    "struct `{}` has no field named `{}`",
+                    def.name,
+                    self.name(f.name.sym)
+                );
+                self.err(Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field"));
+                continue;
+            };
+            if let Some(&(_, first)) = seen.iter().find(|(s, _)| *s == f.name.sym) {
+                self.expr(f.value);
+                let msg = format!("field `{}` specified more than once", self.name(f.name.sym));
+                self.err(
+                    Diagnostic::error("E0223", msg)
+                        .primary(f.name.span, "used again here")
+                        .secondary(first, "first used here"),
+                );
+                continue;
+            }
+            seen.push((f.name.sym, f.name.span));
+            self.expect(f.value, def.fields[i].ty);
+        }
+        let missing: Vec<String> = def
+            .fields
+            .iter()
+            .filter(|fd| !seen.iter().any(|(s, _)| *s == fd.sym))
+            .map(|fd| format!("`{}`", fd.name))
+            .collect();
+        if !missing.is_empty() {
+            let msg = format!(
+                "missing field(s) {} in initializer of `{}`",
+                missing.join(", "),
+                def.name
+            );
+            let span = self.span(e);
+            self.err(Diagnostic::error("E0221", msg).primary(span, ""));
+        }
+        ty
+    }
+
     // ----- control flow --------------------------------------------------
 
     fn break_expr(&mut self, span: Span, value: Option<ExprId>) -> Ty {
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 1ee493a..4605757 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -12,4 +12,4 @@ pub use format::FmtPiece;
 pub use tables::{
     Builtin, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, MethodRes, Res, Tables,
 };
-pub use ty::{FloatTy, IntTy, Ty, TyCtx, TyKind};
+pub use ty::{AdtDef, AdtId, FieldDef, FloatTy, IntTy, Ty, TyCtx, TyKind};
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index f82fc90..ee30c47 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -27,6 +27,7 @@ impl FnSource {
         match self {
             FnSource::Item(i) => match &m.items[i] {
                 Item::Fn(f) => f,
+                _ => panic!("item {i} is not a function"),
             },
         }
     }
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index ffce437..7910ae9 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -3,6 +3,9 @@
 
 use std::collections::HashMap;
 
+use ferro_diag::Span;
+use ferro_syntax::Symbol;
+
 /// An interned type. Compare with `==`; look up its structure with
 /// `TyCtx::kind`.
 #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
@@ -104,6 +107,8 @@ pub enum TyKind {
     Unit,
     /// `(A, B)`; never empty (the empty tuple is `Unit`).
     Tuple(Vec<Ty>),
+    /// A user-defined struct.
+    Adt(AdtId),
     Never,
     Error,
 }
@@ -126,12 +131,40 @@ impl Ty {
     pub const ERROR: Ty = Ty(14);
 }
 
+/// Index into `TyCtx::adts`.
+#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
+pub struct AdtId(pub u32);
+
+/// A user-defined type.
+#[derive(Clone, Debug)]
+pub struct AdtDef {
+    pub name: String,
+    /// The span of the name in the declaration.
+    pub span: Span,
+    pub fields: Vec<FieldDef>,
+}
+
+#[derive(Clone, Debug)]
+pub struct FieldDef {
+    pub name: String,
+    pub sym: Symbol,
+    pub ty: Ty,
+}
+
+impl AdtDef {
+    /// The index of the field called `sym`.
+    pub fn field_index(&self, sym: Symbol) -> Option<usize> {
+        self.fields.iter().position(|f| f.sym == sym)
+    }
+}
+
 /// Owns every type in a program. `TyCtx::new` pre-interns the primitive
 /// types at the fixed ids of the `Ty::*` constants.
 #[derive(Clone, Debug)]
 pub struct TyCtx {
     kinds: Vec<TyKind>,
     map: HashMap<TyKind, Ty>,
+    pub adts: Vec<AdtDef>,
 }
 
 impl Default for TyCtx {
@@ -145,6 +178,7 @@ impl TyCtx {
         let mut tcx = TyCtx {
             kinds: vec![],
             map: HashMap::new(),
+            adts: vec![],
         };
         for it in IntTy::ALL {
             tcx.intern(TyKind::Int(it));
@@ -173,6 +207,25 @@ impl TyCtx {
         ty
     }
 
+    /// Registers a user-defined type and returns its type.
+    pub fn add_adt(&mut self, def: AdtDef) -> Ty {
+        let id = AdtId(self.adts.len() as u32);
+        self.adts.push(def);
+        self.intern(TyKind::Adt(id))
+    }
+
+    pub fn adt(&self, id: AdtId) -> &AdtDef {
+        &self.adts[id.0 as usize]
+    }
+
+    /// The definition if `ty` is a user-defined type.
+    pub fn adt_of(&self, ty: Ty) -> Option<(AdtId, &AdtDef)> {
+        match self.kind(ty) {
+            TyKind::Adt(id) => Some((*id, self.adt(*id))),
+            _ => None,
+        }
+    }
+
     /// Every interned type, in id order.
     pub fn all(&self) -> impl Iterator<Item = Ty> + use<> {
         (0..self.kinds.len() as u32).map(Ty)
@@ -221,6 +274,7 @@ impl TyCtx {
                     format!("({})", elems.join(", "))
                 }
             }
+            TyKind::Adt(id) => self.adt(*id).name.clone(),
             TyKind::Never => "!".into(),
             TyKind::Error => "{error}".into(),
         }
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index 940c1b0..afa02ba 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -50,6 +50,21 @@ pub struct Ident {
 #[derive(Debug)]
 pub enum Item {
     Fn(FnDecl),
+    Struct(StructDecl),
+}
+
+/// `type Name struct { field: Type ... }`
+#[derive(Debug)]
+pub struct StructDecl {
+    pub name: Ident,
+    pub fields: Vec<FieldDecl>,
+    pub span: Span,
+}
+
+#[derive(Debug)]
+pub struct FieldDecl {
+    pub name: Ident,
+    pub ty: TypeExpr,
 }
 
 #[derive(Debug)]
@@ -103,6 +118,12 @@ pub enum Stmt {
     Expr(ExprId),
 }
 
+#[derive(Debug)]
+pub struct FieldInit {
+    pub name: Ident,
+    pub value: ExprId,
+}
+
 #[derive(Debug)]
 pub struct Pat {
     pub kind: PatKind,
@@ -145,6 +166,9 @@ pub enum ExprKind {
     Field(ExprId, Ident),
     /// `(a, b)`; `(a,)` is a one-element tuple.
     Tuple(Vec<ExprId>),
+    /// `Name { field: value, other }`; the shorthand `other` is stored as
+    /// `other: other` (a `Name` expression).
+    StructLit(Ident, Vec<FieldInit>),
     /// `base.0`; the span is that of the index.
     TupleField(ExprId, u32, Span),
     /// `if cond { then } else <else>` where `else` is a `Block` or `If` expr.
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index 0a80bf9..d6170ac 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -28,6 +28,15 @@ impl Dumper<'_> {
 
     fn item(&self, item: &Item) -> String {
         match item {
+            Item::Struct(st) => {
+                let mut parts = vec![format!("struct {}", self.name(st.name.sym))];
+                parts.extend(
+                    st.fields
+                        .iter()
+                        .map(|f| format!("({}: {})", self.name(f.name.sym), self.ty(&f.ty))),
+                );
+                format!("({})", parts.join(" "))
+            }
             Item::Fn(f) => {
                 let params: Vec<String> = f
                     .params
@@ -148,6 +157,15 @@ impl Dumper<'_> {
                 parts.extend(elems.iter().map(|e| self.expr(*e)));
                 format!("({})", parts.join(" "))
             }
+            ExprKind::StructLit(name, fields) => {
+                let mut parts = vec![format!("struct-lit {}", self.name(name.sym))];
+                parts.extend(
+                    fields
+                        .iter()
+                        .map(|f| format!("({} {})", self.name(f.name.sym), self.expr(f.value))),
+                );
+                format!("({})", parts.join(" "))
+            }
             ExprKind::TupleField(base, index, _) => format!("(.{index} {})", self.expr(*base)),
             ExprKind::If(c, then, els) => match els {
                 Some(e) => format!(
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index 1350965..5a74930 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -21,6 +21,7 @@ pub fn parse(file: &SourceFile, interner: &mut Interner, diags: &mut Diagnostics
         module: Module::default(),
         diags,
         underscore,
+        no_struct_lit: false,
     }
     .parse_module()
 }
@@ -32,6 +33,9 @@ struct Parser<'a> {
     diags: &'a mut Diagnostics,
     /// The symbol for `_`, which is a wildcard pattern rather than a name.
     underscore: Symbol,
+    /// Set while parsing the condition of `if`/`while`, where `x {` starts
+    /// the body rather than a struct literal (as in Rust).
+    no_struct_lit: bool,
 }
 
 impl Parser<'_> {
@@ -41,6 +45,12 @@ impl Parser<'_> {
         &self.tokens[self.pos].kind
     }
 
+    /// The token `n` positions ahead (`peek_at(0)` is `peek()`).
+    fn peek_at(&self, n: usize) -> &TokenKind {
+        let i = (self.pos + n).min(self.tokens.len() - 1);
+        &self.tokens[i].kind
+    }
+
     fn peek_span(&self) -> Span {
         self.tokens[self.pos].span
     }
@@ -131,14 +141,27 @@ impl Parser<'_> {
         }
     }
 
-    /// Skip to the next `fn` keyword or end of file.
+    /// Skip to the next item keyword (`fn`, `type`, `impl`) or end of file.
     fn recover_item(&mut self) {
         self.bump();
-        while !matches!(self.peek(), TokenKind::Fn | TokenKind::Eof) {
+        while !matches!(
+            self.peek(),
+            TokenKind::Fn | TokenKind::Type | TokenKind::Impl | TokenKind::Eof
+        ) {
             self.bump();
         }
     }
 
+    /// Runs `f` with struct literals allowed or not, restoring the old
+    /// setting afterwards.
+    fn with_struct_lits<T>(&mut self, allowed: bool, f: impl FnOnce(&mut Self) -> T) -> T {
+        let saved = self.no_struct_lit;
+        self.no_struct_lit = !allowed;
+        let result = f(self);
+        self.no_struct_lit = saved;
+        result
+    }
+
     // ----- items ---------------------------------------------------------
 
     fn parse_module(mut self) -> Module {
@@ -150,7 +173,11 @@ impl Parser<'_> {
                     Some(f) => self.module.items.push(Item::Fn(f)),
                     None => self.recover_item(),
                 },
-                TokenKind::Type | TokenKind::Impl | TokenKind::Struct | TokenKind::Enum => {
+                TokenKind::Type => match self.parse_type_decl() {
+                    Some(item) => self.module.items.push(item),
+                    None => self.recover_item(),
+                },
+                TokenKind::Impl => {
                     let what = self.peek().describe();
                     let span = self.peek_span();
                     self.diags.push(
@@ -163,7 +190,7 @@ impl Parser<'_> {
                     self.recover_item();
                 }
                 _ => {
-                    self.error_expected("an item (`fn`)");
+                    self.error_expected("an item (`fn` or `type`)");
                     self.recover_item();
                 }
             }
@@ -171,6 +198,61 @@ impl Parser<'_> {
         self.module
     }
 
+    /// `type Name struct { ... }`
+    fn parse_type_decl(&mut self) -> Option<Item> {
+        let start = self.expect(TokenKind::Type)?;
+        let name = self.expect_ident("a type name")?;
+        match self.peek() {
+            TokenKind::Struct => {
+                self.bump();
+                let (fields, end) = self.parse_field_decls()?;
+                Some(Item::Struct(StructDecl {
+                    name,
+                    fields,
+                    span: start.to(end),
+                }))
+            }
+            TokenKind::Enum => {
+                let span = self.peek_span();
+                self.diags.push(
+                    Diagnostic::error("E0199", "`enum` declarations are not supported yet")
+                        .primary(span, "not supported in this version of ferro"),
+                );
+                None
+            }
+            _ => {
+                self.error_expected("`struct` or `enum`");
+                None
+            }
+        }
+    }
+
+    /// `{ name: Type ... }`, one field per line or separated by commas.
+    /// Returns the fields and the span of the closing `}`.
+    fn parse_field_decls(&mut self) -> Option<(Vec<FieldDecl>, Span)> {
+        self.expect(TokenKind::LBrace)?;
+        let mut fields = vec![];
+        loop {
+            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Comma) {}
+            if self.at(&TokenKind::RBrace) {
+                break;
+            }
+            let name = self.expect_ident("a field name")?;
+            self.expect(TokenKind::Colon)?;
+            let ty = self.parse_type()?;
+            fields.push(FieldDecl { name, ty });
+            if !matches!(
+                self.peek(),
+                TokenKind::Newline | TokenKind::Comma | TokenKind::RBrace
+            ) {
+                self.error_expected("a newline, `,` or `}` after the field");
+                return None;
+            }
+        }
+        let end = self.expect(TokenKind::RBrace)?;
+        Some((fields, end))
+    }
+
     fn parse_fn(&mut self) -> Option<FnDecl> {
         let start = self.expect(TokenKind::Fn)?;
         let name = self.expect_ident("a function name")?;
@@ -240,6 +322,10 @@ impl Parser<'_> {
     // ----- blocks and statements -----------------------------------------
 
     fn parse_block(&mut self) -> Option<Block> {
+        self.with_struct_lits(true, Self::parse_block_inner)
+    }
+
+    fn parse_block_inner(&mut self) -> Option<Block> {
         let start = self.expect(TokenKind::LBrace)?;
         let mut stmts = vec![];
         let mut tail = None;
@@ -329,6 +415,13 @@ impl Parser<'_> {
     /// comma. Returns the items, whether a trailing comma was present, and
     /// the span of the closing `)`.
     fn parse_parenthesized<T>(
+        &mut self,
+        item: impl FnMut(&mut Self) -> Option<T>,
+    ) -> Option<(Vec<T>, bool, Span)> {
+        self.with_struct_lits(true, |p| p.parse_parenthesized_inner(item))
+    }
+
+    fn parse_parenthesized_inner<T>(
         &mut self,
         mut item: impl FnMut(&mut Self) -> Option<T>,
     ) -> Option<(Vec<T>, bool, Span)> {
@@ -496,6 +589,9 @@ impl Parser<'_> {
             TokenKind::Str(s) => ExprKind::Str(s),
             TokenKind::True => ExprKind::Bool(true),
             TokenKind::False => ExprKind::Bool(false),
+            TokenKind::Ident(_) if !self.no_struct_lit && self.peek_at(1) == &TokenKind::LBrace => {
+                return self.parse_struct_lit();
+            }
             TokenKind::Ident(sym) => ExprKind::Name(sym),
             TokenKind::LParen => return self.parse_paren(),
             TokenKind::LBrace => {
@@ -506,7 +602,7 @@ impl Parser<'_> {
             TokenKind::If => return self.parse_if(),
             TokenKind::While => {
                 self.bump();
-                let cond = self.parse_expr()?;
+                let cond = self.parse_cond()?;
                 let body = self.parse_block()?;
                 let span = span.to(body.span);
                 return Some(self.alloc(ExprKind::While(cond, body), span));
@@ -575,9 +671,43 @@ impl Parser<'_> {
         }
     }
 
+    /// The condition of `if`/`while`: no struct literals at the top level.
+    fn parse_cond(&mut self) -> Option<ExprId> {
+        self.with_struct_lits(false, Self::parse_expr)
+    }
+
+    /// `Name { field: value, shorthand, ... }`
+    fn parse_struct_lit(&mut self) -> Option<ExprId> {
+        let name = self.expect_ident("a struct name")?;
+        self.expect(TokenKind::LBrace)?;
+        let mut fields = vec![];
+        let end = self.with_struct_lits(true, |p| {
+            loop {
+                while p.eat(&TokenKind::Newline) {}
+                if p.at(&TokenKind::RBrace) {
+                    break;
+                }
+                let field = p.expect_ident("a field name")?;
+                let value = if p.eat(&TokenKind::Colon) {
+                    p.parse_expr()?
+                } else {
+                    p.alloc(ExprKind::Name(field.sym), field.span)
+                };
+                fields.push(FieldInit { name: field, value });
+                while p.eat(&TokenKind::Newline) {}
+                if !p.eat(&TokenKind::Comma) {
+                    break;
+                }
+            }
+            while p.eat(&TokenKind::Newline) {}
+            p.expect(TokenKind::RBrace)
+        })?;
+        Some(self.alloc(ExprKind::StructLit(name, fields), name.span.to(end)))
+    }
+
     fn parse_if(&mut self) -> Option<ExprId> {
         let start = self.bump().span; // if
-        let cond = self.parse_expr()?;
+        let cond = self.parse_cond()?;
         let then = self.parse_block()?;
         let mut end = then.span;
         // Allow `else` on the line after the closing `}`.
@@ -728,6 +858,40 @@ mod tests {
         );
     }
 
+    #[test]
+    fn structs() {
+        assert_eq!(
+            ok("type P struct {\n  x: int\n  y: (u8, bool)\n}"),
+            "(struct P (x: int) (y: (u8, bool)))"
+        );
+        assert_eq!(ok("type E struct {}"), "(struct E)");
+        assert_eq!(
+            ok("type P struct { x: int, y: int, }"),
+            "(struct P (x: int) (y: int))"
+        );
+        assert_eq!(
+            body("P { x: 1, y }.x"),
+            "(block => (. (struct-lit P (x 1) (y y)) x))"
+        );
+        assert_eq!(
+            body("P {\n  x: 1,\n  y: Q { z: 2 },\n}"),
+            "(block => (struct-lit P (x 1) (y (struct-lit Q (z 2)))))"
+        );
+        // In conditions, `x {` starts the body, but parentheses re-allow literals.
+        assert_eq!(
+            body("if x { 1 } else { 2 }"),
+            "(block => (if x (block => 1) (block => 2)))"
+        );
+        assert_eq!(
+            body("while (P { a: 1 }).a < n { }"),
+            "(block => (while (< (. (struct-lit P (a 1)) a) n) (block)))"
+        );
+        assert_eq!(
+            body("if f(P { a: 1 }) { }"),
+            "(block => (if (call f (struct-lit P (a 1))) (block)))"
+        );
+    }
+
     #[test]
     fn errors_recover() {
         // A bad statement is reported and parsing continues with the next one.
@@ -735,9 +899,13 @@ mod tests {
         assert_eq!(codes, vec!["E0101", "E0102"]);
         assert!(dump.ends_with("(fn g () (block => 2))"), "{dump}");
         // Unsupported items are skipped.
-        let (dump, codes) = parse_str("type P struct {}\nfn main() {}");
+        let (dump, codes) = parse_str("impl P {}\nfn main() {}");
         assert_eq!(codes, vec!["E0199"]);
         assert_eq!(dump, "(fn main () (block))");
+        // A bad item doesn't swallow the next `type` or `fn`.
+        let (dump, codes) = parse_str("type P struct { x }\ntype Q struct {}\nfn main() {}");
+        assert_eq!(codes, vec!["E0101"]);
+        assert_eq!(dump, "(struct Q)\n(fn main () (block))");
         // Junk at top level.
         assert_eq!(parse_str("42\nfn main() {}").1, vec!["E0101"]);
         // Two expressions on one line.
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `structs.fe`, `struct_init_order.fe` and `struct_errors.fe`.

- [ ] **Step 5: Update the language documentation**

Add chapter 7 (structs; methods follow in Task 5), and update the lexical chapter, errors and README.

Modify `docs/language/01-lexical-structure.md`:

````diff
diff --git a/docs/language/01-lexical-structure.md b/docs/language/01-lexical-structure.md
index 220f16c..185f86c 100644
--- a/docs/language/01-lexical-structure.md
+++ b/docs/language/01-lexical-structure.md
@@ -70,7 +70,7 @@ fn let var type struct enum impl match if else for in while loop
 break continue return true false self Self
 ```
 
-`type`, `struct`, `enum`, `impl`, `match`, `for`, `in`, `self` and `Self` are reserved now and will be used by planned features.
+`enum`, `impl`, `match`, `for`, `in`, `self` and `Self` are reserved now and will be used by planned features.
 
 ## Operators and punctuation
 
````

Create `docs/language/07-structs-and-methods.md`:

````markdown
# 7. Structs and methods

## Declaring a struct

A struct groups named fields into one type:

```ferro
type Point struct {
    x: int
    y: int
}
```

Write one field per line, or separate fields with commas: `type Point struct { x: int, y: int }`. A field can have any type, including tuples and other structs, and a struct may use types declared later in the file. A struct can't contain itself, directly or through other structs or tuples (E0229): its size would be infinite. Recursive data will be possible with `Box[T]`, which comes with ownership.

A struct with no fields is written `type Empty struct {}`.

## Creating values

A struct literal names the type and gives every field a value, in any order:

```ferro
let p = Point { x: 1, y: 2 }
let q = Point {
    y: 4,
    x: 3,
}
```

If a variable has the same name as a field, `Point { x, y }` is short for `Point { x: x, y: y }`.

Every field must be given exactly once. A missing field is E0221, a field the struct doesn't have is E0224, and a field given twice is E0223. Initializers run in the order they are **written**, so in `Pair { b: f(), a: g() }` the call `f()` happens first.

### Struct literals in conditions

In the condition of `if` and `while`, `Name {` starts the body of the `if`, not a struct literal (the same rule as Rust). Wrap the literal in parentheses when you need one there:

```ferro
if p == origin { ... }                  // `origin` is a variable
while (Point { x: 0, y: 0 }).x < n { }  // parentheses allow the literal
```

## Fields

Read a field with `.name`. Fields of a `var` struct can be assigned, at any depth:

```ferro
var r = Rect { min: Point { x: 0, y: 0 }, max: Point { x: 3, y: 4 } }
r.max.x = 10
r.min.y -= 2
```

Assigning a field of a `let` struct is E0208, the same as assigning the variable itself. Reading a field that doesn't exist is E0224.

## Structs in functions

Structs can be passed to and returned from functions:

```ferro
fn area(r: Rect) -> int {
    (r.max.x - r.min.x) * (r.max.y - r.min.y)
}

fn origin() -> Point {
    Point { x: 0, y: 0 }
}
```

For now a struct is copied when it is assigned or passed. With ownership (Plan 3), structs will **move** instead: after `let b = a`, `a` can no longer be used, and you write `a.clone()` to keep both.

## Printing

`{:?}` prints a struct like Rust's derived `Debug`:

```ferro
println("{:?}", Point { x: 3, y: 4 })   // Point { x: 3, y: 4 }
println("{:?}", Empty {})               // Empty
```

`{}` doesn't work on structs (E0218), and neither do `==` and `<` (E0219). Compare the fields instead.

## Methods

*Planned* (next): `impl` blocks with methods and associated functions.
````

Modify `docs/language/11-errors.md`:

```diff
diff --git a/docs/language/11-errors.md b/docs/language/11-errors.md
index 54f6ec2..ac009c8 100644
--- a/docs/language/11-errors.md
+++ b/docs/language/11-errors.md
@@ -29,7 +29,7 @@ The compiler reports as many independent errors as it can in one run.
 |---|---|
 | E0101 | Expected one thing and found another. Common cases: two expressions on one line (`a b`), or a `let` without a name |
 | E0102 | Expected an expression, e.g. after a trailing `+` |
-| E0199 | A declaration that isn't supported yet (`type`, `struct`, `enum`, `impl`) |
+| E0199 | A declaration that isn't supported yet (`enum`, `impl`) |
 
 ## Names and types (E02xx)
 
@@ -46,17 +46,21 @@ The compiler reports as many independent errors as it can in one run.
 | E0209 | `break` or `continue` outside a loop |
 | E0210 | `break` with a value inside `while` (only `loop` can produce a value) |
 | E0211 | No `fn main()`, or `main` has parameters or a return type |
-| E0212 | Two functions with the same name |
-| E0213 | The left side of `=` is not a variable |
+| E0212 | Two functions, or two types, with the same name |
+| E0213 | The left side of `=` is not a variable or a field of one |
 | E0214 | Calling something that isn't a function |
 | E0215 | `print`/`println`/`eprintln`/`panic` whose first argument isn't a string literal |
 | E0216 | A malformed format string (an unclosed `{`, or a stray `}`) |
 | E0217 | The number of placeholders doesn't match the number of arguments, or `panic` got more than one argument |
 | E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()` |
 | E0219 | An operator applied to a type that doesn't support it, e.g. `true + true` or `-x` with `x: u8` |
-| E0224 | Accessing a field that doesn't exist |
+| E0221 | A struct literal that leaves out some fields |
+| E0223 | A struct literal that gives the same field twice |
+| E0224 | A field that doesn't exist, in a field access or a struct literal |
 | E0225 | Calling a method that doesn't exist |
 | E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
+| E0228 | A struct that declares the same field twice |
+| E0229 | A struct that contains itself, so its size would be infinite |
 | E0299 | A feature that isn't supported yet (e.g. string values) |
 
 Ownership errors (E03xx) and pattern errors (E04xx) arrive with Plans 3 and 2.
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 3197659..212b629 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -35,10 +35,11 @@ $ ferro run fib.fe
 4. [Functions and control flow](04-functions-and-control-flow.md): `fn`, `if`, `while`, `loop`, `break`, `continue`, `return`
 5. [Printing, panics and overflow](05-printing-panics-and-overflow.md): `print`, `println`, format strings, `panic`, runtime checks
 6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
+7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields
 10. [The `ferro` tool](10-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 11. [Error reference](11-errors.md): every compiler error code and what it means
 
-Chapters 7 to 9 (structs and methods, enums, pattern matching) are being written as those features land.
+Chapters 8 and 9 (enums, pattern matching) are being written as those features land.
 
 ## Status
 
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: structs (declarations, literals, field access and assignment, {:?})"
```

---

### Task 5: `impl` blocks: methods, associated functions, receivers, `Self`

Adds `impl Name { fn ... }`.

- **Receivers:** `self`, `&self` and `&mut self`. A method call `x.m(args)` borrows its receiver automatically: it takes `&x` or `&mut x`, passes an existing reference through, or reborrows `&mut` as `&`. A `&mut self` method needs a mutable place: a `var` binding or something reached through `&mut` (E0302).
- **Associated functions:** functions without a receiver, called as `Type.f(args)`. Calling a method on the type, or an associated function on a value, is E0232. `self` outside an `impl` is E0231, and `impl` on a built-in type is E0230.
- **`Self`** names the `impl` type in signatures, struct literals and paths (`Self.new()`).
- **References** exist only as receivers for now: `TyKind::Ref(mutable, Ty)`, with field access through them (auto-deref). `&T` parameters and `&x` expressions come with ownership in Plan 3.
- **Symbols:** each FIR function has a unique C symbol: `f_<name>` for free functions and `m<adt>_<name>` for methods.
- **Harness:** a compiler panic while building one test program is caught (`catch_unwind`) and reported as that file's failure, instead of stopping every worker.

**Files:**
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_codegen_c/src/types.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Modify: `crates/ferro_syntax/src/symbol.rs`
- Modify: `crates/ferro_tests/tests/harness.rs`
- Modify: `docs/language/01-lexical-structure.md`
- Modify: `docs/language/07-structs-and-methods.md`
- Modify: `docs/language/11-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/method_errors.fe`
- Test: `tests/run/methods.fe`

**Interfaces:**
- Consumes: Task 4's ADTs and `type_by_name`; Task 1's `FnSource`.
- Produces:
  - `FnSource::Method { item: usize, index: usize }`; `FnInfo.{owner: Option<Ty>, receiver: Option<ReceiverKind>}`.
  - AST: `Item::Impl(ImplDecl { ty: Ident, fns: Vec<FnDecl>, span })`, `FnDecl.receiver: Option<Receiver { kind: ReceiverKind::{Value, Ref, RefMut}, span }>`.
  - `TyKind::Ref(bool /*mutable*/, Ty)`, `TyCtx::{pointee(Ty) -> Option<(Ty, bool)>, auto_deref(Ty) -> Ty, lookup(&TyKind) -> Option<Ty>}`; `Interner::find(&str) -> Option<Symbol>`.
  - `MethodRes::{Cast(Ty), Method(FnId), Assoc(FnId)}`.
  - Sema: `Checker.{methods: HashMap<(Ty, Symbol), FnId>, self_ty: Option<Ty>}`, `type_name_expr(ExprId) -> Option<Ty>`, `assoc_call`, `place_mutability(ExprId) -> PlaceMut::{NotPlace, Local(LocalId), BehindRef(bool)}`.
  - FIR: `Proj::Deref`, `Rvalue::Ref(bool, Place)`, `FirFn.{name /* "Rect.area" */, symbol /* "m0_area" */}`. Lowering: `receiver(FnId, ExprId) -> Operand`, `call_fn(&Place, FnId, Vec<Operand>, Span)`, `deref_place_of(ExprId) -> Place`.

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below.

Create `tests/fail/method_errors.fe`:

```ferro
type P struct {
    x: int
}

impl P {
    fn new() -> Self { P { x: 0 } }
    fn read(&self) -> int { self.x }
    fn poke(&mut self) { self.x += 1 }
    fn bad(&self) {
        self.x = 2 // error: E0208 @ 10
        self.poke() // error: E0302 @ 11
    }
}

impl Nope {} // error: E0204 @ 15

fn free(&self) {} // error: E0231 @ 17

fn main() {
    let p = P.new()
    p.poke() // error: E0302 @ 21
    let _ = p.missing() // error: E0225 @ 22
    let _ = P.read() // error: E0232 @ 23
    let _ = p.new() // error: E0232 @ 24
}
```

Create `tests/run/methods.fe`:

```ferro
type Counter struct {
    n: int
    step: int
}

impl Counter {
    fn new(step: int) -> Self {
        Self { n: 0, step }
    }

    fn get(&self) -> int {
        self.n
    }

    fn bump(&mut self) {
        self.n += self.step
    }

    fn bump_twice(&mut self) -> int {
        self.bump()
        self.bump()
        self.get()
    }

    fn into_parts(self) -> (int, int) {
        (self.n, self.step)
    }

    fn show(&self) {
        println("{:?}", self)
    }
}

type Rect struct {
    w: f64
    h: f64
}

impl Rect {
    fn square(side: f64) -> Rect {
        Rect { w: side, h: side }
    }

    fn area(&self) -> f64 {
        self.w * self.h
    }

    fn scale(&mut self, k: f64) {
        self.w *= k
        self.h *= k
    }
}

fn main() {
    var c = Counter.new(5)
    c.bump()
    println("{}", c.get())
    println("{}", c.bump_twice())
    c.show()
    println("{:?}", c.into_parts())
    println("{}", Counter.new(2).bump_twice())
    var r = Rect.square(2.0)
    r.scale(1.5)
    println("{} {:?}", r.area(), r)
    println("{}", Rect { w: 2.0, h: 0.25 }.area())
}

// expect:
// 5
// 15
// Counter { n: 15, step: 5 }
// (15, 5)
// 4
// 9 Rect { w: 3.0, h: 3.0 }
// 0.5
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: the new `tests/run` / `tests/fail` programs fail (`failed to compile`, or an `expected [...] got [...]` mismatch); existing tests still pass.

- [ ] **Step 3: Implement**

Apply the changes below.

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 1e0e0f3..3280a7f 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -35,8 +35,8 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
     }
     let _ = writeln!(
         out,
-        "int main(void) {{\n    f_{}();\n    return 0;\n}}",
-        m.fns[m.main].name
+        "int main(void) {{\n    {}();\n    return 0;\n}}",
+        m.fns[m.main].symbol
     );
     out
 }
@@ -79,7 +79,7 @@ fn signature(m: &FirModule, f: &FirFn) -> String {
     } else {
         params.join(", ")
     };
-    format!("static {} f_{}({})", c_type(m, f.ret_ty), f.name, params)
+    format!("static {} {}({})", c_type(m, f.ret_ty), f.symbol, params)
 }
 
 /// A C string literal for arbitrary bytes. Non-printable bytes, quotes,
@@ -137,6 +137,7 @@ impl FnGen<'_> {
                 Proj::Field(i) => {
                     let _ = write!(out, ".{}", field_name(self.m, ty, *i));
                 }
+                Proj::Deref => out = format!("(*{out})"),
             }
             ty = project_ty(&self.m.tcx, ty, *proj).expect("projection checked by validate");
         }
@@ -182,6 +183,7 @@ impl FnGen<'_> {
         match rv {
             Rvalue::Use(op) => self.operand(op),
             Rvalue::Cast(op, ty) => self.cast(op, *ty),
+            Rvalue::Ref(_, place) => format!("(&{})", self.place(place)),
             Rvalue::Aggregate(ty, ops) => {
                 // A compound literal evaluates every operand before the
                 // assignment, so `t = (t.1, t.0)` works.
@@ -282,9 +284,9 @@ impl FnGen<'_> {
                         let args: Vec<String> = args.iter().map(|a| self.operand(a)).collect();
                         let _ = writeln!(
                             self.out,
-                            "    {} = f_{}({});",
+                            "    {} = {}({});",
                             self.place(dest),
-                            self.m.fns[*i].name,
+                            self.m.fns[*i].symbol,
                             args.join(", ")
                         );
                     }
```

Modify `crates/ferro_codegen_c/src/types.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/types.rs b/crates/ferro_codegen_c/src/types.rs
index df09198..c5e9421 100644
--- a/crates/ferro_codegen_c/src/types.rs
+++ b/crates/ferro_codegen_c/src/types.rs
@@ -17,6 +17,7 @@ pub(crate) fn c_type(m: &FirModule, ty: Ty) -> String {
         TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit".to_string(),
         TyKind::Tuple(_) => format!("ferro_tup{}", ty.0),
         TyKind::Adt(id) => format!("ferro_adt{}_{}", id.0, m.tcx.adt(*id).name),
+        TyKind::Ref(_, inner) => format!("{} *", c_type(m, *inner)),
     }
 }
 
@@ -173,5 +174,7 @@ pub(crate) fn write_value(m: &FirModule, stream: &str, v: &str, ty: Ty, debug: b
         TyKind::Bool => format!("ferro_write_bool({stream}, {v});"),
         TyKind::Unit | TyKind::Never | TyKind::Error => write_lit(stream, "()"),
         TyKind::Tuple(_) | TyKind::Adt(_) => format!("{}({stream}, {v});", debug_fn(m, ty)),
+        // References print what they point to, as in Rust.
+        TyKind::Ref(_, inner) => write_value(m, stream, &format!("(*{v})"), *inner, debug),
     }
 }
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index 05e4148..0f1cb44 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -15,6 +15,8 @@ pub struct BlockId(pub u32);
 pub enum Proj {
     /// The n-th field of a tuple or struct (in declaration order).
     Field(u32),
+    /// The value a reference points to.
+    Deref,
 }
 
 /// A memory location: a local, followed by projections into it
@@ -83,6 +85,8 @@ pub enum Rvalue {
     /// Builds a value of type `ty` (a tuple or struct) from its fields, in
     /// declaration order.
     Aggregate(Ty, Vec<Operand>),
+    /// `&place` (`false`) or `&mut place` (`true`).
+    Ref(bool, Place),
 }
 
 #[derive(Clone, Debug)]
@@ -146,7 +150,12 @@ pub struct LocalDecl {
 
 #[derive(Clone, Debug)]
 pub struct FirFn {
+    /// The name for humans: `area`, or `Rect.area` for a method.
     pub name: String,
+    /// A name for the function that is unique in the program and a valid C
+    /// identifier: `f_area` for a free function, `m0_area` for a method of
+    /// the first user-defined type.
+    pub symbol: String,
     pub param_count: usize,
     pub ret_ty: Ty,
     pub locals: Vec<LocalDecl>,
@@ -179,6 +188,7 @@ pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
     match (tcx.kind(ty), p) {
         (TyKind::Tuple(elems), Proj::Field(i)) => elems.get(i as usize).copied(),
         (TyKind::Adt(id), Proj::Field(i)) => tcx.adt(*id).fields.get(i as usize).map(|f| f.ty),
+        (TyKind::Ref(_, inner), Proj::Deref) => Some(*inner),
         _ => None,
     }
 }
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index 800a262..816a24a 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -10,7 +10,7 @@ use std::collections::HashMap;
 
 use ferro_diag::Span;
 use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
-use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatId, PatKind};
+use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatId, PatKind, ReceiverKind};
 use ferro_syntax::{Interner, Symbol};
 
 use crate::fir::*;
@@ -83,8 +83,14 @@ impl<'a> FnLowerer<'a> {
         self.cur = self.new_block();
         self.lower_block_into(&return_place(), &decl.body);
         self.terminate(Terminator::Return);
+        let base = self.interner.get(info.name).to_string();
+        let (name, symbol) = match info.owner.and_then(|t| self.t.tcx.adt_of(t)) {
+            Some((adt, def)) => (format!("{}.{base}", def.name), format!("m{}_{base}", adt.0)),
+            None => (base.clone(), format!("f_{base}")),
+        };
         FirFn {
-            name: self.interner.get(info.name).to_string(),
+            name,
+            symbol,
             param_count: info.params.len(),
             ret_ty: info.sig.ret,
             locals: self.locals,
@@ -233,16 +239,28 @@ impl<'a> FnLowerer<'a> {
                 other => panic!("name expression {e:?} does not resolve to a local: {other:?}"),
             },
             ExprKind::TupleField(base, index, _) => {
-                self.place_of(*base).project(Proj::Field(*index))
+                self.deref_place_of(*base).project(Proj::Field(*index))
             }
             ExprKind::Field(base, name) => {
-                let index = self.field_index(self.t.ty(*base), name.sym);
-                self.place_of(*base).project(Proj::Field(index))
+                let base_ty = self.t.ty(*base);
+                let index = self.field_index(self.t.tcx.auto_deref(base_ty), name.sym);
+                self.deref_place_of(*base).project(Proj::Field(index))
             }
             _ => self.temp_of(e),
         }
     }
 
+    /// The place of `e`, dereferenced if `e` is a reference: fields are
+    /// accessed through references automatically.
+    fn deref_place_of(&mut self, e: ExprId) -> Place {
+        let place = self.place_of(e);
+        if self.t.tcx.pointee(self.t.ty(e)).is_some() {
+            place.project(Proj::Deref)
+        } else {
+            place
+        }
+    }
+
     /// The declaration-order index of field `sym` in struct type `ty`.
     fn field_index(&self, ty: Ty, sym: Symbol) -> u32 {
         let (_, def) = self.t.tcx.adt_of(ty).expect("field access on a struct");
@@ -346,11 +364,20 @@ impl<'a> FnLowerer<'a> {
                 let ops = ordered.into_iter().map(|(_, op)| op).collect();
                 self.assign(dest, Rvalue::Aggregate(ty, ops), span);
             }
-            ExprKind::MethodCall(recv, _, _) => match self.t.method[&e] {
+            ExprKind::MethodCall(recv, _, args) => match self.t.method[&e] {
                 MethodRes::Cast(ty) => {
                     let op = self.operand(*recv);
                     self.assign(dest, Rvalue::Cast(op, ty), span);
                 }
+                MethodRes::Method(id) => {
+                    let mut ops = vec![self.receiver(id, *recv)];
+                    ops.extend(self.operands(args));
+                    self.call_fn(dest, id, ops, span);
+                }
+                MethodRes::Assoc(id) => {
+                    let ops = self.operands(args);
+                    self.call_fn(dest, id, ops, span);
+                }
             },
             ExprKind::Binary(ast::BinOp::And, a, b) => self.short_circuit(dest, *a, *b, true),
             ExprKind::Binary(ast::BinOp::Or, a, b) => self.short_circuit(dest, *a, *b, false),
@@ -499,6 +526,57 @@ impl<'a> FnLowerer<'a> {
         self.switch_to(join);
     }
 
+    /// The receiver argument for method `id`: the value for `self`, or a
+    /// reference to the receiver for `&self` / `&mut self` (taken
+    /// automatically, as in Rust).
+    fn receiver(&mut self, id: FnId, recv: ExprId) -> Operand {
+        let info = self.t.fn_info(id);
+        let param_ty = info.sig.params[0];
+        let recv_ty = self.t.ty(recv);
+        let span = self.m.expr(recv).span;
+        let kind = info.receiver.expect("method has a receiver");
+        let wanted_mut = kind == ReceiverKind::RefMut;
+        match (kind, self.t.tcx.pointee(recv_ty)) {
+            // Already a reference of the right kind (`self` inside another
+            // method): pass it on.
+            (ReceiverKind::Ref | ReceiverKind::RefMut, Some((_, is_mut)))
+                if is_mut == wanted_mut =>
+            {
+                self.operand(recv)
+            }
+            // `&mut T` where `&T` is wanted: reborrow `&*self`.
+            (ReceiverKind::Ref | ReceiverKind::RefMut, Some(_)) => {
+                let place = self.place_of(recv).project(Proj::Deref);
+                let tmp = self.temp(param_ty);
+                self.assign(&tmp, Rvalue::Ref(wanted_mut, place), span);
+                Operand::Copy(tmp)
+            }
+            (ReceiverKind::Ref | ReceiverKind::RefMut, None) => {
+                let place = self.place_of(recv);
+                let tmp = self.temp(param_ty);
+                self.assign(&tmp, Rvalue::Ref(wanted_mut, place), span);
+                Operand::Copy(tmp)
+            }
+            (ReceiverKind::Value, Some(_)) => {
+                Operand::Copy(self.place_of(recv).project(Proj::Deref))
+            }
+            (ReceiverKind::Value, None) => self.operand(recv),
+        }
+    }
+
+    /// A call to a user function whose arguments are already lowered.
+    fn call_fn(&mut self, dest: &Place, id: FnId, args: Vec<Operand>, span: Span) {
+        let next = self.new_block();
+        self.terminate(Terminator::Call {
+            callee: Callee::Fn(id.0 as usize),
+            args,
+            dest: dest.clone(),
+            target: Some(next),
+            span,
+        });
+        self.switch_to(next);
+    }
+
     fn call(&mut self, dest: &Place, call: ExprId, callee: ExprId, args: &[ExprId]) {
         let span = self.m.expr(call).span;
         let (callee, args) = match self.t.res[&callee] {
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index d40a101..45392c1 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -12,6 +12,7 @@ pub fn place(p: &Place) -> String {
             Proj::Field(i) => {
                 let _ = write!(out, ".{i}");
             }
+            Proj::Deref => out = format!("(*{out})"),
         }
     }
     out
@@ -33,6 +34,8 @@ fn operand(op: &Operand) -> String {
 fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
     match rv {
         Rvalue::Cast(op, ty) => format!("{} as {}", operand(op), m.tcx.display(*ty)),
+        Rvalue::Ref(false, p) => format!("&{}", place(p)),
+        Rvalue::Ref(true, p) => format!("&mut {}", place(p)),
         Rvalue::Aggregate(ty, ops) => {
             let ops: Vec<String> = ops.iter().map(operand).collect();
             format!("{} {{ {} }}", m.tcx.display(*ty), ops.join(", "))
@@ -264,6 +267,48 @@ fn main() -> () {
         assert_eq!(got, expected);
     }
 
+    #[test]
+    fn methods_take_references_automatically() {
+        let src = "type C struct { n: int }
+impl C {
+    fn bump(&mut self) { self.n += 1 }
+    fn get(&self) -> int { self.n }
+}
+fn main() { var c = C { n: 0 }\n c.bump()\n let _ = c.get() }";
+        let m = lower(src);
+        assert_eq!(m.fns[0].name, "C.bump");
+        assert_eq!(m.fns[0].symbol, "m0_bump");
+        let expected = "\
+fn C.bump(_1: &mut C) -> () {
+  bb0:
+    (*_1).0 = (*_1).0 + 1
+    _0 = ()
+    return
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[0]), expected);
+        let expected = "\
+fn main() -> () {
+    let _1: C // c
+    let _2: ()
+    let _3: &mut C
+    let _4: i64
+    let _5: &C
+  bb0:
+    _1 = C { 0 }
+    _3 = &mut _1
+    _2 = C.bump(_3) -> bb1
+  bb1:
+    _5 = &_1
+    _4 = C.get(_5) -> bb2
+  bb2:
+    _0 = ()
+    return
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[2]), expected);
+    }
+
     #[test]
     fn loop_with_break_value() {
         let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index 7697f42..1d836bc 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -102,6 +102,18 @@ impl Validator<'_> {
                 self.operand_ty(a)?;
                 Ok(*ty)
             }
+            Rvalue::Ref(mutable, place) => {
+                let pointee = self.place_ty(place)?;
+                self.m
+                    .tcx
+                    .lookup(&TyKind::Ref(*mutable, pointee))
+                    .ok_or_else(|| {
+                        format!(
+                            "reference type to `{}` was never interned",
+                            self.ty_name(pointee)
+                        )
+                    })
+            }
             Rvalue::Aggregate(ty, ops) => {
                 let Some(fields) = field_tys(&self.m.tcx, *ty) else {
                     return Err(format!(
@@ -250,6 +262,7 @@ mod tests {
     fn unit_fn(stmts: Vec<Statement>, term: Terminator) -> FirFn {
         FirFn {
             name: "main".into(),
+            symbol: "f_main".into(),
             param_count: 0,
             ret_ty: Ty::UNIT,
             locals: vec![
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 05392f9..2b22dd7 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -34,6 +34,8 @@ pub fn check_with(
         },
         fn_by_name: HashMap::new(),
         type_by_name: HashMap::new(),
+        methods: HashMap::new(),
+        self_ty: None,
         scopes: vec![],
         ret_ty: Ty::UNIT,
         loops: vec![],
@@ -71,6 +73,10 @@ pub(crate) struct Checker<'a> {
     pub(crate) fn_by_name: HashMap<Symbol, FnId>,
     /// User-defined types by name.
     pub(crate) type_by_name: HashMap<Symbol, Ty>,
+    /// Methods and associated functions by (`impl` type, name).
+    pub(crate) methods: HashMap<(Ty, Symbol), FnId>,
+    /// The type `Self` refers to: the `impl` type, while checking one.
+    pub(crate) self_ty: Option<Ty>,
     pub(crate) scopes: Vec<HashMap<Symbol, LocalId>>,
     pub(crate) ret_ty: Ty,
     pub(crate) loops: Vec<LoopCx>,
@@ -103,6 +109,16 @@ impl Checker<'_> {
                 let elems = elems.iter().map(|e| self.resolve_type(e)).collect();
                 self.t.tcx.intern(TyKind::Tuple(elems))
             }
+            &TypeExprKind::Named(sym) if self.name(sym) == "Self" => match self.self_ty {
+                Some(ty) => ty,
+                None => {
+                    self.err(
+                        Diagnostic::error("E0204", "`Self` is only available inside `impl` blocks")
+                            .primary(t.span, "not inside an `impl`"),
+                    );
+                    Ty::ERROR
+                }
+            },
             &TypeExprKind::Named(sym) => match self
                 .type_by_name
                 .get(&sym)
@@ -225,39 +241,69 @@ impl Checker<'_> {
 
     fn collect_fns(&mut self) {
         for (i, item) in self.m.items.iter().enumerate() {
-            if let Item::Fn(f) = item {
-                self.collect_fn(f, FnSource::Item(i));
+            match item {
+                Item::Fn(f) => {
+                    if let Some(r) = f.receiver {
+                        self.err(
+                            Diagnostic::error(
+                                "E0231",
+                                "a `self` parameter is only allowed in an `impl` block",
+                            )
+                            .primary(r.span, "not a method"),
+                        );
+                    }
+                    let id = self.collect_fn(f, FnSource::Item(i), None);
+                    self.register_free_fn(f, id);
+                }
+                Item::Impl(imp) => self.collect_impl(i, imp),
+                Item::Struct(_) => {}
             }
         }
     }
 
-    fn collect_fn(&mut self, f: &FnDecl, source: FnSource) {
-        let params: Vec<Ty> = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
-        let ret = f
-            .ret
-            .as_ref()
-            .map(|t| self.resolve_type(t))
-            .unwrap_or(Ty::UNIT);
-        let param_locals = f
-            .params
-            .iter()
-            .zip(&params)
-            .map(|(p, &ty)| self.new_local(p.name, ty, false))
-            .collect();
-        for (j, p) in f.params.iter().enumerate() {
-            if let Some(first) = f.params[..j].iter().find(|q| q.name.sym == p.name.sym) {
+    fn collect_impl(&mut self, item: usize, imp: &ImplDecl) {
+        let owner = match self.type_by_name.get(&imp.ty.sym) {
+            Some(&ty) => ty,
+            None => {
+                let name = self.name(imp.ty.sym).to_string();
+                let (code, msg) = if primitive_type(&name).is_some() {
+                    (
+                        "E0230",
+                        format!("cannot define methods for the built-in type `{name}`"),
+                    )
+                } else {
+                    ("E0204", format!("cannot find type `{name}` in this scope"))
+                };
+                self.err(Diagnostic::error(code, msg).primary(imp.ty.span, ""));
+                Ty::ERROR
+            }
+        };
+        self.self_ty = Some(owner);
+        for (index, f) in imp.fns.iter().enumerate() {
+            let id = self.collect_fn(f, FnSource::Method { item, index }, Some(owner));
+            if owner == Ty::ERROR {
+                continue;
+            }
+            if let Some(&prev) = self.methods.get(&(owner, f.name.sym)) {
+                let prev_span = self.t.fns[prev.0 as usize].span;
                 let msg = format!(
-                    "identifier `{}` is bound more than once in this parameter list",
-                    self.name(p.name.sym)
+                    "`{}` is defined multiple times for `{}`",
+                    self.name(f.name.sym),
+                    self.ty_name(owner)
                 );
                 self.err(
-                    Diagnostic::error("E0206", msg)
-                        .primary(p.name.span, "bound again here")
-                        .secondary(first.name.span, "first bound here"),
+                    Diagnostic::error("E0212", msg)
+                        .primary(f.name.span, "redefined here")
+                        .secondary(prev_span, "first defined here"),
                 );
+            } else {
+                self.methods.insert((owner, f.name.sym), id);
             }
         }
-        let id = FnId(self.t.fns.len() as u32);
+        self.self_ty = None;
+    }
+
+    fn register_free_fn(&mut self, f: &FnDecl, id: FnId) {
         if let Some(&prev) = self.fn_by_name.get(&f.name.sym) {
             let prev_span = self.t.fns[prev.0 as usize].span;
             let msg = format!(
@@ -272,13 +318,61 @@ impl Checker<'_> {
         } else {
             self.fn_by_name.insert(f.name.sym, id);
         }
+    }
+
+    /// Resolves a function's signature and creates its parameter locals.
+    /// `owner` is the `impl` type for methods and associated functions.
+    fn collect_fn(&mut self, f: &FnDecl, source: FnSource, owner: Option<Ty>) -> FnId {
+        let mut params = vec![];
+        let mut param_locals = vec![];
+        let receiver = f.receiver.filter(|_| owner.is_some());
+        if let (Some(r), Some(owner)) = (receiver, owner) {
+            let ty = match r.kind {
+                ReceiverKind::Value => owner,
+                ReceiverKind::Ref => self.t.tcx.intern(TyKind::Ref(false, owner)),
+                ReceiverKind::RefMut => self.t.tcx.intern(TyKind::Ref(true, owner)),
+            };
+            let sym = self
+                .interner
+                .find("self")
+                .expect("`self` is interned by the parser");
+            params.push(ty);
+            param_locals.push(self.new_local(Ident { sym, span: r.span }, ty, false));
+        }
+        for p in &f.params {
+            let ty = self.resolve_type(&p.ty);
+            params.push(ty);
+            param_locals.push(self.new_local(p.name, ty, false));
+        }
+        let ret = f
+            .ret
+            .as_ref()
+            .map(|t| self.resolve_type(t))
+            .unwrap_or(Ty::UNIT);
+        for (j, p) in f.params.iter().enumerate() {
+            if let Some(first) = f.params[..j].iter().find(|q| q.name.sym == p.name.sym) {
+                let msg = format!(
+                    "identifier `{}` is bound more than once in this parameter list",
+                    self.name(p.name.sym)
+                );
+                self.err(
+                    Diagnostic::error("E0206", msg)
+                        .primary(p.name.span, "bound again here")
+                        .secondary(first.name.span, "first bound here"),
+                );
+            }
+        }
+        let id = FnId(self.t.fns.len() as u32);
         self.t.fns.push(FnInfo {
             name: f.name.sym,
             sig: FnSig { params, ret },
             params: param_locals,
+            owner,
+            receiver: receiver.map(|r| r.kind),
             source,
             span: f.name.span,
         });
+        id
     }
 
     fn check_main(&mut self) {
@@ -308,6 +402,7 @@ impl Checker<'_> {
     fn check_fn(&mut self, id: FnId) {
         let info = self.t.fns[id.0 as usize].clone();
         let f = info.source.decl(self.m);
+        self.self_ty = info.owner;
         self.ret_ty = info.sig.ret;
         let mut scope = HashMap::new();
         for local in &info.params {
@@ -730,4 +825,95 @@ mod tests {
             ["E0229", "E0229"]
         );
     }
+
+    const COUNTER: &str = "type Counter struct { n: int }
+impl Counter {
+    fn new() -> Self { Self { n: 0 } }
+    fn get(&self) -> int { self.n }
+    fn bump(&mut self) { self.n += 1 }
+    fn add(&mut self, k: int) -> int { self.bump()
+ self.n += k
+ self.get() }
+    fn into_n(self) -> int { self.n }
+}
+";
+
+    fn with_counter(body: &str) -> Vec<&'static str> {
+        codes(&format!("{COUNTER}fn main() {{\n{body}\n}}"))
+    }
+
+    #[test]
+    fn methods() {
+        assert_eq!(
+            with_counter(
+                "var c = Counter.new()\n c.bump()\n let _: int = c.add(2) + c.get()\n let _ = c.into_n()"
+            ),
+            Vec::<&str>::new()
+        );
+        assert_eq!(
+            with_counter("let _ = Counter.new().get()"),
+            Vec::<&str>::new()
+        );
+        assert_eq!(with_counter("let c = Counter.new()\n c.bump()"), ["E0302"]);
+        assert_eq!(
+            with_counter("let c = Counter.new()\n let _ = c.get()"),
+            Vec::<&str>::new()
+        );
+        assert_eq!(with_counter("var c = Counter.new()\n c.nope()"), ["E0225"]);
+        assert_eq!(
+            with_counter("var c = Counter.new()\n let _ = c.new()"),
+            ["E0232"]
+        );
+        assert_eq!(with_counter("let _ = Counter.get()"), ["E0232"]);
+        assert_eq!(with_counter("let _ = Counter.missing()"), ["E0225"]);
+        assert_eq!(
+            with_counter("var c = Counter.new()\n let _ = c.add()"),
+            ["E0203"]
+        );
+        assert_eq!(
+            with_counter("var c = Counter.new()\n let _ = c.add(true)"),
+            ["E0202"]
+        );
+        // Through `&self`, fields are read-only and `&mut self` methods can't be called.
+        assert_eq!(
+            codes(
+                "type P struct { x: int }\nimpl P {\n fn f(&self) { self.x = 1 }\n}\nfn main() {}"
+            ),
+            ["E0208"]
+        );
+        assert_eq!(
+            codes(
+                "type P struct { x: int }\nimpl P {\n fn g(&mut self) {}\n fn f(&self) { self.g() }\n}\nfn main() {}"
+            ),
+            ["E0302"]
+        );
+        // `self` can be printed and passed on.
+        ok(
+            "type P struct { x: int }\nimpl P {\n fn show(&self) { println(\"{:?} {}\", self, self.x) }\n fn twice(&mut self) { self.show()\n self.show() }\n}\nfn main() { var p = P { x: 1 }\n p.twice() }",
+        );
+    }
+
+    #[test]
+    fn impl_errors() {
+        assert_eq!(codes("impl Nope {}\nfn main() {}"), ["E0204"]);
+        assert_eq!(codes("impl int {}\nfn main() {}"), ["E0230"]);
+        assert_eq!(
+            codes("type P struct {}\nimpl P {\n fn a(&self) {}\n fn a(&self) {}\n}\nfn main() {}"),
+            ["E0212"]
+        );
+        assert_eq!(codes("fn f(&self) {}\nfn main() {}"), ["E0231"]);
+        assert_eq!(codes("fn f() -> Self { 1 }\nfn main() {}"), ["E0204"]);
+        assert_eq!(codes("fn main() { let _ = self }"), ["E0201"]);
+        // Methods are not free functions, and free functions are not methods.
+        assert_eq!(
+            codes(
+                "type P struct {}\nimpl P {\n fn new() -> P { P {} }\n}\nfn main() { let _ = new() }"
+            ),
+            ["E0201"]
+        );
+        // Different types may have methods with the same name.
+        ok(
+            "type A struct {}\ntype B struct {}\nimpl A { fn f(&self) {} }\nimpl B { fn f(&self) {} }\nfn main() { A {}.f()\n B {}.f() }",
+        );
+    }
 }
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index 34d123a..e81fa99 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -6,10 +6,20 @@ use ferro_diag::{Diagnostic, Span};
 use ferro_syntax::Symbol;
 use ferro_syntax::ast::*;
 
+use crate::LocalId;
 use crate::check::{Checker, LoopCx, LoopKind};
 use crate::format::parse_format;
 use crate::{Builtin, FmtPiece, MethodRes, Res, Ty, TyKind};
 
+/// See `Checker::place_mutability`.
+pub(crate) enum PlaceMut {
+    NotPlace,
+    /// The place is (part of) this local.
+    Local(LocalId),
+    /// The place is reached through a reference of this mutability.
+    BehindRef(bool),
+}
+
 impl Checker<'_> {
     /// Checks `e` with no expected type.
     pub(crate) fn expr(&mut self, e: ExprId) -> Ty {
@@ -74,6 +84,7 @@ impl Checker<'_> {
             }
             ExprKind::TupleField(base, index, index_span) => {
                 let base_ty = self.expr(*base);
+                let base_ty = self.t.tcx.auto_deref(base_ty);
                 if base_ty == Ty::ERROR {
                     return Ty::ERROR;
                 }
@@ -91,6 +102,7 @@ impl Checker<'_> {
             }
             ExprKind::Field(base, name) => {
                 let base_ty = self.expr(*base);
+                let base_ty = self.t.tcx.auto_deref(base_ty);
                 if base_ty == Ty::ERROR {
                     return Ty::ERROR;
                 }
@@ -354,31 +366,59 @@ impl Checker<'_> {
         }
     }
 
-    /// The variable at the root of a place expression (`x`, `x.0.1`), or
-    /// `None` if `e` is not a place.
-    fn place_root(&self, e: ExprId) -> Option<(ExprId, Symbol)> {
+    /// Whether the place expression `e` may be assigned or mutably
+    /// borrowed. Fields reached through a reference take the reference's
+    /// mutability; otherwise the root variable decides.
+    pub(crate) fn place_mutability(&self, e: ExprId) -> PlaceMut {
         match &self.m.expr(e).kind {
-            ExprKind::Name(sym) => Some((e, *sym)),
-            ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => self.place_root(*base),
-            _ => None,
+            ExprKind::Name(_) => match self.t.res.get(&e) {
+                Some(Res::Local(l)) => PlaceMut::Local(*l),
+                _ => PlaceMut::NotPlace,
+            },
+            ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => {
+                match self.t.tcx.pointee(self.t.ty(*base)) {
+                    Some((_, mutable)) => PlaceMut::BehindRef(mutable),
+                    None => self.place_mutability(*base),
+                }
+            }
+            _ => PlaceMut::NotPlace,
+        }
+    }
+
+    /// A short description of a place for messages: `p`, `self.x`, `t.0`.
+    fn place_text(&self, e: ExprId) -> String {
+        match &self.m.expr(e).kind {
+            ExprKind::Name(sym) => self.name(*sym).to_string(),
+            ExprKind::Field(base, name) => {
+                format!("{}.{}", self.place_text(*base), self.name(name.sym))
+            }
+            ExprKind::TupleField(base, i, _) => format!("{}.{i}", self.place_text(*base)),
+            _ => "this value".to_string(),
         }
     }
 
     fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
         let lhs_span = self.span(lhs);
-        let Some((root, sym)) = self.place_root(lhs) else {
-            self.expr(rhs);
-            self.err(
-                Diagnostic::error("E0213", "invalid left-hand side of assignment")
-                    .primary(lhs_span, "cannot assign to this expression"),
-            );
-            return Ty::UNIT;
-        };
-        let lhs_ty = self.expr(lhs);
-        if let Some(Res::Local(l)) = self.t.res.get(&root).copied() {
-            let info = self.t.local(l).clone();
-            if !info.mutable {
-                let msg = format!("cannot assign to immutable variable `{}`", self.name(sym));
+        let is_place = matches!(
+            self.m.expr(lhs).kind,
+            ExprKind::Name(_) | ExprKind::Field(..) | ExprKind::TupleField(..)
+        );
+        let lhs_ty = if is_place { self.expr(lhs) } else { Ty::ERROR };
+        match self.place_mutability(lhs) {
+            PlaceMut::NotPlace if !is_place || lhs_ty != Ty::ERROR => {
+                self.expr(rhs);
+                self.err(
+                    Diagnostic::error("E0213", "invalid left-hand side of assignment")
+                        .primary(lhs_span, "cannot assign to this expression"),
+                );
+                return Ty::UNIT;
+            }
+            PlaceMut::Local(l) if !self.t.local(l).mutable => {
+                let info = self.t.local(l).clone();
+                let msg = format!(
+                    "cannot assign to immutable variable `{}`",
+                    self.name(info.name)
+                );
                 self.err(
                     Diagnostic::error("E0208", msg)
                         .primary(lhs_span, "cannot assign")
@@ -386,6 +426,18 @@ impl Checker<'_> {
                         .hint("declare it with `var` to make it mutable"),
                 );
             }
+            PlaceMut::BehindRef(false) => {
+                let msg = format!(
+                    "cannot assign to `{}`, which is behind a `&` reference",
+                    self.place_text(lhs)
+                );
+                self.err(
+                    Diagnostic::error("E0208", msg)
+                        .primary(lhs_span, "cannot assign")
+                        .hint("take `&mut self` to modify fields in a method"),
+                );
+            }
+            _ => {}
         }
         // Compound assignment exists only for `+ - * / %` (see the lexer).
         match op {
@@ -401,7 +453,12 @@ impl Checker<'_> {
     }
 
     fn struct_lit(&mut self, e: ExprId, name: Ident, fields: &[FieldInit]) -> Ty {
-        let Some(ty) = self.type_by_name.get(&name.sym).copied() else {
+        let ty = if self.name(name.sym) == "Self" {
+            self.self_ty.filter(|t| *t != Ty::ERROR)
+        } else {
+            self.type_by_name.get(&name.sym).copied()
+        };
+        let Some(ty) = ty else {
             for f in fields {
                 self.expr(f.value);
             }
@@ -597,13 +654,53 @@ impl Checker<'_> {
         }
     }
 
+    /// If `e` is a bare name that refers to a type (`Point`, `Self`) rather
+    /// than a variable, that type.
+    fn type_name_expr(&self, e: ExprId) -> Option<Ty> {
+        let ExprKind::Name(sym) = self.m.expr(e).kind else {
+            return None;
+        };
+        if self.scopes.iter().any(|s| s.contains_key(&sym)) {
+            return None;
+        }
+        if self.name(sym) == "Self" {
+            return self.self_ty;
+        }
+        self.type_by_name.get(&sym).copied()
+    }
+
     fn method_call(&mut self, e: ExprId, recv: ExprId, name: Ident, args: &[ExprId]) -> Ty {
+        if let Some(owner) = self.type_name_expr(recv) {
+            return self.assoc_call(e, recv, owner, name, args);
+        }
         let recv_ty = self.expr(recv);
         if recv_ty == Ty::ERROR {
             self.check_args_only(args);
             return Ty::ERROR;
         }
         let method = self.name(name.sym).to_string();
+        let self_ty = self.t.tcx.auto_deref(recv_ty);
+        if let Some(&id) = self.methods.get(&(self_ty, name.sym)) {
+            let info = self.t.fn_info(id).clone();
+            let Some(receiver) = info.receiver else {
+                self.check_args_only(args);
+                let msg = format!("`{method}` is an associated function, not a method");
+                let hint = format!("call it as `{}.{method}(...)`", self.ty_name(self_ty));
+                self.err(
+                    Diagnostic::error("E0232", msg)
+                        .primary(name.span, "")
+                        .hint(hint),
+                );
+                return Ty::ERROR;
+            };
+            if receiver == ReceiverKind::RefMut {
+                self.check_mut_receiver(recv);
+            }
+            let what = format!("method `{method}`");
+            self.check_call_args(e, &what, &info.sig.params[1..], args);
+            self.t.method.insert(e, MethodRes::Method(id));
+            return info.sig.ret;
+        }
         if let Some(target) = method
             .strip_prefix("as_")
             .and_then(crate::check::primitive_type)
@@ -630,6 +727,87 @@ impl Checker<'_> {
         Ty::ERROR
     }
 
+    /// `Type.f(args)`: an associated function call.
+    fn assoc_call(
+        &mut self,
+        e: ExprId,
+        recv: ExprId,
+        owner: Ty,
+        name: Ident,
+        args: &[ExprId],
+    ) -> Ty {
+        self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
+        let method = self.name(name.sym).to_string();
+        let Some(&id) = self.methods.get(&(owner, name.sym)) else {
+            self.check_args_only(args);
+            let msg = format!(
+                "no associated function named `{method}` found for type `{}`",
+                self.ty_name(owner)
+            );
+            self.err(Diagnostic::error("E0225", msg).primary(name.span, "not found"));
+            return Ty::ERROR;
+        };
+        let info = self.t.fn_info(id).clone();
+        if info.receiver.is_some() {
+            self.check_args_only(args);
+            let msg = format!("`{method}` is a method, not an associated function");
+            self.err(
+                Diagnostic::error("E0232", msg)
+                    .primary(name.span, "")
+                    .hint(format!("call it on a value: `x.{method}(...)`")),
+            );
+            return Ty::ERROR;
+        }
+        let what = format!("function `{}.{method}`", self.ty_name(owner));
+        self.check_call_args(e, &what, &info.sig.params, args);
+        self.t.method.insert(e, MethodRes::Assoc(id));
+        info.sig.ret
+    }
+
+    /// A `&mut self` method needs a receiver that may be mutated (E0302).
+    fn check_mut_receiver(&mut self, recv: ExprId) {
+        let span = self.span(recv);
+        let recv_ty = self.t.ty(recv);
+        if let Some((_, mutable)) = self.t.tcx.pointee(recv_ty) {
+            if !mutable {
+                let msg = format!(
+                    "cannot borrow `*{}` as mutable, as it is behind a `&` reference",
+                    self.place_text(recv)
+                );
+                self.err(
+                    Diagnostic::error("E0302", msg)
+                        .primary(span, "")
+                        .hint("take `&mut self` instead"),
+                );
+            }
+            return;
+        }
+        match self.place_mutability(recv) {
+            PlaceMut::Local(l) if !self.t.local(l).mutable => {
+                let info = self.t.local(l).clone();
+                let msg = format!(
+                    "cannot borrow `{}` as mutable, as it is not declared as mutable",
+                    self.place_text(recv)
+                );
+                self.err(
+                    Diagnostic::error("E0302", msg)
+                        .primary(span, "")
+                        .secondary(info.span, "declared here")
+                        .hint("declare it with `var` to make it mutable"),
+                );
+            }
+            PlaceMut::BehindRef(false) => {
+                let msg = format!(
+                    "cannot borrow `{}` as mutable, as it is behind a `&` reference",
+                    self.place_text(recv)
+                );
+                self.err(Diagnostic::error("E0302", msg).primary(span, ""));
+            }
+            // Temporaries, `var`s and places behind `&mut` are fine.
+            _ => {}
+        }
+    }
+
     /// The conversions `x.as_T()` allows (the same set as Rust's `as`
     /// between primitive types).
     fn can_convert(&self, from: Ty, to: Ty) -> bool {
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index ee30c47..3444e40 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -2,7 +2,7 @@ use std::collections::HashMap;
 
 use ferro_diag::Span;
 use ferro_syntax::Symbol;
-use ferro_syntax::ast::{ExprId, FnDecl, Item, Module, PatId};
+use ferro_syntax::ast::{ExprId, FnDecl, Item, Module, PatId, ReceiverKind};
 
 use crate::{FmtPiece, Ty, TyCtx};
 
@@ -20,6 +20,8 @@ pub struct FnId(pub u32);
 pub enum FnSource {
     /// A top-level `fn`; the index is into `Module::items`.
     Item(usize),
+    /// Function `index` of the `impl` block at `Module::items[item]`.
+    Method { item: usize, index: usize },
 }
 
 impl FnSource {
@@ -29,6 +31,10 @@ impl FnSource {
                 Item::Fn(f) => f,
                 _ => panic!("item {i} is not a function"),
             },
+            FnSource::Method { item, index } => match &m.items[item] {
+                Item::Impl(imp) => &imp.fns[index],
+                _ => panic!("item {item} is not an impl block"),
+            },
         }
     }
 }
@@ -54,6 +60,10 @@ pub enum Res {
 pub enum MethodRes {
     /// `x.as_T()`: a primitive conversion to the given type.
     Cast(Ty),
+    /// `x.m(args)`: a method with a receiver. The receiver is passed first.
+    Method(FnId),
+    /// `Type.f(args)`: an associated function (no receiver).
+    Assoc(FnId),
 }
 
 #[derive(Clone, Debug)]
@@ -73,9 +83,13 @@ pub struct FnSig {
 #[derive(Clone, Debug)]
 pub struct FnInfo {
     pub name: Symbol,
+    /// Parameter types include the receiver, first.
     pub sig: FnSig,
-    /// One local per parameter, in order.
+    /// One local per parameter, in order (the receiver, `self`, first).
     pub params: Vec<LocalId>,
+    /// The type of the `impl` block for methods and associated functions.
+    pub owner: Option<Ty>,
+    pub receiver: Option<ReceiverKind>,
     pub source: FnSource,
     pub span: Span,
 }
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index 7910ae9..57f1776 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -109,6 +109,9 @@ pub enum TyKind {
     Tuple(Vec<Ty>),
     /// A user-defined struct.
     Adt(AdtId),
+    /// `&T` (`false`) or `&mut T` (`true`). In this version only method
+    /// receivers have reference types.
+    Ref(bool, Ty),
     Never,
     Error,
 }
@@ -231,6 +234,24 @@ impl TyCtx {
         (0..self.kinds.len() as u32).map(Ty)
     }
 
+    /// The type with structure `kind`, if it has been interned.
+    pub fn lookup(&self, kind: &TyKind) -> Option<Ty> {
+        self.map.get(kind).copied()
+    }
+
+    /// For `&T` / `&mut T`, the pointee and the mutability; otherwise `None`.
+    pub fn pointee(&self, ty: Ty) -> Option<(Ty, bool)> {
+        match self.kind(ty) {
+            TyKind::Ref(mutable, inner) => Some((*inner, *mutable)),
+            _ => None,
+        }
+    }
+
+    /// `ty` with one level of reference removed, if it is a reference.
+    pub fn auto_deref(&self, ty: Ty) -> Ty {
+        self.pointee(ty).map_or(ty, |(inner, _)| inner)
+    }
+
     pub fn kind(&self, ty: Ty) -> &TyKind {
         &self.kinds[ty.0 as usize]
     }
@@ -275,6 +296,8 @@ impl TyCtx {
                 }
             }
             TyKind::Adt(id) => self.adt(*id).name.clone(),
+            TyKind::Ref(false, inner) => format!("&{}", self.display(*inner)),
+            TyKind::Ref(true, inner) => format!("&mut {}", self.display(*inner)),
             TyKind::Never => "!".into(),
             TyKind::Error => "{error}".into(),
         }
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index afa02ba..4856edc 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -51,6 +51,15 @@ pub struct Ident {
 pub enum Item {
     Fn(FnDecl),
     Struct(StructDecl),
+    Impl(ImplDecl),
+}
+
+/// `impl Name { fn ... }`
+#[derive(Debug)]
+pub struct ImplDecl {
+    pub ty: Ident,
+    pub fns: Vec<FnDecl>,
+    pub span: Span,
 }
 
 /// `type Name struct { field: Type ... }`
@@ -70,12 +79,30 @@ pub struct FieldDecl {
 #[derive(Debug)]
 pub struct FnDecl {
     pub name: Ident,
+    /// `self`, `&self` or `&mut self` as the first parameter.
+    pub receiver: Option<Receiver>,
     pub params: Vec<Param>,
     pub ret: Option<TypeExpr>,
     pub body: Block,
     pub span: Span,
 }
 
+#[derive(Clone, Copy, Debug, PartialEq, Eq)]
+pub enum ReceiverKind {
+    /// `self`: the method takes the value.
+    Value,
+    /// `&self`
+    Ref,
+    /// `&mut self`
+    RefMut,
+}
+
+#[derive(Clone, Copy, Debug)]
+pub struct Receiver {
+    pub kind: ReceiverKind,
+    pub span: Span,
+}
+
 #[derive(Debug)]
 pub struct Param {
     pub name: Ident,
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index d6170ac..db51422 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -37,28 +37,44 @@ impl Dumper<'_> {
                 );
                 format!("({})", parts.join(" "))
             }
-            Item::Fn(f) => {
-                let params: Vec<String> = f
-                    .params
-                    .iter()
-                    .map(|p| format!("{}: {}", self.name(p.name.sym), self.ty(&p.ty)))
-                    .collect();
-                let ret = f
-                    .ret
-                    .as_ref()
-                    .map(|t| format!(" -> {}", self.ty(t)))
-                    .unwrap_or_default();
-                format!(
-                    "(fn {} ({}){} {})",
-                    self.name(f.name.sym),
-                    params.join(" "),
-                    ret,
-                    self.block(&f.body)
-                )
+            Item::Impl(imp) => {
+                let mut parts = vec![format!("impl {}", self.name(imp.ty.sym))];
+                parts.extend(imp.fns.iter().map(|f| self.func(f)));
+                format!("({})", parts.join(" "))
             }
+            Item::Fn(f) => self.func(f),
         }
     }
 
+    fn func(&self, f: &FnDecl) -> String {
+        let mut params: Vec<String> = f
+            .receiver
+            .iter()
+            .map(|r| match r.kind {
+                ReceiverKind::Value => "self".to_string(),
+                ReceiverKind::Ref => "&self".to_string(),
+                ReceiverKind::RefMut => "&mut self".to_string(),
+            })
+            .collect();
+        params.extend(
+            f.params
+                .iter()
+                .map(|p| format!("{}: {}", self.name(p.name.sym), self.ty(&p.ty))),
+        );
+        let ret = f
+            .ret
+            .as_ref()
+            .map(|t| format!(" -> {}", self.ty(t)))
+            .unwrap_or_default();
+        format!(
+            "(fn {} ({}){} {})",
+            self.name(f.name.sym),
+            params.join(" "),
+            ret,
+            self.block(&f.body)
+        )
+    }
+
     fn ty(&self, t: &TypeExpr) -> String {
         match &t.kind {
             TypeExprKind::Named(s) => self.name(*s).to_string(),
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index 5a74930..217950e 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -15,12 +15,18 @@ use crate::{Interner, Symbol};
 pub fn parse(file: &SourceFile, interner: &mut Interner, diags: &mut Diagnostics) -> Module {
     let tokens = lex(&file.text, interner, diags);
     let underscore = interner.intern("_");
+    let self_value = interner.intern("self");
+    let self_type = interner.intern("Self");
+    let mut_sym = interner.intern("mut");
     Parser {
         tokens,
         pos: 0,
         module: Module::default(),
         diags,
         underscore,
+        self_value,
+        self_type,
+        mut_sym,
         no_struct_lit: false,
     }
     .parse_module()
@@ -33,6 +39,11 @@ struct Parser<'a> {
     diags: &'a mut Diagnostics,
     /// The symbol for `_`, which is a wildcard pattern rather than a name.
     underscore: Symbol,
+    /// The symbols for `self` and `Self`, which are keywords in the lexer but
+    /// names in the AST.
+    self_value: Symbol,
+    self_type: Symbol,
+    mut_sym: Symbol,
     /// Set while parsing the condition of `if`/`while`, where `x {` starts
     /// the body rather than a struct literal (as in Rust).
     no_struct_lit: bool,
@@ -177,20 +188,12 @@ impl Parser<'_> {
                     Some(item) => self.module.items.push(item),
                     None => self.recover_item(),
                 },
-                TokenKind::Impl => {
-                    let what = self.peek().describe();
-                    let span = self.peek_span();
-                    self.diags.push(
-                        Diagnostic::error(
-                            "E0199",
-                            format!("{what} declarations are not supported yet"),
-                        )
-                        .primary(span, "not supported in this version of ferro"),
-                    );
-                    self.recover_item();
-                }
+                TokenKind::Impl => match self.parse_impl() {
+                    Some(item) => self.module.items.push(item),
+                    None => self.recover_item(),
+                },
                 _ => {
-                    self.error_expected("an item (`fn` or `type`)");
+                    self.error_expected("an item (`fn`, `type` or `impl`)");
                     self.recover_item();
                 }
             }
@@ -253,11 +256,80 @@ impl Parser<'_> {
         Some((fields, end))
     }
 
+    /// `impl Name { fn ... }`
+    fn parse_impl(&mut self) -> Option<Item> {
+        let start = self.expect(TokenKind::Impl)?;
+        let ty = match *self.peek() {
+            TokenKind::SelfType => {
+                self.error_expected("a type name");
+                return None;
+            }
+            _ => self.expect_ident("a type name")?,
+        };
+        self.expect(TokenKind::LBrace)?;
+        let mut fns = vec![];
+        loop {
+            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Semi) {}
+            match self.peek() {
+                TokenKind::RBrace => break,
+                TokenKind::Fn => fns.push(self.parse_fn()?),
+                _ => {
+                    self.error_expected("`fn` or `}` in the `impl` block");
+                    return None;
+                }
+            }
+        }
+        let end = self.expect(TokenKind::RBrace)?;
+        Some(Item::Impl(ImplDecl {
+            ty,
+            fns,
+            span: start.to(end),
+        }))
+    }
+
+    /// `self`, `&self` or `&mut self` at the start of a parameter list.
+    fn parse_receiver(&mut self) -> Option<Receiver> {
+        let start = self.peek_span();
+        let kind = match (self.peek_at(0), self.peek_at(1), self.peek_at(2)) {
+            (TokenKind::SelfValue, _, _) => ReceiverKind::Value,
+            (TokenKind::Amp, TokenKind::SelfValue, _) => ReceiverKind::Ref,
+            (TokenKind::Amp, TokenKind::Ident(_), TokenKind::SelfValue)
+                if self.is_mut(self.peek_at(1)) =>
+            {
+                ReceiverKind::RefMut
+            }
+            _ => return None,
+        };
+        while !self.at(&TokenKind::SelfValue) {
+            self.bump();
+        }
+        let end = self.bump().span;
+        Some(Receiver {
+            kind,
+            span: start.to(end),
+        })
+    }
+
+    /// `mut` is not a keyword (it only appears in `&mut`), so it lexes as
+    /// an identifier.
+    fn is_mut(&self, tok: &TokenKind) -> bool {
+        matches!(tok, TokenKind::Ident(sym) if *sym == self.mut_sym)
+    }
+
     fn parse_fn(&mut self) -> Option<FnDecl> {
         let start = self.expect(TokenKind::Fn)?;
         let name = self.expect_ident("a function name")?;
         self.expect(TokenKind::LParen)?;
+        self.skip_newlines();
+        let receiver = self.parse_receiver();
         let mut params = vec![];
+        if receiver.is_some() {
+            self.skip_newlines();
+            if !self.eat(&TokenKind::Comma) && !self.at(&TokenKind::RParen) {
+                self.error_expected("`,` or `)` after the receiver");
+                return None;
+            }
+        }
         loop {
             self.skip_newlines();
             if self.at(&TokenKind::RParen) {
@@ -283,6 +355,7 @@ impl Parser<'_> {
         let span = start.to(body.span);
         Some(FnDecl {
             name,
+            receiver,
             params,
             ret,
             body,
@@ -292,6 +365,13 @@ impl Parser<'_> {
 
     fn parse_type(&mut self) -> Option<TypeExpr> {
         match *self.peek() {
+            TokenKind::SelfType => {
+                let span = self.bump().span;
+                Some(TypeExpr {
+                    kind: TypeExprKind::Named(self.self_type),
+                    span,
+                })
+            }
             TokenKind::Ident(sym) => {
                 let span = self.bump().span;
                 Some(TypeExpr {
@@ -593,6 +673,11 @@ impl Parser<'_> {
                 return self.parse_struct_lit();
             }
             TokenKind::Ident(sym) => ExprKind::Name(sym),
+            TokenKind::SelfValue => ExprKind::Name(self.self_value),
+            TokenKind::SelfType if !self.no_struct_lit && self.peek_at(1) == &TokenKind::LBrace => {
+                return self.parse_struct_lit();
+            }
+            TokenKind::SelfType => ExprKind::Name(self.self_type),
             TokenKind::LParen => return self.parse_paren(),
             TokenKind::LBrace => {
                 let block = self.parse_block()?;
@@ -678,7 +763,15 @@ impl Parser<'_> {
 
     /// `Name { field: value, shorthand, ... }`
     fn parse_struct_lit(&mut self) -> Option<ExprId> {
-        let name = self.expect_ident("a struct name")?;
+        let name = if self.at(&TokenKind::SelfType) {
+            let span = self.bump().span;
+            Ident {
+                sym: self.self_type,
+                span,
+            }
+        } else {
+            self.expect_ident("a struct name")?
+        };
         self.expect(TokenKind::LBrace)?;
         let mut fields = vec![];
         let end = self.with_struct_lits(true, |p| {
@@ -892,6 +985,22 @@ mod tests {
         );
     }
 
+    #[test]
+    fn impls_and_methods() {
+        assert_eq!(
+            ok(
+                "impl P {\n  fn new(x: int) -> Self { Self { x } }\n  fn get(&self) -> int { self.x }\n  fn set(&mut self, x: int) { self.x = x }\n  fn take(self) {}\n}"
+            ),
+            "(impl P \
+(fn new (x: int) -> Self (block => (struct-lit Self (x x)))) \
+(fn get (&self) -> int (block => (. self x))) \
+(fn set (&mut self x: int) (block => (= (. self x) x))) \
+(fn take (self) (block)))"
+        );
+        assert_eq!(body("Self.new(1)"), "(block => (method Self new 1))");
+        assert_eq!(parse_str("impl P { 1 }").1, vec!["E0101"]);
+    }
+
     #[test]
     fn errors_recover() {
         // A bad statement is reported and parsing continues with the next one.
@@ -899,7 +1008,7 @@ mod tests {
         assert_eq!(codes, vec!["E0101", "E0102"]);
         assert!(dump.ends_with("(fn g () (block => 2))"), "{dump}");
         // Unsupported items are skipped.
-        let (dump, codes) = parse_str("impl P {}\nfn main() {}");
+        let (dump, codes) = parse_str("type E enum {}\nfn main() {}");
         assert_eq!(codes, vec!["E0199"]);
         assert_eq!(dump, "(fn main () (block))");
         // A bad item doesn't swallow the next `type` or `fn`.
```

Modify `crates/ferro_syntax/src/symbol.rs`:

```diff
diff --git a/crates/ferro_syntax/src/symbol.rs b/crates/ferro_syntax/src/symbol.rs
index 7d8f4f2..4c20086 100644
--- a/crates/ferro_syntax/src/symbol.rs
+++ b/crates/ferro_syntax/src/symbol.rs
@@ -25,6 +25,11 @@ impl Interner {
         sym
     }
 
+    /// The symbol for `s` if it has been interned.
+    pub fn find(&self, s: &str) -> Option<Symbol> {
+        self.map.get(s).copied()
+    }
+
     pub fn get(&self, sym: Symbol) -> &str {
         &self.strings[sym.0 as usize]
     }
@@ -42,5 +47,7 @@ mod tests {
         assert_eq!(i.intern("foo"), a);
         assert_ne!(a, b);
         assert_eq!(i.get(b), "bar");
+        assert_eq!(i.find("foo"), Some(a));
+        assert_eq!(i.find("baz"), None);
     }
 }
```

Modify `crates/ferro_tests/tests/harness.rs`:

```diff
diff --git a/crates/ferro_tests/tests/harness.rs b/crates/ferro_tests/tests/harness.rs
index 043fede..fbf0b98 100644
--- a/crates/ferro_tests/tests/harness.rs
+++ b/crates/ferro_tests/tests/harness.rs
@@ -159,7 +159,14 @@ fn run_all(sanitize: bool, cc: Option<String>) {
                 loop {
                     let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                     let Some(path) = files.get(i) else { break };
-                    if let Err(e) = run_one(path, &out_dir, sanitize, &cc) {
+                    // An internal compiler error panics; report it as this
+                    // file's failure instead of stopping every worker.
+                    let result =
+                        std::panic::catch_unwind(|| run_one(path, &out_dir, sanitize, &cc))
+                            .unwrap_or_else(|_| {
+                                Err(format!("{}: the compiler panicked", path.display()))
+                            });
+                    if let Err(e) = result {
                         failures.lock().unwrap().push(e);
                     }
                 }
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `methods.fe`, `method_errors.fe`, and the FIR pretty-printer test for automatic receiver references.

- [ ] **Step 5: Update the language documentation**

Extend chapter 7 with methods, and update the lexical chapter (`self`, `Self`), errors and README.

Modify `docs/language/01-lexical-structure.md`:

````diff
diff --git a/docs/language/01-lexical-structure.md b/docs/language/01-lexical-structure.md
index 185f86c..f49a395 100644
--- a/docs/language/01-lexical-structure.md
+++ b/docs/language/01-lexical-structure.md
@@ -70,7 +70,7 @@ fn let var type struct enum impl match if else for in while loop
 break continue return true false self Self
 ```
 
-`enum`, `impl`, `match`, `for`, `in`, `self` and `Self` are reserved now and will be used by planned features.
+`enum`, `match`, `for` and `in` are reserved now and will be used by planned features. `mut` is not a keyword: it only appears in `&mut self`.
 
 ## Operators and punctuation
 
````

Modify `docs/language/07-structs-and-methods.md`:

````diff
diff --git a/docs/language/07-structs-and-methods.md b/docs/language/07-structs-and-methods.md
index bec683c..bbfbe27 100644
--- a/docs/language/07-structs-and-methods.md
+++ b/docs/language/07-structs-and-methods.md
@@ -81,4 +81,63 @@ println("{:?}", Empty {})               // Empty
 
 ## Methods
 
-*Planned* (next): `impl` blocks with methods and associated functions.
+An `impl` block attaches functions to a type:
+
+```ferro
+type Counter struct {
+    n: int
+    step: int
+}
+
+impl Counter {
+    fn new(step: int) -> Self {        // associated function: no `self`
+        Self { n: 0, step }
+    }
+
+    fn get(&self) -> int {             // reads the counter
+        self.n
+    }
+
+    fn bump(&mut self) {               // modifies the counter
+        self.n += self.step
+    }
+
+    fn into_parts(self) -> (int, int) { // takes the whole value
+        (self.n, self.step)
+    }
+}
+```
+
+Inside an `impl` block, `Self` is another name for the type, both as a type (`-> Self`) and in struct literals (`Self { ... }`).
+
+### Calling methods
+
+A function whose first parameter is `self`, `&self` or `&mut self` is a **method**, called on a value with `.`. A function without one is an **associated function**, called on the type:
+
+```ferro
+var c = Counter.new(5)     // associated function
+c.bump()                   // method
+println("{}", c.get())     // 5
+```
+
+The first parameter decides what the method receives:
+
+| Receiver | The method gets | Can modify the value? |
+|---|---|---|
+| `&self` | a reference to the value | no |
+| `&mut self` | a mutable reference to the value | yes, and the caller sees the change |
+| `self` | its own copy of the value | only its copy |
+
+You never write `&` at the call site: `c.bump()` borrows `c` automatically. Calling a `&mut self` method needs a value you're allowed to modify, so `c` must be a `var` (E0302 otherwise). Inside a method, `self.field` reads and writes go through the reference; assigning a field through `&self` is E0208, and calling a `&mut self` method from a `&self` method is E0302.
+
+A method can be called on any expression of the right type, including a temporary: `Counter.new(2).get()`, or `Rect { w: 2.0, h: 0.25 }.area()`.
+
+Calling a method on the type (`Counter.get()`) or an associated function on a value (`c.new(1)`) is E0232. Unknown methods are E0225.
+
+### Rules
+
+- `impl` works for structs declared in the same file. A type may have several `impl` blocks; all names across them must be different (E0212). Two different types may each have a method with the same name.
+- Methods can't be defined for built-in types such as `int` (E0230).
+- A `self` parameter outside an `impl` block is E0231.
+- Methods and associated functions aren't free functions: inside `impl Counter`, call `Counter.new(...)` or `Self.new(...)`, not `new(...)`.
+- `{:?}` and field access work through `self` the same as on a value: `println("{:?}", self)` prints the struct.
````

Modify `docs/language/11-errors.md`:

```diff
diff --git a/docs/language/11-errors.md b/docs/language/11-errors.md
index ac009c8..d19d5ed 100644
--- a/docs/language/11-errors.md
+++ b/docs/language/11-errors.md
@@ -29,7 +29,7 @@ The compiler reports as many independent errors as it can in one run.
 |---|---|
 | E0101 | Expected one thing and found another. Common cases: two expressions on one line (`a b`), or a `let` without a name |
 | E0102 | Expected an expression, e.g. after a trailing `+` |
-| E0199 | A declaration that isn't supported yet (`enum`, `impl`) |
+| E0199 | A declaration that isn't supported yet (`enum`) |
 
 ## Names and types (E02xx)
 
@@ -57,10 +57,19 @@ The compiler reports as many independent errors as it can in one run.
 | E0221 | A struct literal that leaves out some fields |
 | E0223 | A struct literal that gives the same field twice |
 | E0224 | A field that doesn't exist, in a field access or a struct literal |
-| E0225 | Calling a method that doesn't exist |
+| E0225 | Calling a method or associated function that doesn't exist |
 | E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
 | E0228 | A struct that declares the same field twice |
 | E0229 | A struct that contains itself, so its size would be infinite |
+| E0230 | An `impl` block for a built-in type such as `int` |
+| E0231 | A `self` parameter in a function outside an `impl` block |
+| E0232 | A method called on the type (`Counter.get()`), or an associated function called on a value (`c.new()`) |
 | E0299 | A feature that isn't supported yet (e.g. string values) |
 
-Ownership errors (E03xx) and pattern errors (E04xx) arrive with Plans 3 and 2.
+## Ownership (E03xx)
+
+| Code | Meaning |
+|---|---|
+| E0302 | Calling a `&mut self` method on something you may not modify: a `let` variable, or `self` inside a `&self` method |
+
+The other ownership errors arrive with Plan 3. Pattern errors (E04xx) arrive with `match`.
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 212b629..0fbc060 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -35,7 +35,7 @@ $ ferro run fib.fe
 4. [Functions and control flow](04-functions-and-control-flow.md): `fn`, `if`, `while`, `loop`, `break`, `continue`, `return`
 5. [Printing, panics and overflow](05-printing-panics-and-overflow.md): `print`, `println`, format strings, `panic`, runtime checks
 6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
-7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields
+7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 10. [The `ferro` tool](10-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 11. [Error reference](11-errors.md): every compiler error code and what it means
 
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: impl blocks, methods, associated functions, receivers, Self"
```

---

### Task 6: Enums: declarations, variant construction, `{:?}`

Adds `type Name enum { A, B(field: Type, ...) ... }` (spec §2.3).

- **Types:** `AdtDef.kind` is now `AdtKind::Struct(fields)` or `AdtKind::Enum(variants)`; `fields()` and `variants()` return an empty slice for the other kind. Recursive enums are E0229, duplicate variants E0233, duplicate fields within a variant E0228.
- **Construction:** `Shape.Circle(1.0)` and `Shape.Empty` are parsed as a method call and a field access on a type name. When the expected type is an enum, the enum name can be left out: `let s: Shape = Circle(1.0)` and `fn f() -> Color { Red }`. Locals and functions shadow variant names. An unknown variant is E0234. A variant used in the wrong form (`Shape.Circle` without arguments, `Shape.Empty()`, or `Shape { .. }`) is E0235. An unqualified variant without an expected type is E0201 with a hint naming `Enum.Variant`. An associated function can't share a variant's name (E0212).
- **Tables:** `Tables.variant` maps each constructing expression (`Call`, `MethodCall`, `Field` or `Name`) to `(enum type, variant index)`.
- **FIR and C:** `Rvalue::Variant(Ty, u32, Vec<Operand>)`. An enum is a C struct with `uint32_t tag` and a union holding one struct per variant that has fields (`u.v1.f_w`). The union is omitted when no variant has fields. `{:?}` prints `Circle(1.5)` and `Empty`.

**Files:**
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_codegen_c/src/types.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Create: `docs/language/08-enums.md`
- Modify: `docs/language/11-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/enum_errors.fe`
- Test: `tests/run/enums.fe`

**Interfaces:**
- Consumes: Task 4's ADT machinery and Task 5's `type_name_expr` / `assoc_call`.
- Produces:
  - `AdtDef { name, span, kind: AdtKind }`, `AdtKind::{Struct(Vec<FieldDef>), Enum(Vec<VariantDef>)}`, `VariantDef { name: String, sym: Symbol, span: Span, fields: Vec<FieldDef> }`; `AdtDef::{is_enum(), fields() -> &[FieldDef], variants() -> &[VariantDef], field_index(Symbol), variant_index(Symbol) -> Option<usize>, all_field_tys() -> Vec<Ty>}`.
  - AST: `Item::Enum(EnumDecl { name, variants: Vec<VariantDecl { name, fields: Vec<FieldDecl> }>, span })`.
  - `Tables.variant: HashMap<ExprId, (Ty, u32)>`.
  - FIR: `Rvalue::Variant(Ty, u32, Vec<Operand>)`, `fir::variant_field_tys(&TyCtx, Ty, u32) -> Option<Vec<Ty>>`; `field_tys` returns `None` for enums. `ferro_fir` re-exports `AdtDef`.
  - Codegen: `types::variant_field_name(&FirModule, Ty, variant, field) -> String` (`"u.v1.f_w"`), used by Task 7.
  - Error codes: E0233, E0234, E0235; E0199 is no longer emitted.

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below. The parser's `errors_recover` unit test, which used `type E enum {}` to expect E0199, changes in Step 3 to use `type E union {}` and expect E0101.

Create `tests/fail/enum_errors.fe`:

```ferro
type Shape enum {
    Circle(r: f64)
    Rect(w: f64, w: f64) // error: E0228 @ 3
    Empty
    Circle // error: E0233 @ 5
}

type List enum { // error: E0229 @ 8
    Nil
    Cons(head: int, tail: List)
}

impl Shape {
    fn Empty() -> int { 0 } // error: E0212 @ 14
}

fn main() {
    let _ = Shape.Triangle(1.0) // error: E0234 @ 18
    let _ = Shape.Circle // error: E0235 @ 19
    let _ = Shape.Empty() // error: E0235 @ 20
    let _ = Shape.Circle(1.0, 2.0) // error: E0203 @ 21
    let _ = Shape.Circle(true) // error: E0202 @ 22
    let _ = Shape { r: 1.0 } // error: E0235 @ 23
    let _ = Circle(1.0) // error: E0201 @ 24
    let s = Shape.Empty
    let _ = s.r // error: E0224 @ 26
    println("{}", s) // error: E0218 @ 27
}
```

Create `tests/run/enums.fe`:

```ferro
type Shape enum {
    Circle(r: f64)
    Rect(w: f64, h: f64)
    Empty
}

type Color enum { Red, Green, Blue }

type Point struct {
    x: int
    y: int
}

// Variants can hold structs, tuples and other enums.
type Event enum {
    Click(at: Point, button: u8)
    Key(code: char, mods: (bool, bool))
    Paint(color: Color)
    Quit
}

impl Shape {
    fn square(side: f64) -> Shape {
        Shape.Rect(side, side)
    }

    fn show(&self) {
        println("shape: {:?}", self)
    }
}

// With a known expected type, variants can be written unqualified.
fn pick(n: int) -> Color {
    if n == 0 {
        Red
    } else if n == 1 {
        Color.Green
    } else {
        Blue
    }
}

fn main() {
    let a = Shape.Circle(1.5)
    let b: Shape = Rect(2.0, 3.0)
    let c = Shape.Empty
    println("{:?} {:?} {:?}", a, b, c)
    Shape.square(4.0).show()
    println("{:?}", (pick(0), pick(1), pick(2)))
    var s = Shape.Empty
    s = Circle(0.5)
    println("{:?}", s)
    let events = (
        Event.Click(Point { x: 1, y: 2 }, 0),
        Event.Key('q', (true, false)),
        Event.Paint(Color.Blue),
        Event.Quit,
    )
    println("{:?}", events)
}

// expect:
// Circle(1.5) Rect(2.0, 3.0) Empty
// shape: Rect(4.0, 4.0)
// (Red, Green, Blue)
// Circle(0.5)
// (Click(Point { x: 1, y: 2 }, 0), Key('q', (true, false)), Paint(Blue), Quit)
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: the new `tests/run` / `tests/fail` programs fail (`failed to compile`, or an `expected [...] got [...]` mismatch); existing tests still pass.

- [ ] **Step 3: Implement**

Apply the changes below.

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 3280a7f..2c56946 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -190,6 +190,17 @@ impl FnGen<'_> {
                 let ops: Vec<String> = ops.iter().map(|o| self.operand(o)).collect();
                 format!("(({}){{ {} }})", c_type(self.m, *ty), ops.join(", "))
             }
+            Rvalue::Variant(ty, v, ops) => {
+                let c_ty = c_type(self.m, *ty);
+                if ops.is_empty() {
+                    return format!("(({c_ty}){{ .tag = {v} }})");
+                }
+                let ops: Vec<String> = ops.iter().map(|o| self.operand(o)).collect();
+                format!(
+                    "(({c_ty}){{ .tag = {v}, .u.v{v} = {{ {} }} }})",
+                    ops.join(", ")
+                )
+            }
             Rvalue::Unary(UnOp::Neg, a) => match self.int_suffix(self.ty(a)) {
                 Some(sfx) => format!("ferro_neg_{sfx}({}, {})", self.operand(a), self.loc(span)),
                 None => format!("(-{})", self.operand(a)),
```

Modify `crates/ferro_codegen_c/src/types.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/types.rs b/crates/ferro_codegen_c/src/types.rs
index c5e9421..9b2869d 100644
--- a/crates/ferro_codegen_c/src/types.rs
+++ b/crates/ferro_codegen_c/src/types.rs
@@ -38,15 +38,36 @@ pub(crate) fn int_c_type(it: IntTy) -> &'static str {
 /// keep their names (prefixed, so a field called `int` is valid C).
 pub(crate) fn field_name(m: &FirModule, ty: Ty, i: u32) -> String {
     match m.tcx.kind(ty) {
-        TyKind::Adt(id) => format!("f_{}", m.tcx.adt(*id).fields[i as usize].name),
+        TyKind::Adt(id) => format!("f_{}", m.tcx.adt(*id).fields()[i as usize].name),
         _ => format!("f{i}"),
     }
 }
 
+/// The C member path of field `i` of variant `v` of the enum `ty`,
+/// relative to the enum value: `u.v1.f_w`.
+#[allow(dead_code)] // used by `match` lowering
+pub(crate) fn variant_field_name(m: &FirModule, ty: Ty, v: u32, i: u32) -> String {
+    let TyKind::Adt(id) = m.tcx.kind(ty) else {
+        unreachable!("variant field of a non-enum");
+    };
+    let variant = &m.tcx.adt(*id).variants()[v as usize];
+    format!("u.v{v}.f_{}", variant.fields[i as usize].name)
+}
+
+fn enum_def(m: &FirModule, ty: Ty) -> Option<&AdtDef> {
+    match m.tcx.kind(ty) {
+        TyKind::Adt(id) if m.tcx.adt(*id).is_enum() => Some(m.tcx.adt(*id)),
+        _ => None,
+    }
+}
+
 /// The compound types (those needing a C definition) that `ty` contains
 /// directly, i.e. that must be defined before it.
 fn components(m: &FirModule, ty: Ty) -> Vec<Ty> {
-    field_tys(&m.tcx, ty).unwrap_or_default()
+    match m.tcx.kind(ty) {
+        TyKind::Adt(id) => m.tcx.adt(*id).all_field_tys(),
+        _ => field_tys(&m.tcx, ty).unwrap_or_default(),
+    }
 }
 
 fn is_compound(m: &FirModule, ty: Ty) -> bool {
@@ -84,6 +105,11 @@ pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
     for &ty in &order {
         let name = c_type(m, ty);
         let _ = writeln!(out, "typedef struct {name} {{");
+        if let Some(def) = enum_def(m, ty) {
+            emit_enum_body(m, def, out);
+            let _ = writeln!(out, "}} {name};");
+            continue;
+        }
         let fields = components(m, ty);
         if fields.is_empty() {
             // C doesn't allow empty structs.
@@ -110,6 +136,27 @@ pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
     }
 }
 
+/// The members of an enum's C struct: a tag, then a union with one struct
+/// per variant that has fields (C doesn't allow empty structs).
+fn emit_enum_body(m: &FirModule, def: &AdtDef, out: &mut String) {
+    let _ = writeln!(out, "    uint32_t tag;");
+    if def.variants().iter().all(|v| v.fields.is_empty()) {
+        return;
+    }
+    let _ = writeln!(out, "    union {{");
+    for (vi, v) in def.variants().iter().enumerate() {
+        if v.fields.is_empty() {
+            continue;
+        }
+        let _ = write!(out, "        struct {{");
+        for f in &v.fields {
+            let _ = write!(out, " {} f_{};", c_type(m, f.ty), f.name);
+        }
+        let _ = writeln!(out, " }} v{vi};");
+    }
+    let _ = writeln!(out, "    }} u;");
+}
+
 fn write_lit(stream: &str, s: &str) -> String {
     format!(
         "ferro_write_str({stream}, {}, {});",
@@ -138,14 +185,35 @@ fn emit_debug_fn(m: &FirModule, ty: Ty, out: &mut String) {
             }
             body.push(write_lit("f", if elems.len() == 1 { ",)" } else { ")" }));
         }
+        TyKind::Adt(id) if m.tcx.adt(*id).is_enum() => {
+            // `Circle(1.0)` or `Empty`, like the expression that built it.
+            body.push("switch (v.tag) {".to_string());
+            for (vi, v) in m.tcx.adt(*id).variants().iter().enumerate() {
+                body.push(format!("case {vi}:"));
+                body.push(format!("    {}", write_lit("f", &v.name)));
+                if !v.fields.is_empty() {
+                    body.push(format!("    {}", write_lit("f", "(")));
+                    for (i, fd) in v.fields.iter().enumerate() {
+                        if i > 0 {
+                            body.push(format!("    {}", write_lit("f", ", ")));
+                        }
+                        let field = format!("v.u.v{vi}.f_{}", fd.name);
+                        body.push(format!("    {}", write_value(m, "f", &field, fd.ty, true)));
+                    }
+                    body.push(format!("    {}", write_lit("f", ")")));
+                }
+                body.push("    break;".to_string());
+            }
+            body.push("}".to_string());
+        }
         TyKind::Adt(id) => {
             // Like Rust's derived Debug: `Point { x: 1, y: 2 }`, `Empty`.
             let def = m.tcx.adt(*id);
-            if def.fields.is_empty() {
+            if def.fields().is_empty() {
                 body.push(write_lit("f", &def.name));
             } else {
                 body.push(write_lit("f", &format!("{} {{ ", def.name)));
-                for (i, fd) in def.fields.iter().enumerate() {
+                for (i, fd) in def.fields().iter().enumerate() {
                     let sep = if i > 0 { ", " } else { "" };
                     body.push(write_lit("f", &format!("{sep}{}: ", fd.name)));
                     let field = format!("v.{}", field_name(m, ty, i as u32));
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index 0f1cb44..a1d8404 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -1,5 +1,5 @@
 use ferro_diag::Span;
-pub use ferro_sema::{FloatTy, FmtPiece, IntTy, Ty, TyCtx, TyKind};
+pub use ferro_sema::{AdtDef, FloatTy, FmtPiece, IntTy, Ty, TyCtx, TyKind};
 pub use ferro_syntax::ast::{BinOp, UnOp};
 
 /// A local slot. `Local(0)` is the return value; `Local(1..=param_count)`
@@ -85,6 +85,9 @@ pub enum Rvalue {
     /// Builds a value of type `ty` (a tuple or struct) from its fields, in
     /// declaration order.
     Aggregate(Ty, Vec<Operand>),
+    /// Builds variant `variant` of the enum `ty` from the variant's fields,
+    /// in declaration order.
+    Variant(Ty, u32, Vec<Operand>),
     /// `&place` (`false`) or `&mut place` (`true`).
     Ref(bool, Place),
 }
@@ -187,7 +190,7 @@ impl FirFn {
 pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
     match (tcx.kind(ty), p) {
         (TyKind::Tuple(elems), Proj::Field(i)) => elems.get(i as usize).copied(),
-        (TyKind::Adt(id), Proj::Field(i)) => tcx.adt(*id).fields.get(i as usize).map(|f| f.ty),
+        (TyKind::Adt(id), Proj::Field(i)) => tcx.adt(*id).fields().get(i as usize).map(|f| f.ty),
         (TyKind::Ref(_, inner), Proj::Deref) => Some(*inner),
         _ => None,
     }
@@ -197,11 +200,22 @@ pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
 pub fn field_tys(tcx: &TyCtx, ty: Ty) -> Option<Vec<Ty>> {
     match tcx.kind(ty) {
         TyKind::Tuple(elems) => Some(elems.clone()),
-        TyKind::Adt(id) => Some(tcx.adt(*id).fields.iter().map(|f| f.ty).collect()),
+        TyKind::Adt(id) if !tcx.adt(*id).is_enum() => {
+            Some(tcx.adt(*id).fields().iter().map(|f| f.ty).collect())
+        }
         _ => None,
     }
 }
 
+/// The field types of variant `variant` of the enum `ty`, if it has one.
+pub fn variant_field_tys(tcx: &TyCtx, ty: Ty, variant: u32) -> Option<Vec<Ty>> {
+    let TyKind::Adt(id) = tcx.kind(ty) else {
+        return None;
+    };
+    let v = tcx.adt(*id).variants().get(variant as usize)?;
+    Some(v.fields.iter().map(|f| f.ty).collect())
+}
+
 #[derive(Clone, Debug)]
 pub struct FirModule {
     /// Indexed by `FnId`.
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index 816a24a..6ca4263 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -221,6 +221,9 @@ impl<'a> FnLowerer<'a> {
 
     /// True for expressions that name a memory location: `x`, `x.0`.
     fn is_place_expr(&self, e: ExprId) -> bool {
+        if self.t.variant.contains_key(&e) {
+            return false;
+        }
         match &self.m.expr(e).kind {
             ExprKind::Name(_) => true,
             ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => {
@@ -233,6 +236,9 @@ impl<'a> FnLowerer<'a> {
     /// The place `e` denotes. Expressions that aren't places (`f().0`) are
     /// first evaluated into a temporary.
     fn place_of(&mut self, e: ExprId) -> Place {
+        if self.t.variant.contains_key(&e) {
+            return self.temp_of(e);
+        }
         match &self.m.expr(e).kind {
             ExprKind::Name(_) => match self.t.res.get(&e) {
                 Some(Res::Local(id)) => Place::local(self.local_map[id]),
@@ -324,6 +330,14 @@ impl<'a> FnLowerer<'a> {
 
     fn lower_into(&mut self, dest: &Place, e: ExprId) {
         let span = self.m.expr(e).span;
+        if let Some(&(ty, variant)) = self.t.variant.get(&e) {
+            let ops = match &self.m.expr(e).kind {
+                ExprKind::Call(_, args) | ExprKind::MethodCall(_, _, args) => self.operands(args),
+                _ => vec![],
+            };
+            self.assign(dest, Rvalue::Variant(ty, variant, ops), span);
+            return;
+        }
         match &self.m.expr(e).kind {
             ExprKind::Int(_)
             | ExprKind::Float(_)
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index 45392c1..6b6d6c2 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -40,6 +40,18 @@ fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
             let ops: Vec<String> = ops.iter().map(operand).collect();
             format!("{} {{ {} }}", m.tcx.display(*ty), ops.join(", "))
         }
+        Rvalue::Variant(ty, v, ops) => {
+            let TyKind::Adt(id) = m.tcx.kind(*ty) else {
+                return format!("<variant {v} of non-enum>");
+            };
+            let def = m.tcx.adt(*id);
+            let name = format!("{}.{}", def.name, def.variants()[*v as usize].name);
+            if ops.is_empty() {
+                return name;
+            }
+            let ops: Vec<String> = ops.iter().map(operand).collect();
+            format!("{name}({})", ops.join(", "))
+        }
         Rvalue::Use(op) => operand(op),
         Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
         Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index 1d836bc..9c2bbad 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -137,6 +137,26 @@ impl Validator<'_> {
                 }
                 Ok(*ty)
             }
+            Rvalue::Variant(ty, v, ops) => {
+                let Some(fields) = variant_field_tys(&self.m.tcx, *ty, *v) else {
+                    return Err(format!("`{}` has no variant {v}", self.ty_name(*ty)));
+                };
+                if fields.len() != ops.len() {
+                    return Err(format!(
+                        "variant {v} of `{}` built from {} operand(s)",
+                        self.ty_name(*ty),
+                        ops.len()
+                    ));
+                }
+                for (i, (op, field_ty)) in ops.iter().zip(fields).enumerate() {
+                    self.expect_ty(
+                        &format!("variant field {i}"),
+                        self.operand_ty(op)?,
+                        field_ty,
+                    )?;
+                }
+                Ok(*ty)
+            }
             Rvalue::Binary(op, a, b) => {
                 let (ta, tb) = (self.operand_ty(a)?, self.operand_ty(b)?);
                 if matches!(op, BinOp::Shl | BinOp::Shr) {
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 2b22dd7..ae639ac 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -8,7 +8,8 @@ use ferro_syntax::ast::*;
 use ferro_syntax::{Interner, Symbol};
 
 use crate::{
-    AdtDef, AdtId, FieldDef, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables, Ty, TyKind,
+    AdtDef, AdtId, AdtKind, FieldDef, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables,
+    Ty, TyKind, VariantDef,
 };
 
 pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
@@ -146,13 +147,17 @@ impl Checker<'_> {
         id
     }
 
-    /// Registers every struct, then resolves field types (so fields can
-    /// refer to types declared later), then rejects infinitely sized types.
+    /// Registers every struct and enum, then resolves field types (so
+    /// fields can refer to types declared later), then rejects infinitely
+    /// sized types.
     fn collect_types(&mut self) {
         let mut decls = vec![];
         for item in &self.m.items {
-            let Item::Struct(st) = item else { continue };
-            let name = st.name;
+            let (name, kind) = match item {
+                Item::Struct(st) => (st.name, AdtKind::Struct(vec![])),
+                Item::Enum(en) => (en.name, AdtKind::Enum(vec![])),
+                Item::Fn(_) | Item::Impl(_) => continue,
+            };
             if let Some(&prev) = self.type_by_name.get(&name.sym) {
                 let prev_span = self.t.tcx.adt_of(prev).unwrap().1.span;
                 let msg = format!(
@@ -169,15 +174,19 @@ impl Checker<'_> {
             let ty = self.t.tcx.add_adt(AdtDef {
                 name: self.name(name.sym).to_string(),
                 span: name.span,
-                fields: vec![],
+                kind,
             });
             self.type_by_name.insert(name.sym, ty);
-            decls.push((ty, st));
+            decls.push((ty, item));
         }
-        for (ty, st) in &decls {
-            let fields = self.resolve_fields(&st.fields);
+        for (ty, item) in &decls {
+            let kind = match item {
+                Item::Struct(st) => AdtKind::Struct(self.resolve_fields(&st.fields)),
+                Item::Enum(en) => AdtKind::Enum(self.resolve_variants(&en.variants)),
+                Item::Fn(_) | Item::Impl(_) => unreachable!(),
+            };
             let (id, _) = self.t.tcx.adt_of(*ty).unwrap();
-            self.t.tcx.adts[id.0 as usize].fields = fields;
+            self.t.tcx.adts[id.0 as usize].kind = kind;
         }
         for (ty, _) in &decls {
             let (id, def) = self.t.tcx.adt_of(*ty).unwrap();
@@ -193,6 +202,34 @@ impl Checker<'_> {
         }
     }
 
+    /// Resolves variant declarations, reporting duplicate variant names
+    /// (E0233) and duplicate fields within a variant (E0228).
+    fn resolve_variants(&mut self, decls: &[VariantDecl]) -> Vec<VariantDef> {
+        let mut variants: Vec<VariantDef> = vec![];
+        for (j, v) in decls.iter().enumerate() {
+            if let Some(first) = decls[..j].iter().find(|w| w.name.sym == v.name.sym) {
+                let msg = format!(
+                    "variant `{}` is declared more than once",
+                    self.name(v.name.sym)
+                );
+                self.err(
+                    Diagnostic::error("E0233", msg)
+                        .primary(v.name.span, "declared again here")
+                        .secondary(first.name.span, "first declared here"),
+                );
+                continue;
+            }
+            let fields = self.resolve_fields(&v.fields);
+            variants.push(VariantDef {
+                name: self.name(v.name.sym).to_string(),
+                sym: v.name.sym,
+                span: v.name.span,
+                fields,
+            });
+        }
+        variants
+    }
+
     /// Resolves field declarations, reporting duplicate names (E0228).
     fn resolve_fields(&mut self, decls: &[FieldDecl]) -> Vec<FieldDef> {
         let mut fields: Vec<FieldDef> = vec![];
@@ -229,7 +266,7 @@ impl Checker<'_> {
                     return false;
                 }
                 visiting.push(*id);
-                self.t.tcx.adt(*id).fields.iter().map(|f| f.ty).collect()
+                self.t.tcx.adt(*id).all_field_tys()
             }
             _ => return false,
         };
@@ -256,7 +293,7 @@ impl Checker<'_> {
                     self.register_free_fn(f, id);
                 }
                 Item::Impl(imp) => self.collect_impl(i, imp),
-                Item::Struct(_) => {}
+                Item::Struct(_) | Item::Enum(_) => {}
             }
         }
     }
@@ -284,7 +321,21 @@ impl Checker<'_> {
             if owner == Ty::ERROR {
                 continue;
             }
-            if let Some(&prev) = self.methods.get(&(owner, f.name.sym)) {
+            if let Some((_, def)) = self.t.tcx.adt_of(owner)
+                && let Some(vi) = def.variant_index(f.name.sym)
+            {
+                let prev_span = def.variants()[vi].span;
+                let msg = format!(
+                    "`{}` is defined multiple times for `{}`",
+                    self.name(f.name.sym),
+                    self.ty_name(owner)
+                );
+                self.err(
+                    Diagnostic::error("E0212", msg)
+                        .primary(f.name.span, "redefined here")
+                        .secondary(prev_span, "the variant is defined here"),
+                );
+            } else if let Some(&prev) = self.methods.get(&(owner, f.name.sym)) {
                 let prev_span = self.t.fns[prev.0 as usize].span;
                 let msg = format!(
                     "`{}` is defined multiple times for `{}`",
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index e81fa99..26f1b3b 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -63,11 +63,11 @@ impl Checker<'_> {
             ExprKind::Str(_) => self.unsupported(e, "string values outside of `println`"),
             ExprKind::Bool(_) => Ty::BOOL,
             ExprKind::Unit => Ty::UNIT,
-            ExprKind::Name(sym) => self.name_expr(e, *sym),
+            ExprKind::Name(sym) => self.name_expr(e, *sym, expected),
             ExprKind::Unary(op, a) => self.unary(e, *op, *a, expected),
             ExprKind::Binary(op, a, b) => self.binary(e, *op, *a, *b, expected),
             ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
-            ExprKind::Call(callee, args) => self.call(e, *callee, args),
+            ExprKind::Call(callee, args) => self.call(e, *callee, args, expected),
             ExprKind::MethodCall(recv, name, args) => self.method_call(e, *recv, *name, args),
             ExprKind::Tuple(elems) => {
                 let hints: Vec<Option<Ty>> = match expected.and_then(|t| self.t.tcx.tuple_elems(t))
@@ -101,6 +101,12 @@ impl Checker<'_> {
                 Ty::ERROR
             }
             ExprKind::Field(base, name) => {
+                if let Some(owner) = self.type_name_expr(*base)
+                    && self.is_enum(owner)
+                {
+                    self.t.expr_ty[base.0 as usize] = Ty::UNIT;
+                    return self.qualified_variant(e, owner, *name, None);
+                }
                 let base_ty = self.expr(*base);
                 let base_ty = self.t.tcx.auto_deref(base_ty);
                 if base_ty == Ty::ERROR {
@@ -109,7 +115,7 @@ impl Checker<'_> {
                 if let Some((_, def)) = self.t.tcx.adt_of(base_ty)
                     && let Some(i) = def.field_index(name.sym)
                 {
-                    return def.fields[i].ty;
+                    return def.fields()[i].ty;
                 }
                 let msg = format!(
                     "no field `{}` on type `{}`",
@@ -467,6 +473,25 @@ impl Checker<'_> {
             return Ty::ERROR;
         };
         let def = self.t.tcx.adt_of(ty).unwrap().1.clone();
+        if def.is_enum() {
+            for f in fields {
+                self.expr(f.value);
+            }
+            let msg = format!("`{}` is an enum, not a struct", def.name);
+            let hint = match def.variants().first() {
+                Some(v) => format!(
+                    "build a value from a variant, e.g. `{}.{}`",
+                    def.name, v.name
+                ),
+                None => "this enum has no variants, so it has no values".to_string(),
+            };
+            self.err(
+                Diagnostic::error("E0235", msg)
+                    .primary(name.span, "")
+                    .hint(hint),
+            );
+            return Ty::ERROR;
+        }
         let mut seen: Vec<(Symbol, Span)> = vec![];
         for f in fields {
             let Some(i) = def.field_index(f.name.sym) else {
@@ -490,10 +515,10 @@ impl Checker<'_> {
                 continue;
             }
             seen.push((f.name.sym, f.name.span));
-            self.expect(f.value, def.fields[i].ty);
+            self.expect(f.value, def.fields()[i].ty);
         }
         let missing: Vec<String> = def
-            .fields
+            .fields()
             .iter()
             .filter(|fd| !seen.iter().any(|(s, _)| *s == fd.sym))
             .map(|fd| format!("`{}`", fd.name))
@@ -560,9 +585,15 @@ impl Checker<'_> {
         }))
     }
 
-    fn name_expr(&mut self, e: ExprId, sym: Symbol) -> Ty {
+    fn name_expr(&mut self, e: ExprId, sym: Symbol, expected: Option<Ty>) -> Ty {
         let span = self.span(e);
-        match self.lookup(sym) {
+        let res = self.lookup(sym);
+        if res.is_none()
+            && let Some((ty, vi)) = self.expected_variant(expected, sym)
+        {
+            return self.variant_ctor(e, ty, vi, None, span);
+        }
+        match res {
             Some(Res::Local(l)) => {
                 self.t.res.insert(e, Res::Local(l));
                 self.t.local(l).ty
@@ -581,7 +612,9 @@ impl Checker<'_> {
             }
             None => {
                 let msg = format!("cannot find value `{}` in this scope", self.name(sym));
-                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
+                let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
+                let d = self.variant_hint(d, sym);
+                self.err(d);
                 Ty::ERROR
             }
         }
@@ -593,7 +626,7 @@ impl Checker<'_> {
         }
     }
 
-    fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId]) -> Ty {
+    fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId], expected: Option<Ty>) -> Ty {
         let span = self.span(callee);
         let ExprKind::Name(sym) = self.m.expr(callee).kind else {
             self.check_args_only(args);
@@ -603,11 +636,19 @@ impl Checker<'_> {
             return Ty::ERROR;
         };
         self.t.expr_ty[callee.0 as usize] = Ty::UNIT;
-        match self.lookup(sym) {
+        let res = self.lookup(sym);
+        if res.is_none()
+            && let Some((ty, vi)) = self.expected_variant(expected, sym)
+        {
+            return self.variant_ctor(call, ty, vi, Some(args), span);
+        }
+        match res {
             None => {
                 self.check_args_only(args);
                 let msg = format!("cannot find function `{}` in this scope", self.name(sym));
-                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
+                let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
+                let d = self.variant_hint(d, sym);
+                self.err(d);
                 Ty::ERROR
             }
             Some(Res::Local(_)) => {
@@ -654,6 +695,95 @@ impl Checker<'_> {
         }
     }
 
+    /// Adds "did you mean `E.V`?" when some enum has a variant named `sym`.
+    fn variant_hint(&self, d: Diagnostic, sym: Symbol) -> Diagnostic {
+        let found = self
+            .t
+            .tcx
+            .adts
+            .iter()
+            .find(|def| def.variant_index(sym).is_some());
+        match found {
+            Some(def) => d.hint(format!(
+                "did you mean `{}.{}`? Variants can be written unqualified only where the enum type is expected",
+                def.name,
+                self.name(sym)
+            )),
+            None => d,
+        }
+    }
+
+    fn is_enum(&self, ty: Ty) -> bool {
+        self.t.tcx.adt_of(ty).is_some_and(|(_, def)| def.is_enum())
+    }
+
+    /// If the expected type is an enum with a variant called `sym`, that
+    /// enum and the variant's index: an unqualified `V` or `V(args)`.
+    fn expected_variant(&self, expected: Option<Ty>, sym: Symbol) -> Option<(Ty, u32)> {
+        let ty = expected?;
+        let (_, def) = self.t.tcx.adt_of(ty)?;
+        def.variant_index(sym).map(|vi| (ty, vi as u32))
+    }
+
+    /// `Enum.name` (`args` is `None`) or `Enum.name(args)`.
+    fn qualified_variant(
+        &mut self,
+        e: ExprId,
+        owner: Ty,
+        name: Ident,
+        args: Option<&[ExprId]>,
+    ) -> Ty {
+        let def = self.t.tcx.adt_of(owner).unwrap().1;
+        let Some(vi) = def.variant_index(name.sym) else {
+            let msg = format!(
+                "no variant named `{}` in enum `{}`",
+                self.name(name.sym),
+                def.name
+            );
+            if let Some(args) = args {
+                self.check_args_only(args);
+            }
+            self.err(Diagnostic::error("E0234", msg).primary(name.span, "unknown variant"));
+            return Ty::ERROR;
+        };
+        self.variant_ctor(e, owner, vi as u32, args, name.span)
+    }
+
+    /// Checks the construction of variant `vi` of enum `ty`, with `args` if
+    /// it was written as a call. `span` points at the variant name.
+    fn variant_ctor(
+        &mut self,
+        e: ExprId,
+        ty: Ty,
+        vi: u32,
+        args: Option<&[ExprId]>,
+        span: Span,
+    ) -> Ty {
+        let def = self.t.tcx.adt_of(ty).unwrap().1;
+        let variant = &def.variants()[vi as usize];
+        let what = format!("{}.{}", def.name, variant.name);
+        let params: Vec<Ty> = variant.fields.iter().map(|f| f.ty).collect();
+        match args {
+            None if !params.is_empty() => {
+                let msg = format!("variant `{what}` has fields, so it must be called");
+                let hint = format!("pass the field values: `{what}(...)`");
+                self.err(Diagnostic::error("E0235", msg).primary(span, "").hint(hint));
+                return Ty::ERROR;
+            }
+            Some(args) if params.is_empty() => {
+                self.check_args_only(args);
+                let msg = format!("variant `{what}` has no fields");
+                let hint = format!("write it without parentheses: `{what}`");
+                self.err(Diagnostic::error("E0235", msg).primary(span, "").hint(hint));
+                return Ty::ERROR;
+            }
+            Some(args) => self.check_call_args(e, &format!("variant `{what}`"), &params, args),
+            None => {}
+        }
+        self.t.variant.insert(e, (ty, vi));
+        ty
+    }
+
     /// If `e` is a bare name that refers to a type (`Point`, `Self`) rather
     /// than a variable, that type.
     fn type_name_expr(&self, e: ExprId) -> Option<Ty> {
@@ -671,6 +801,15 @@ impl Checker<'_> {
 
     fn method_call(&mut self, e: ExprId, recv: ExprId, name: Ident, args: &[ExprId]) -> Ty {
         if let Some(owner) = self.type_name_expr(recv) {
+            // On an enum, a name that isn't an associated function is a
+            // variant (and E0234 if it doesn't exist either).
+            if let Some((_, def)) = self.t.tcx.adt_of(owner)
+                && (def.variant_index(name.sym).is_some()
+                    || (def.is_enum() && !self.methods.contains_key(&(owner, name.sym))))
+            {
+                self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
+                return self.qualified_variant(e, owner, name, Some(args));
+            }
             return self.assoc_call(e, recv, owner, name, args);
         }
         let recv_ty = self.expr(recv);
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 4605757..49fa656 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -12,4 +12,4 @@ pub use format::FmtPiece;
 pub use tables::{
     Builtin, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, MethodRes, Res, Tables,
 };
-pub use ty::{AdtDef, AdtId, FieldDef, FloatTy, IntTy, Ty, TyCtx, TyKind};
+pub use ty::{AdtDef, AdtId, AdtKind, FieldDef, FloatTy, IntTy, Ty, TyCtx, TyKind, VariantDef};
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index 3444e40..4ecd624 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -105,6 +105,10 @@ pub struct Tables {
     pub res: HashMap<ExprId, Res>,
     /// Resolution of every `MethodCall` expression.
     pub method: HashMap<ExprId, MethodRes>,
+    /// Enum values built by an expression: `E.V(args)` (a `MethodCall`),
+    /// `E.V` (a `Field`), or the unqualified `V(args)` (a `Call`) and `V` (a
+    /// `Name`). Maps the expression to the enum type and variant index.
+    pub variant: HashMap<ExprId, (Ty, u32)>,
     /// Type of every pattern, indexed by `PatId`.
     pub pat_ty: Vec<Ty>,
     /// The local introduced by each binding pattern.
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index 57f1776..0e42e47 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -144,7 +144,13 @@ pub struct AdtDef {
     pub name: String,
     /// The span of the name in the declaration.
     pub span: Span,
-    pub fields: Vec<FieldDef>,
+    pub kind: AdtKind,
+}
+
+#[derive(Clone, Debug)]
+pub enum AdtKind {
+    Struct(Vec<FieldDef>),
+    Enum(Vec<VariantDef>),
 }
 
 #[derive(Clone, Debug)]
@@ -154,10 +160,55 @@ pub struct FieldDef {
     pub ty: Ty,
 }
 
+/// One variant of an enum. A unit variant has no fields.
+#[derive(Clone, Debug)]
+pub struct VariantDef {
+    pub name: String,
+    pub sym: Symbol,
+    pub span: Span,
+    pub fields: Vec<FieldDef>,
+}
+
 impl AdtDef {
-    /// The index of the field called `sym`.
+    pub fn is_enum(&self) -> bool {
+        matches!(self.kind, AdtKind::Enum(_))
+    }
+
+    /// A struct's fields; empty for an enum.
+    pub fn fields(&self) -> &[FieldDef] {
+        match &self.kind {
+            AdtKind::Struct(fields) => fields,
+            AdtKind::Enum(_) => &[],
+        }
+    }
+
+    /// An enum's variants; empty for a struct.
+    pub fn variants(&self) -> &[VariantDef] {
+        match &self.kind {
+            AdtKind::Struct(_) => &[],
+            AdtKind::Enum(variants) => variants,
+        }
+    }
+
+    /// The index of the struct field called `sym`.
     pub fn field_index(&self, sym: Symbol) -> Option<usize> {
-        self.fields.iter().position(|f| f.sym == sym)
+        self.fields().iter().position(|f| f.sym == sym)
+    }
+
+    /// The index of the enum variant called `sym`.
+    pub fn variant_index(&self, sym: Symbol) -> Option<usize> {
+        self.variants().iter().position(|v| v.sym == sym)
+    }
+
+    /// The type of every value directly inside this type, over all variants.
+    pub fn all_field_tys(&self) -> Vec<Ty> {
+        match &self.kind {
+            AdtKind::Struct(fields) => fields.iter().map(|f| f.ty).collect(),
+            AdtKind::Enum(variants) => variants
+                .iter()
+                .flat_map(|v| v.fields.iter().map(|f| f.ty))
+                .collect(),
+        }
     }
 }
 
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index 4856edc..f402eb2 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -51,9 +51,25 @@ pub struct Ident {
 pub enum Item {
     Fn(FnDecl),
     Struct(StructDecl),
+    Enum(EnumDecl),
     Impl(ImplDecl),
 }
 
+/// `type Name enum { A, B(x: T, ...) ... }`
+#[derive(Debug)]
+pub struct EnumDecl {
+    pub name: Ident,
+    pub variants: Vec<VariantDecl>,
+    pub span: Span,
+}
+
+/// `Name` (a unit variant) or `Name(field: Type, ...)`.
+#[derive(Debug)]
+pub struct VariantDecl {
+    pub name: Ident,
+    pub fields: Vec<FieldDecl>,
+}
+
 /// `impl Name { fn ... }`
 #[derive(Debug)]
 pub struct ImplDecl {
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index db51422..1d0dea5 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -37,6 +37,22 @@ impl Dumper<'_> {
                 );
                 format!("({})", parts.join(" "))
             }
+            Item::Enum(en) => {
+                let mut parts = vec![format!("enum {}", self.name(en.name.sym))];
+                parts.extend(en.variants.iter().map(|v| {
+                    if v.fields.is_empty() {
+                        return self.name(v.name.sym).to_string();
+                    }
+                    let mut vp = vec![self.name(v.name.sym).to_string()];
+                    vp.extend(
+                        v.fields
+                            .iter()
+                            .map(|f| format!("({}: {})", self.name(f.name.sym), self.ty(&f.ty))),
+                    );
+                    format!("({})", vp.join(" "))
+                }));
+                format!("({})", parts.join(" "))
+            }
             Item::Impl(imp) => {
                 let mut parts = vec![format!("impl {}", self.name(imp.ty.sym))];
                 parts.extend(imp.fns.iter().map(|f| self.func(f)));
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index 217950e..a20e144 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -216,12 +216,13 @@ impl Parser<'_> {
                 }))
             }
             TokenKind::Enum => {
-                let span = self.peek_span();
-                self.diags.push(
-                    Diagnostic::error("E0199", "`enum` declarations are not supported yet")
-                        .primary(span, "not supported in this version of ferro"),
-                );
-                None
+                self.bump();
+                let (variants, end) = self.parse_variant_decls()?;
+                Some(Item::Enum(EnumDecl {
+                    name,
+                    variants,
+                    span: start.to(end),
+                }))
             }
             _ => {
                 self.error_expected("`struct` or `enum`");
@@ -256,6 +257,48 @@ impl Parser<'_> {
         Some((fields, end))
     }
 
+    /// `{ A, B(x: T, y: U) ... }`, one variant per line or separated by
+    /// commas. Returns the variants and the span of the closing `}`.
+    fn parse_variant_decls(&mut self) -> Option<(Vec<VariantDecl>, Span)> {
+        self.expect(TokenKind::LBrace)?;
+        let mut variants = vec![];
+        loop {
+            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Comma) {}
+            if self.at(&TokenKind::RBrace) {
+                break;
+            }
+            let name = self.expect_ident("a variant name")?;
+            let mut fields = vec![];
+            if self.eat(&TokenKind::LParen) {
+                loop {
+                    self.skip_newlines();
+                    if self.at(&TokenKind::RParen) {
+                        break;
+                    }
+                    let fname = self.expect_ident("a field name")?;
+                    self.expect(TokenKind::Colon)?;
+                    let ty = self.parse_type()?;
+                    fields.push(FieldDecl { name: fname, ty });
+                    self.skip_newlines();
+                    if !self.eat(&TokenKind::Comma) {
+                        break;
+                    }
+                }
+                self.expect(TokenKind::RParen)?;
+            }
+            variants.push(VariantDecl { name, fields });
+            if !matches!(
+                self.peek(),
+                TokenKind::Newline | TokenKind::Comma | TokenKind::RBrace
+            ) {
+                self.error_expected("a newline, `,` or `}` after the variant");
+                return None;
+            }
+        }
+        let end = self.expect(TokenKind::RBrace)?;
+        Some((variants, end))
+    }
+
     /// `impl Name { fn ... }`
     fn parse_impl(&mut self) -> Option<Item> {
         let start = self.expect(TokenKind::Impl)?;
@@ -951,6 +994,22 @@ mod tests {
         );
     }
 
+    #[test]
+    fn enums() {
+        assert_eq!(
+            ok("type Shape enum {\n  Circle(r: f64)\n  Rect(w: f64, h: f64)\n  Empty\n}"),
+            "(enum Shape (Circle (r: f64)) (Rect (w: f64) (h: f64)) Empty)"
+        );
+        assert_eq!(ok("type E enum {}"), "(enum E)");
+        assert_eq!(ok("type E enum { A, B, }"), "(enum E A B)");
+        assert_eq!(
+            ok("type E enum {\n  A(\n    x: int,\n    y: int,\n  )\n}"),
+            "(enum E (A (x: int) (y: int)))"
+        );
+        let (_, codes) = parse_str("type E enum { A B }");
+        assert_eq!(codes, vec!["E0101"]);
+    }
+
     #[test]
     fn structs() {
         assert_eq!(
@@ -1007,9 +1066,9 @@ mod tests {
         let (dump, codes) = parse_str("fn f() {\n  let = 1\n  1 +\n}\nfn g() { 2 }");
         assert_eq!(codes, vec!["E0101", "E0102"]);
         assert!(dump.ends_with("(fn g () (block => 2))"), "{dump}");
-        // Unsupported items are skipped.
-        let (dump, codes) = parse_str("type E enum {}\nfn main() {}");
-        assert_eq!(codes, vec!["E0199"]);
+        // A bad type declaration is skipped.
+        let (dump, codes) = parse_str("type E union {}\nfn main() {}");
+        assert_eq!(codes, vec!["E0101"]);
         assert_eq!(dump, "(fn main () (block))");
         // A bad item doesn't swallow the next `type` or `fn`.
         let (dump, codes) = parse_str("type P struct { x }\ntype Q struct {}\nfn main() {}");
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `enums.fe`, `enum_errors.fe` and the parser's new `enums` test.

- [ ] **Step 5: Update the language documentation**

Add chapter 8 (enums); update the errors chapter (E0199 removed; E0228/E0229 extended; E0233–E0235) and the README.

Create `docs/language/08-enums.md`:

````markdown
# 8. Enums

## Declaring an enum

An enum is a type whose value is exactly one of several **variants**. A variant can be a plain name (a *unit variant*) or can carry fields:

```ferro
type Shape enum {
    Circle(r: f64)
    Rect(w: f64, h: f64)
    Empty
}
```

Write one variant per line, or separate them with commas: `type Color enum { Red, Green, Blue }`. Variant fields have names, and their types can be anything, including structs, tuples and other enums. An enum may use types declared later in the file.

An enum can't contain itself, directly or through its fields (E0229), because its size would be infinite. Recursive types like lists and trees will be possible with `Box[T]`, which comes with ownership.

Two variants with the same name are E0233. Two fields with the same name inside one variant are E0228.

## Creating values

Write the enum name, a dot and the variant. A variant with fields is called like a function, with the field values in declaration order:

```ferro
let a = Shape.Circle(1.5)
let b = Shape.Rect(2.0, 3.0)
let c = Shape.Empty
```

When the expected type is already known to be an enum, you can leave out the enum name. Examples are a `let` with a type annotation, a function argument, a return value, or the right side of an assignment:

```ferro
let s: Shape = Circle(1.0)

fn pick(n: int) -> Color {
    if n == 0 { Red } else { Blue }
}
```

Unqualified names are looked up as variables and functions first, so a local variable called `Red` hides the variant. Without an expected type, `Circle(1.0)` is an unknown name (E0201), and the error suggests `Shape.Circle`.

Mistakes in construction:

| Mistake | Error |
|---|---|
| `Shape.Triangle(1.0)`: no such variant | E0234 |
| `Shape.Circle` without arguments, `Shape.Empty()` with them | E0235 |
| `Shape { r: 1.0 }`: an enum isn't built with a struct literal | E0235 |
| `Shape.Circle(1.0, 2.0)`: wrong number of fields | E0203 |

## Methods

`impl` works on enums exactly as it does on structs (see [chapter 7](07-structs-and-methods.md#methods)). An associated function can't have the same name as a variant (E0212):

```ferro
impl Shape {
    fn square(side: f64) -> Shape {
        Shape.Rect(side, side)
    }
}
```

## Printing

`{:?}` prints an enum the way it was built: `Circle(1.5)`, `Rect(2.0, 3.0)`, `Empty`. Enums have no `{}` form (E0218).

## Using enum values

You can't read a variant's fields with `.` (`s.r` is E0224), because the compiler can't know which variant `s` holds. To look inside an enum, use `match`, described in [chapter 9](09-pattern-matching.md).

## How enums are represented

An enum is compiled to a C struct that holds a 32-bit tag (the variant's index in declaration order) and a union with one member for each variant that has fields. A value of an enum is as large as its largest variant plus the tag.
````

Modify `docs/language/11-errors.md`:

```diff
diff --git a/docs/language/11-errors.md b/docs/language/11-errors.md
index d19d5ed..6d7696d 100644
--- a/docs/language/11-errors.md
+++ b/docs/language/11-errors.md
@@ -29,7 +29,6 @@ The compiler reports as many independent errors as it can in one run.
 |---|---|
 | E0101 | Expected one thing and found another. Common cases: two expressions on one line (`a b`), or a `let` without a name |
 | E0102 | Expected an expression, e.g. after a trailing `+` |
-| E0199 | A declaration that isn't supported yet (`enum`) |
 
 ## Names and types (E02xx)
 
@@ -59,11 +58,14 @@ The compiler reports as many independent errors as it can in one run.
 | E0224 | A field that doesn't exist, in a field access or a struct literal |
 | E0225 | Calling a method or associated function that doesn't exist |
 | E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
-| E0228 | A struct that declares the same field twice |
-| E0229 | A struct that contains itself, so its size would be infinite |
+| E0228 | A struct, or an enum variant, that declares the same field twice |
+| E0229 | A struct or enum that contains itself, so its size would be infinite |
 | E0230 | An `impl` block for a built-in type such as `int` |
 | E0231 | A `self` parameter in a function outside an `impl` block |
 | E0232 | A method called on the type (`Counter.get()`), or an associated function called on a value (`c.new()`) |
+| E0233 | An enum that declares the same variant twice |
+| E0234 | A variant that doesn't exist, e.g. `Shape.Triangle` |
+| E0235 | A variant used in the wrong form: `Shape.Circle` without its fields, `Shape.Empty()` with parentheses, or a struct literal for an enum |
 | E0299 | A feature that isn't supported yet (e.g. string values) |
 
 ## Ownership (E03xx)
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 0fbc060..76bc69f 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -36,10 +36,11 @@ $ ferro run fib.fe
 5. [Printing, panics and overflow](05-printing-panics-and-overflow.md): `print`, `println`, format strings, `panic`, runtime checks
 6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
+8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
 10. [The `ferro` tool](10-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 11. [Error reference](11-errors.md): every compiler error code and what it means
 
-Chapters 8 and 9 (enums, pattern matching) are being written as those features land.
+Chapter 9 (pattern matching) is being written as that feature lands.
 
 ## Status
 
@@ -52,7 +53,9 @@ Chapters 8 and 9 (enums, pattern matching) are being written as those features l
 | Functions, `let`/`var`, `if`/`while`/`loop` | Implemented |
 | `print`/`println`/`eprintln`, `panic` | Implemented |
 | Overflow and division checks | Implemented |
-| Structs, enums, `match`, methods | Planned (Plan 2) |
+| Structs, methods, `impl`, `Self` | Implemented |
+| Enums with data | Implemented |
+| `match`, patterns, exhaustiveness checking | Planned (Plan 2) |
 | Ownership, borrows (`&T`, `&mut T`), `Box` | Planned (Plan 3) |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: enums (declarations, variant construction, qualified and unqualified, {:?})"
```

---

### Task 7: Pattern matching: `match`, `if let`, `while let`, every pattern form

Adds spec §2.7, except the exhaustiveness and reachability checks, which come in Task 8. Until then a `match` that no arm matches panics with "entered unreachable code" at run time.

- **Patterns:** `_`, bindings, literals (`1`, `-1`, `'a'`, `true`), inclusive ranges (`1..=9`, `'a'..='z'`), tuples, variants (`Circle(r)`, `Shape.Circle(r)`, `Empty`), structs (`Point { x, y: 0, .. }`), alternatives (`p | q`) and guards (`pat if cond =>`). A bare name is a unit variant if the matched enum has one by that name, otherwise a binding. A name that is a variant of some other enum is E0202, so it can't silently become a catch-all.
- **Errors:** E0403 is a refutable `let` pattern. This task uses a structural check, which Task 8 replaces with the exact one. E0404 is an alternative missing a binding, E0405 a wrong variant field count, E0406 a duplicate binding, and E0407 an empty range or a range of `bool`s. Struct patterns reuse E0221/E0223/E0224, and literals reuse E0202/E0205.
- **References:** a structural pattern looks through `&`/`&mut` (for example `match self` in a `&self` method). Bindings below that point copy Copy values (scalars and tuples of them) and bind other values as references of the same mutability.
- **Lowering:** each arm is a chain of tests on the scrutinee place, falling through to the next arm. Variant tests compare `Rvalue::Discriminant` with the index, and fields are reached with `Proj::VariantField`. The alternatives of an or-pattern share their locals. `let` patterns are lowered with no tests (`fail: None`), except or-patterns, which still need to find the matching alternative.
- **Code layout:** pattern checking lives in the new `ferro_sema/src/pat.rs` (`bind_pat` moves there from `check.rs`) and pattern lowering in the new `ferro_fir/src/lower/pat.rs` (`lower_let` and `bind_irrefutable` are replaced).

**Files:**
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_codegen_c/src/types.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Create: `crates/ferro_fir/src/lower/pat.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Create: `crates/ferro_sema/src/pat.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Modify: `docs/language/01-lexical-structure.md`
- Modify: `docs/language/02-values-and-variables.md`
- Modify: `docs/language/04-functions-and-control-flow.md`
- Modify: `docs/language/08-enums.md`
- Create: `docs/language/09-pattern-matching.md`
- Modify: `docs/language/11-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/pattern_errors.fe`
- Test: `tests/run/match.fe`

**Interfaces:**
- Consumes: Task 6's enums, `Tables.variant` and `variant_field_name`; Task 3's places.
- Produces:
  - AST: `PatKind::{Lit(PatLit), Range(PatLit, PatLit), Variant { enum_name: Option<Ident>, name: Ident, args: Option<Vec<PatId>> }, Struct { name, fields: Vec<FieldPat { name, pat }>, rest: bool }, Or(Vec<PatId>)}`, `PatLit::{Int(i128), Char(char), Bool(bool)}`, `ExprKind::{Match(ExprId, Vec<Arm { pat, guard: Option<ExprId>, body }>), IfLet(PatId, ExprId, Block, Option<ExprId>), WhileLet(PatId, ExprId, Block)}`.
  - Sema `pat.rs`: `Checker::{bind_pat(PatId, Ty, mutable), irrefutable(PatId) -> bool, match_expr, if_let, while_let}`, `pat::lit_value(PatLit) -> Option<i128>`; `Checker::if_else_ty` in `expr.rs`; `TyCtx::is_copy(Ty)`; `Tables.pat_variant: HashMap<PatId, u32>`. `pat_ty` holds the type after looking through references (for bindings: the binding's type).
  - FIR: `Proj::VariantField { variant: u32, field: u32 }`, `Rvalue::Discriminant(Place)` (type `u32`). Lowering `lower/pat.rs`: `lower_let`, `lower_match`, `lower_if_let`, `lower_while_let`, `match_pat(PatId, Place, Option<BlockId>)`.
  - Error codes: E0403–E0407.

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below. The parser's `patterns` test and the FIR pretty-printer's `match_tests_arms_in_order` test arrive with Step 3's diffs.

Create `tests/fail/pattern_errors.fe`:

```ferro
type Shape enum {
    Circle(r: f64)
    Rect(w: f64, h: f64)
    Empty
}

type Point struct { x: int, y: int }

fn main() {
    let s = Shape.Empty
    let n = 5
    let p = Point { x: 1, y: 2 }
    let _ = match s {
        Circle(r, extra) => r // error: E0405 @ 14
        Triangle(_) => 0.0 // error: E0234 @ 15
        Rect(w, _) | Circle(w) => w
        Rect(a, _) | Empty => 0.0 // error: E0404 @ 17
        Point { x, .. } => 0.0 // error: E0202 @ 18
        _ => 1 // error: E0202 @ 19
    }
    let _ = match n {
        'a' => 1 // error: E0202 @ 22
        (x, x) => 2 // error: E0202 @ 23
        300..=10 => 3 // error: E0407 @ 24
        _ => 4
    }
    let _ = match (n, n) {
        (x, x) => x // error: E0406 @ 28
    }
    let byte: u8 = 1
    let _ = match byte {
        256 => 1 // error: E0205 @ 32
        _ => 2
    }
    let Circle(r) = s // error: E0403 @ 35
    let 1 = n // error: E0403 @ 36
    let Point { x } = p // error: E0221 @ 37
    let Point { z, .. } = p // error: E0224 @ 38
    if let Empty = n { } // error: E0202 @ 39
    let _ = match n {
        Empty => 1 // error: E0202 @ 41
    }
    let _ = r
}
```

Create `tests/run/match.fe`:

```ferro
type Shape enum {
    Circle(r: f64)
    Rect(w: f64, h: f64)
    Empty
}

type Point struct { x: int, y: int }

type Event enum {
    Click(at: Point, button: u8)
    Key(code: char)
    Quit
}

impl Shape {
    fn area(&self) -> f64 {
        match self {
            Circle(r) => 3.0 * r * r
            Rect(w, h) => w * h
            Empty => 0.0
        }
    }
}

fn classify(n: int) -> int {
    match n {
        0 => 0
        1 | 2 | 3 => 1
        -10..=-1 => 2
        x if x > 100 => 3
        _ => 4
    }
}

fn letter(c: char) -> bool {
    match c { 'a'..='z' | 'A'..='Z' => true, _ => false }
}

impl Event {
  fn describe(&self) -> int {
    match self {
        Click(Point { x, y: 0 }, _) => x
        Event.Click(at, b) => at.x + at.y + b.as_int()
        Key(c) if c == 'q' => -1
        Key(_) => -2
        Quit => -3
    }
  }
}

fn main() {
    let shapes = (Shape.Circle(1.0), Shape.Rect(2.0, 3.0), Shape.Empty)
    println("{} {} {}", shapes.0.area(), shapes.1.area(), shapes.2.area())
    println("{} {} {} {} {} {}", classify(0), classify(2), classify(-5), classify(500), classify(50), classify(-11))
    println("{} {} {}", letter('q'), letter('Q'), letter('1'))
    let e1 = Event.Click(Point { x: 5, y: 0 }, 1)
    let e2 = Event.Click(Point { x: 5, y: 2 }, 1)
    println("{} {} {} {} {}", e1.describe(), e2.describe(), Event.Key('q').describe(), Event.Key('w').describe(), Event.Quit.describe())
    let p = Point { x: 3, y: 4 }
    let Point { x, .. } = p
    let (a, (b, _)) = (1, (2, 3))
    println("{} {} {}", x, a, b)
    if let Shape.Rect(w, _) = shapes.1 {
        println("rect {}", w)
    }
    let s = Shape.Empty
    let v = if let Circle(r) = s { r } else { -1.0 }
    println("{}", v)
    var n = 0
    var cur = Shape.Rect(1.0, 1.0)
    while let Rect(w, h) = cur {
        n += 1
        cur = if n < 3 { Rect(w + h, 1.0) } else { Circle(w) }
    }
    println("{} {:?}", n, cur)
    let label = match (n, true) {
        (3, true) => 'y'
        _ => 'n'
    }
    println("{}", label)
}

// expect:
// 3 6 0
// 0 1 2 3 4 4
// true true false
// 5 8 -1 -2 -3
// 3 1 2
// rect 2
// -1
// 3 Circle(3.0)
// y
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: the new `tests/run` / `tests/fail` programs fail (`failed to compile`, or an `expected [...] got [...]` mismatch); existing tests still pass.

- [ ] **Step 3: Implement**

Apply the changes below; `crates/ferro_sema/src/pat.rs` and `crates/ferro_fir/src/lower/pat.rs` are new.

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 2c56946..008cb80 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -7,7 +7,7 @@ use ferro_fir::*;
 
 mod types;
 
-use types::{c_type, field_name, int_c_type, write_value};
+use types::{c_type, field_name, int_c_type, variant_field_name, write_value};
 
 pub struct CodegenOptions {
     /// Panic on integer overflow (debug builds). When false, arithmetic wraps.
@@ -138,6 +138,9 @@ impl FnGen<'_> {
                     let _ = write!(out, ".{}", field_name(self.m, ty, *i));
                 }
                 Proj::Deref => out = format!("(*{out})"),
+                Proj::VariantField { variant, field } => {
+                    let _ = write!(out, ".{}", variant_field_name(self.m, ty, *variant, *field));
+                }
             }
             ty = project_ty(&self.m.tcx, ty, *proj).expect("projection checked by validate");
         }
@@ -190,6 +193,7 @@ impl FnGen<'_> {
                 let ops: Vec<String> = ops.iter().map(|o| self.operand(o)).collect();
                 format!("(({}){{ {} }})", c_type(self.m, *ty), ops.join(", "))
             }
+            Rvalue::Discriminant(place) => format!("{}.tag", self.place(place)),
             Rvalue::Variant(ty, v, ops) => {
                 let c_ty = c_type(self.m, *ty);
                 if ops.is_empty() {
```

Modify `crates/ferro_codegen_c/src/types.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/types.rs b/crates/ferro_codegen_c/src/types.rs
index 9b2869d..0fa13ee 100644
--- a/crates/ferro_codegen_c/src/types.rs
+++ b/crates/ferro_codegen_c/src/types.rs
@@ -45,7 +45,6 @@ pub(crate) fn field_name(m: &FirModule, ty: Ty, i: u32) -> String {
 
 /// The C member path of field `i` of variant `v` of the enum `ty`,
 /// relative to the enum value: `u.v1.f_w`.
-#[allow(dead_code)] // used by `match` lowering
 pub(crate) fn variant_field_name(m: &FirModule, ty: Ty, v: u32, i: u32) -> String {
     let TyKind::Adt(id) = m.tcx.kind(ty) else {
         unreachable!("variant field of a non-enum");
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index a1d8404..2eb7785 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -17,6 +17,9 @@ pub enum Proj {
     Field(u32),
     /// The value a reference points to.
     Deref,
+    /// Field `field` of variant `variant` of an enum. Only valid when the
+    /// enum holds that variant.
+    VariantField { variant: u32, field: u32 },
 }
 
 /// A memory location: a local, followed by projections into it
@@ -90,6 +93,8 @@ pub enum Rvalue {
     Variant(Ty, u32, Vec<Operand>),
     /// `&place` (`false`) or `&mut place` (`true`).
     Ref(bool, Place),
+    /// The index of the variant an enum place holds, as a `u32`.
+    Discriminant(Place),
 }
 
 #[derive(Clone, Debug)]
@@ -192,6 +197,10 @@ pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
         (TyKind::Tuple(elems), Proj::Field(i)) => elems.get(i as usize).copied(),
         (TyKind::Adt(id), Proj::Field(i)) => tcx.adt(*id).fields().get(i as usize).map(|f| f.ty),
         (TyKind::Ref(_, inner), Proj::Deref) => Some(*inner),
+        (TyKind::Adt(id), Proj::VariantField { variant, field }) => {
+            let v = tcx.adt(*id).variants().get(variant as usize)?;
+            v.fields.get(field as usize).map(|f| f.ty)
+        }
         _ => None,
     }
 }
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index 6ca4263..03e982c 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -10,11 +10,13 @@ use std::collections::HashMap;
 
 use ferro_diag::Span;
 use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
-use ferro_syntax::ast::{self, ExprId, ExprKind, Module, PatId, PatKind, ReceiverKind};
+use ferro_syntax::ast::{self, ExprId, ExprKind, Module, ReceiverKind};
 use ferro_syntax::{Interner, Symbol};
 
 use crate::fir::*;
 
+mod pat;
+
 pub fn lower_module(m: &Module, t: &Tables, interner: &Interner) -> FirModule {
     let fns = (0..t.fns.len())
         .map(|i| {
@@ -175,48 +177,6 @@ impl<'a> FnLowerer<'a> {
         }
     }
 
-    fn lower_let(&mut self, pat: PatId, init: ExprId) {
-        if let PatKind::Binding(_) = self.m.pat(pat).kind {
-            // Common case: evaluate straight into the new variable.
-            let local = self.binding_local(pat);
-            self.lower_into(&local, init);
-            return;
-        }
-        let tmp = self.temp(self.t.ty(init));
-        self.lower_into(&tmp, init);
-        self.bind_irrefutable(pat, &tmp);
-    }
-
-    /// Creates the FIR local for a binding pattern.
-    fn binding_local(&mut self, pat: PatId) -> Place {
-        let PatKind::Binding(name) = self.m.pat(pat).kind else {
-            unreachable!("binding_local on a non-binding pattern")
-        };
-        let id = self.t.pat_local[&pat];
-        let ty = self.t.local(id).ty;
-        let name = self.interner.get(name.sym).to_string();
-        let local = self.new_local(ty, Some(name));
-        self.local_map.insert(id, local);
-        Place::local(local)
-    }
-
-    /// Binds the variables of an irrefutable pattern to the parts of `place`.
-    fn bind_irrefutable(&mut self, pat: PatId, place: &Place) {
-        let span = self.m.pat(pat).span;
-        match &self.m.pat(pat).kind {
-            PatKind::Wild => {}
-            PatKind::Binding(_) => {
-                let local = self.binding_local(pat);
-                self.assign(&local, Rvalue::Use(Operand::Copy(place.clone())), span);
-            }
-            PatKind::Tuple(elems) => {
-                for (i, sub) in elems.iter().enumerate() {
-                    self.bind_irrefutable(*sub, &place.project(Proj::Field(i as u32)));
-                }
-            }
-        }
-    }
-
     // ----- operands and places -------------------------------------------
 
     /// True for expressions that name a memory location: `x`, `x.0`.
@@ -432,6 +392,13 @@ impl<'a> FnLowerer<'a> {
                 self.goto(join);
                 self.switch_to(join);
             }
+            ExprKind::Match(scrut, arms) => self.lower_match(dest, *scrut, arms),
+            ExprKind::IfLet(pat, scrut, then, els) => {
+                self.lower_if_let(dest, *pat, *scrut, then, *els)
+            }
+            ExprKind::WhileLet(pat, scrut, body) => {
+                self.lower_while_let(dest, span, *pat, *scrut, body)
+            }
             ExprKind::While(cond, body) => {
                 let head = self.new_block();
                 let body_bb = self.new_block();
```

Create `crates/ferro_fir/src/lower/pat.rs`:

```rust
//! Lowering of patterns and the expressions that use them: `let`,
//! `match`, `if let` and `while let`.
//!
//! A pattern is lowered to a chain of tests on the matched place. Each
//! test branches to a `fail` block on mismatch; bindings are assigned as
//! the tests pass. Arms are tried in order.

use ferro_sema::LocalId;
use ferro_syntax::ast::{self, Arm, ExprId, PatId, PatKind, PatLit};

use super::FnLowerer;
use crate::fir::*;

impl FnLowerer<'_> {
    pub(super) fn lower_let(&mut self, pat: PatId, init: ExprId) {
        if let PatKind::Binding(_) = self.m.pat(pat).kind
            && !self.t.pat_variant.contains_key(&pat)
        {
            // Common case: evaluate straight into the new variable.
            let local = self.local_for(self.t.pat_local[&pat]);
            self.lower_into(&local, init);
            return;
        }
        let tmp = self.temp(self.t.ty(init));
        self.lower_into(&tmp, init);
        // The pattern is irrefutable, so it needs no tests.
        self.match_pat(pat, tmp, None);
    }

    pub(super) fn lower_match(&mut self, dest: &Place, scrut: ExprId, arms: &[Arm]) {
        let place = self.place_of(scrut);
        let join = self.new_block();
        for arm in arms {
            let next = self.new_block();
            self.match_pat(arm.pat, place.clone(), Some(next));
            if let Some(guard) = arm.guard {
                let cond = self.operand(guard);
                let body_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb: body_bb,
                    else_bb: next,
                });
                self.switch_to(body_bb);
            }
            self.lower_into(dest, arm.body);
            self.goto(join);
            self.switch_to(next);
        }
        // No arm matched. The type checker proves this can't happen; if it
        // does, `Unreachable` panics.
        self.terminate(Terminator::Unreachable);
        self.switch_to(join);
    }

    pub(super) fn lower_if_let(
        &mut self,
        dest: &Place,
        pat: PatId,
        scrut: ExprId,
        then: &ast::Block,
        els: Option<ExprId>,
    ) {
        let place = self.place_of(scrut);
        let else_bb = self.new_block();
        let join = self.new_block();
        self.match_pat(pat, place, Some(else_bb));
        self.lower_block_into(dest, then);
        self.goto(join);
        self.switch_to(else_bb);
        match els {
            Some(els) => self.lower_into(dest, els),
            None => self.assign_unit(dest, then.span),
        }
        self.goto(join);
        self.switch_to(join);
    }

    pub(super) fn lower_while_let(
        &mut self,
        dest: &Place,
        span: ferro_diag::Span,
        pat: PatId,
        scrut: ExprId,
        body: &ast::Block,
    ) {
        let head = self.new_block();
        let exit = self.new_block();
        self.goto(head);
        self.switch_to(head);
        let place = self.place_of(scrut);
        self.match_pat(pat, place, Some(exit));
        self.loops.push(super::LoopFrame {
            break_bb: exit,
            continue_bb: head,
            dest: None,
        });
        let tmp = self.temp(Ty::UNIT);
        self.lower_block_into(&tmp, body);
        self.loops.pop();
        self.goto(head);
        self.switch_to(exit);
        self.assign_unit(dest, span);
    }

    /// The FIR local for a sema local, created on first use. The
    /// alternatives of an or-pattern share their locals.
    fn local_for(&mut self, id: LocalId) -> Place {
        if let Some(&local) = self.local_map.get(&id) {
            return Place::local(local);
        }
        let info = self.t.local(id);
        let name = self.interner.get(info.name).to_string();
        let local = self.new_local(info.ty, Some(name));
        self.local_map.insert(id, local);
        Place::local(local)
    }

    fn place_ty(&self, place: &Place) -> Ty {
        place
            .proj
            .iter()
            .fold(self.locals[place.local.0 as usize].ty, |ty, p| {
                project_ty(&self.t.tcx, ty, *p).expect("pattern place checked by sema")
            })
    }

    /// Branches to a new block if `rvalue` is true and to `fail` otherwise,
    /// then continues in the new block. Without `fail` (an irrefutable
    /// pattern), emits nothing.
    fn test(&mut self, rvalue: Rvalue, fail: Option<BlockId>, span: ferro_diag::Span) {
        let Some(fail) = fail else {
            return;
        };
        let cond = self.temp(Ty::BOOL);
        self.assign(&cond, rvalue, span);
        let then_bb = self.new_block();
        self.terminate(Terminator::Branch {
            cond: Operand::Copy(cond),
            then_bb,
            else_bb: fail,
        });
        self.switch_to(then_bb);
    }

    /// Tests `pat` against `place`, jumping to `fail` if it doesn't match,
    /// and assigns its bindings. Continues in the block where it matched.
    /// `fail` is `None` for irrefutable patterns, which need no tests.
    fn match_pat(&mut self, pat: PatId, mut place: Place, fail: Option<BlockId>) {
        let span = self.m.pat(pat).span;
        let kind = &self.m.pat(pat).kind;
        let variant = self.t.pat_variant.get(&pat).copied();
        let structural = !matches!(kind, PatKind::Wild | PatKind::Binding(_)) || variant.is_some();
        if structural {
            // Match through references, as the type checker did.
            while self.t.tcx.pointee(self.place_ty(&place)).is_some() {
                place = place.project(Proj::Deref);
            }
        }
        match kind {
            PatKind::Wild => {}
            PatKind::Binding(_) if variant.is_none() => {
                let local = self.local_for(self.t.pat_local[&pat]);
                let local_ty = self.place_ty(&local);
                let rvalue = match self.t.tcx.pointee(local_ty) {
                    // A binding that borrows a non-Copy value it reached
                    // through a reference.
                    Some((_, is_mut)) if self.t.tcx.pointee(self.place_ty(&place)).is_none() => {
                        Rvalue::Ref(is_mut, place)
                    }
                    _ => Rvalue::Use(Operand::Copy(place)),
                };
                self.assign(&local, rvalue, span);
            }
            PatKind::Binding(_) | PatKind::Variant { .. } => {
                let vi = variant.expect("variant resolved by sema");
                if fail.is_some() {
                    let disc = self.temp(Ty::U32);
                    self.assign(&disc, Rvalue::Discriminant(place.clone()), span);
                    let expected = Operand::Const(Const::Int(vi as i128), Ty::U32);
                    self.test(
                        Rvalue::Binary(BinOp::Eq, Operand::Copy(disc), expected),
                        fail,
                        span,
                    );
                }
                if let PatKind::Variant {
                    args: Some(args), ..
                } = kind
                {
                    for (i, sub) in args.iter().enumerate() {
                        let field = place.project(Proj::VariantField {
                            variant: vi,
                            field: i as u32,
                        });
                        self.match_pat(*sub, field, fail);
                    }
                }
            }
            PatKind::Tuple(elems) => {
                for (i, sub) in elems.iter().enumerate() {
                    self.match_pat(*sub, place.project(Proj::Field(i as u32)), fail);
                }
            }
            PatKind::Struct { fields, .. } => {
                let ty = self.place_ty(&place);
                for f in fields {
                    let i = self.field_index(ty, f.name.sym);
                    self.match_pat(f.pat, place.project(Proj::Field(i)), fail);
                }
            }
            PatKind::Lit(lit) => {
                let c = self.pat_const(*lit, pat);
                self.test(
                    Rvalue::Binary(BinOp::Eq, Operand::Copy(place), c),
                    fail,
                    span,
                );
            }
            PatKind::Range(lo, hi) => {
                let (lo, hi) = (self.pat_const(*lo, pat), self.pat_const(*hi, pat));
                self.test(
                    Rvalue::Binary(BinOp::Ge, Operand::Copy(place.clone()), lo),
                    fail,
                    span,
                );
                self.test(
                    Rvalue::Binary(BinOp::Le, Operand::Copy(place), hi),
                    fail,
                    span,
                );
            }
            PatKind::Or(alts) => {
                // Each alternative but the last falls through to the next
                // one; the last falls through to `fail`.
                let matched = self.new_block();
                let (last, rest) = alts.split_last().unwrap();
                // Even when the whole pattern can't fail, we must find out
                // which alternative matched to bind from the right place.
                let fail = fail.unwrap_or_else(|| self.new_block());
                for alt in rest {
                    let next = self.new_block();
                    self.match_pat(*alt, place.clone(), Some(next));
                    self.goto(matched);
                    self.switch_to(next);
                }
                self.match_pat(*last, place, Some(fail));
                self.goto(matched);
                self.switch_to(matched);
            }
        }
    }

    fn pat_const(&self, lit: PatLit, pat: PatId) -> Operand {
        let ty = self.t.pat_ty(pat);
        let c = match lit {
            PatLit::Int(v) => Const::Int(v),
            PatLit::Char(c) => Const::Char(c),
            PatLit::Bool(b) => Const::Bool(b),
        };
        Operand::Const(c, ty)
    }
}
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index 6b6d6c2..f54b893 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -13,6 +13,9 @@ pub fn place(p: &Place) -> String {
                 let _ = write!(out, ".{i}");
             }
             Proj::Deref => out = format!("(*{out})"),
+            Proj::VariantField { variant, field } => {
+                let _ = write!(out, ".v{variant}.{field}");
+            }
         }
     }
     out
@@ -52,6 +55,7 @@ fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
             let ops: Vec<String> = ops.iter().map(operand).collect();
             format!("{name}({})", ops.join(", "))
         }
+        Rvalue::Discriminant(p) => format!("discriminant({})", place(p)),
         Rvalue::Use(op) => operand(op),
         Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
         Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
@@ -252,6 +256,72 @@ fn main() -> () {
         assert_eq!(got, expected);
     }
 
+    #[test]
+    fn match_tests_arms_in_order() {
+        let src = "type E enum { A(x: int), B }
+fn f(e: E) -> int {
+    match e {
+        A(1) | B => 0
+        A(n) if n > 5 => n
+        _ => 2
+    }
+}
+fn main() {}";
+        let got = pretty(src, 0);
+        let expected = "\
+fn f(_1: E) -> i64 {
+    let _2: u32
+    let _3: bool
+    let _4: bool
+    let _5: u32
+    let _6: bool
+    let _7: u32
+    let _8: bool
+    let _9: i64 // n
+    let _10: bool
+    let _11: i64
+  bb0:
+    _2 = discriminant(_1)
+    _3 = _2 == 0
+    branch _3 -> bb5, bb4
+  bb1:
+    return
+  bb2:
+    _7 = discriminant(_1)
+    _8 = _7 == 0
+    branch _8 -> bb9, bb8
+  bb3:
+    _0 = 0
+    goto bb1
+  bb4:
+    _5 = discriminant(_1)
+    _6 = _5 == 1
+    branch _6 -> bb7, bb2
+  bb5:
+    _4 = _1.v0.0 == 1
+    branch _4 -> bb6, bb4
+  bb6:
+    goto bb3
+  bb7:
+    goto bb3
+  bb8:
+    _0 = 2
+    goto bb1
+  bb9:
+    _9 = _1.v0.0
+    _11 = _9
+    _10 = _11 > 5
+    branch _10 -> bb10, bb8
+  bb10:
+    _0 = _9
+    goto bb1
+  bb11:
+    unreachable
+}
+";
+        assert_eq!(got, expected);
+    }
+
     #[test]
     fn tuples_and_projections() {
         let got = pretty(
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index 9c2bbad..e0ed5f4 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -137,6 +137,16 @@ impl Validator<'_> {
                 }
                 Ok(*ty)
             }
+            Rvalue::Discriminant(place) => {
+                let ty = self.place_ty(place)?;
+                match self.m.tcx.adt_of(ty) {
+                    Some((_, def)) if def.is_enum() => Ok(Ty::U32),
+                    _ => Err(format!(
+                        "discriminant of `{}`, which is not an enum",
+                        self.ty_name(ty)
+                    )),
+                }
+            }
             Rvalue::Variant(ty, v, ops) => {
                 let Some(fields) = variant_field_tys(&self.m.tcx, *ty, *v) else {
                     return Err(format!("`{}` has no variant {v}", self.ty_name(*ty)));
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index ae639ac..61665ef 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -528,6 +528,14 @@ impl Checker<'_> {
                         }
                     };
                     self.bind_pat(*pat, local_ty, *mutable);
+                    if local_ty != Ty::ERROR && !self.irrefutable(*pat) {
+                        let span = self.m.pat(*pat).span;
+                        self.err(
+                            Diagnostic::error("E0403", "refutable pattern in `let`")
+                                .primary(span, "this pattern doesn't match every value")
+                                .hint("use `if let` or `match` to handle the other cases"),
+                        );
+                    }
                 }
                 Stmt::Expr(e) => {
                     if self.expr(*e) == Ty::NEVER {
@@ -544,42 +552,6 @@ impl Checker<'_> {
         self.scopes.pop();
         ty
     }
-
-    /// Checks an irrefutable pattern against `ty` and brings its bindings
-    /// into the innermost scope.
-    pub(crate) fn bind_pat(&mut self, p: PatId, ty: Ty, mutable: bool) {
-        self.t.pat_ty[p.0 as usize] = ty;
-        match &self.m.pat(p).kind {
-            PatKind::Wild => {}
-            PatKind::Binding(name) => {
-                let local = self.new_local(*name, ty, mutable);
-                self.t.pat_local.insert(p, local);
-                self.scopes.last_mut().unwrap().insert(name.sym, local);
-            }
-            PatKind::Tuple(elems) => {
-                let elem_tys = match self.t.tcx.tuple_elems(ty) {
-                    Some(tys) if tys.len() == elems.len() => tys.to_vec(),
-                    _ => {
-                        if !matches!(ty, Ty::ERROR | Ty::NEVER) {
-                            let msg = format!(
-                                "expected `{}`, found a tuple pattern with {} element(s)",
-                                self.ty_name(ty),
-                                elems.len()
-                            );
-                            let span = self.m.pat(p).span;
-                            self.err(
-                                Diagnostic::error("E0202", "mismatched types").primary(span, msg),
-                            );
-                        }
-                        vec![Ty::ERROR; elems.len()]
-                    }
-                };
-                for (sub, sub_ty) in elems.iter().zip(elem_tys) {
-                    self.bind_pat(*sub, sub_ty, mutable);
-                }
-            }
-        }
-    }
 }
 
 /// The built-in scalar types by name. `int` and `uint` are other names for
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index 26f1b3b..a34d86c 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -129,24 +129,13 @@ impl Checker<'_> {
             ExprKind::If(cond, then, els) => {
                 self.expect(*cond, Ty::BOOL);
                 let then_ty = self.block(then, expected);
-                match els {
-                    Some(els) => {
-                        let hint = if then_ty == Ty::NEVER {
-                            expected
-                        } else {
-                            Some(then_ty)
-                        };
-                        let else_ty = self.expr_with(*els, hint);
-                        let span = self.span(*els);
-                        self.join(then_ty, else_ty, span)
-                    }
-                    None => {
-                        let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
-                        self.coerce(then_ty, Ty::UNIT, span);
-                        Ty::UNIT
-                    }
-                }
+                self.if_else_ty(then, then_ty, *els, expected)
             }
+            ExprKind::IfLet(pat, scrut, then, els) => {
+                self.if_let(*pat, *scrut, then, *els, expected)
+            }
+            ExprKind::WhileLet(pat, scrut, body) => self.while_let(*pat, *scrut, body),
+            ExprKind::Match(scrut, arms) => self.match_expr(*scrut, arms, expected),
             ExprKind::While(cond, body) => {
                 self.expect(*cond, Ty::BOOL);
                 self.loops.push(LoopCx {
@@ -197,6 +186,35 @@ impl Checker<'_> {
         }
     }
 
+    /// The type of an `if` (or `if let`) whose then-block has type
+    /// `then_ty`: both branches must agree, and without `else` the
+    /// then-block must be `()`.
+    pub(crate) fn if_else_ty(
+        &mut self,
+        then: &Block,
+        then_ty: Ty,
+        els: Option<ExprId>,
+        expected: Option<Ty>,
+    ) -> Ty {
+        match els {
+            Some(els) => {
+                let hint = if then_ty == Ty::NEVER {
+                    expected
+                } else {
+                    Some(then_ty)
+                };
+                let else_ty = self.expr_with(els, hint);
+                let span = self.span(els);
+                self.join(then_ty, else_ty, span)
+            }
+            None => {
+                let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
+                self.coerce(then_ty, Ty::UNIT, span);
+                Ty::UNIT
+            }
+        }
+    }
+
     // ----- literals ------------------------------------------------------
 
     /// An integer literal with value `value` (already negated for `-5`).
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 49fa656..3653f81 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -4,6 +4,7 @@
 mod check;
 mod expr;
 pub mod format;
+mod pat;
 mod tables;
 mod ty;
 
```

Create `crates/ferro_sema/src/pat.rs`:

```rust
//! Patterns: checking them against a type, their bindings, and the
//! expressions built on them (`match`, `if let`, `while let`).

use std::collections::HashMap;

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::{Checker, LoopCx, LoopKind};
use crate::{LocalId, Ty, TyKind};

/// How a binding captures the value it matches. Matching a structural
/// pattern against a reference looks through the reference, and bindings
/// below it then borrow non-Copy values instead of copying them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BindMode {
    Value,
    /// Through a `&` (`false`) or `&mut` (`true`) reference.
    Ref(bool),
}

/// The bindings a pattern introduces, in order.
#[derive(Default)]
struct Bindings {
    list: Vec<(Symbol, LocalId, Span)>,
    /// While checking the second and later alternatives of an or-pattern:
    /// the locals of the first alternative, reused for the same names.
    reuse: HashMap<Symbol, LocalId>,
}

impl Checker<'_> {
    /// Checks `p` against `ty` and brings its bindings into the innermost
    /// scope. `mutable` makes every binding mutable (`var`).
    pub(crate) fn bind_pat(&mut self, p: PatId, ty: Ty, mutable: bool) {
        let mut b = Bindings::default();
        self.pat(p, ty, BindMode::Value, mutable, &mut b);
        let scope = self.scopes.last_mut().unwrap();
        for (sym, local, _) in b.list {
            scope.insert(sym, local);
        }
    }

    fn pat(&mut self, p: PatId, ty: Ty, mode: BindMode, mutable: bool, b: &mut Bindings) {
        let span = self.m.pat(p).span;
        let kind = &self.m.pat(p).kind;
        // A bare name is a unit variant if the (dereferenced) type is an
        // enum with a variant of that name.
        let unit_variant = match kind {
            PatKind::Binding(name) => self.variant_of(self.t.tcx.auto_deref(ty), name.sym),
            _ => None,
        };
        let structural =
            !matches!(kind, PatKind::Wild | PatKind::Binding(_)) || unit_variant.is_some();
        let (ty, mode) = if structural {
            self.peel_refs(ty, mode)
        } else {
            (ty, mode)
        };
        self.t.pat_ty[p.0 as usize] = ty;
        if ty == Ty::ERROR {
            // Still bind names (as errors) so uses don't cascade into E0201.
            self.bind_names_as_error(p, mutable, b);
            return;
        }
        match kind {
            PatKind::Wild => {}
            PatKind::Binding(name) => match unit_variant {
                Some(vi) => self.variant_pat(p, ty, vi, None, span, mode, mutable, b),
                None => {
                    // A name that is a variant of another enum is almost
                    // certainly not meant as a catch-all binding.
                    if let Some(def) = self
                        .t
                        .tcx
                        .adts
                        .iter()
                        .find(|d| d.variant_index(name.sym).is_some())
                    {
                        let what = format!("variant `{}.{}`", def.name, self.name(name.sym));
                        self.pat_mismatch(span, ty, &what);
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    }
                    self.binding(p, *name, ty, mode, mutable, b)
                }
            },
            PatKind::Tuple(elems) => {
                let elem_tys = match self.t.tcx.tuple_elems(ty) {
                    Some(tys) if tys.len() == elems.len() => tys.to_vec(),
                    _ => {
                        self.pat_mismatch(
                            span,
                            ty,
                            &format!("a tuple pattern with {} element(s)", elems.len()),
                        );
                        vec![Ty::ERROR; elems.len()]
                    }
                };
                for (sub, sub_ty) in elems.iter().zip(elem_tys) {
                    self.pat(*sub, sub_ty, mode, mutable, b);
                }
            }
            PatKind::Lit(lit) => self.lit_pat(*lit, ty, span),
            PatKind::Range(lo, hi) => {
                if matches!(lo, PatLit::Bool(_)) || matches!(hi, PatLit::Bool(_)) {
                    self.err(
                        Diagnostic::error("E0407", "invalid range pattern")
                            .primary(span, "range bounds must be integers or `char`s"),
                    );
                    return;
                }
                self.lit_pat(*lo, ty, span);
                self.lit_pat(*hi, ty, span);
                if let (Some(l), Some(h)) = (lit_value(*lo), lit_value(*hi))
                    && l > h
                {
                    self.err(
                        Diagnostic::error("E0407", "this range pattern is empty")
                            .primary(span, "the lower bound is greater than the upper bound"),
                    );
                }
            }
            PatKind::Variant {
                enum_name,
                name,
                args,
            } => {
                if let Some(enum_name) = enum_name {
                    let Some(named) = self.type_named(*enum_name) else {
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    };
                    if named != ty {
                        let what = format!("a pattern of type `{}`", self.ty_name(named));
                        self.pat_mismatch(span, ty, &what);
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    }
                }
                let Some(vi) = self.variant_of(ty, name.sym) else {
                    if self.t.tcx.adt_of(ty).is_some_and(|(_, d)| d.is_enum()) {
                        let msg = format!(
                            "no variant named `{}` in enum `{}`",
                            self.name(name.sym),
                            self.ty_name(ty)
                        );
                        self.err(
                            Diagnostic::error("E0234", msg).primary(name.span, "unknown variant"),
                        );
                    } else {
                        self.pat_mismatch(span, ty, "a variant pattern");
                    }
                    self.bind_names_as_error(p, mutable, b);
                    return;
                };
                self.variant_pat(p, ty, vi, args.as_deref(), name.span, mode, mutable, b);
            }
            PatKind::Struct { name, fields, rest } => {
                self.struct_pat(p, ty, *name, fields, *rest, mode, mutable, b);
            }
            PatKind::Or(alts) => self.or_pat(alts, ty, mode, mutable, b),
        }
    }

    /// Strips references from `ty`, adjusting the binding mode: through a
    /// `&`, bindings borrow immutably even below a `&mut`.
    fn peel_refs(&self, mut ty: Ty, mut mode: BindMode) -> (Ty, BindMode) {
        while let TyKind::Ref(m, inner) = *self.t.tcx.kind(ty) {
            mode = match mode {
                BindMode::Value => BindMode::Ref(m),
                BindMode::Ref(prev) => BindMode::Ref(prev && m),
            };
            ty = inner;
        }
        (ty, mode)
    }

    /// The index of variant `sym` if `ty` is an enum that has one.
    fn variant_of(&self, ty: Ty, sym: Symbol) -> Option<u32> {
        let (_, def) = self.t.tcx.adt_of(ty)?;
        def.variant_index(sym).map(|i| i as u32)
    }

    /// The user type called `name` (or `Self`), reporting E0204 if unknown.
    fn type_named(&mut self, name: Ident) -> Option<Ty> {
        let ty = if self.name(name.sym) == "Self" {
            self.self_ty
        } else {
            self.type_by_name.get(&name.sym).copied()
        };
        if ty.is_none() {
            let msg = format!("cannot find type `{}` in this scope", self.name(name.sym));
            self.err(Diagnostic::error("E0204", msg).primary(name.span, "not found"));
        }
        ty.filter(|t| *t != Ty::ERROR)
    }

    fn pat_mismatch(&mut self, span: Span, expected: Ty, found: &str) {
        if matches!(expected, Ty::ERROR | Ty::NEVER) {
            return;
        }
        let msg = format!("expected `{}`, found {found}", self.ty_name(expected));
        self.err(Diagnostic::error("E0202", "mismatched types").primary(span, msg));
    }

    fn lit_pat(&mut self, lit: PatLit, ty: Ty, span: Span) {
        match lit {
            PatLit::Int(v) if self.t.tcx.is_int(ty) => {
                let it = self.t.tcx.int_ty(ty).unwrap();
                if v < it.min() || v > it.max() {
                    let msg = format!("integer literal is out of range for `{}`", it.name());
                    let label = format!(
                        "the range of `{}` is {}..={}",
                        it.name(),
                        it.min(),
                        it.max()
                    );
                    self.err(Diagnostic::error("E0205", msg).primary(span, label));
                }
            }
            PatLit::Char(_) if ty == Ty::CHAR => {}
            PatLit::Bool(_) if ty == Ty::BOOL => {}
            PatLit::Int(_) => self.pat_mismatch(span, ty, "an integer literal"),
            PatLit::Char(_) => self.pat_mismatch(span, ty, "a `char` literal"),
            PatLit::Bool(_) => self.pat_mismatch(span, ty, "a `bool` literal"),
        }
    }

    fn binding(
        &mut self,
        p: PatId,
        name: Ident,
        ty: Ty,
        mode: BindMode,
        mutable: bool,
        b: &mut Bindings,
    ) {
        let local_ty = match mode {
            BindMode::Ref(m) if !self.t.tcx.is_copy(ty) => self.t.tcx.intern(TyKind::Ref(m, ty)),
            _ => ty,
        };
        self.t.pat_ty[p.0 as usize] = local_ty;
        if let Some(&(_, _, first)) = b.list.iter().find(|(s, _, _)| *s == name.sym) {
            let msg = format!(
                "`{}` is bound more than once in the same pattern",
                self.name(name.sym)
            );
            self.err(
                Diagnostic::error("E0406", msg)
                    .primary(name.span, "bound again here")
                    .secondary(first, "first bound here"),
            );
            return;
        }
        let local = match b.reuse.get(&name.sym) {
            Some(&local) => {
                let first_ty = self.t.local(local).ty;
                if first_ty != local_ty && !matches!(first_ty, Ty::ERROR) && local_ty != Ty::ERROR {
                    let msg = format!(
                        "`{}` has type `{}` here but `{}` in the first alternative",
                        self.name(name.sym),
                        self.ty_name(local_ty),
                        self.ty_name(first_ty)
                    );
                    self.err(
                        Diagnostic::error("E0202", "mismatched types").primary(name.span, msg),
                    );
                }
                local
            }
            None => self.new_local(name, local_ty, mutable),
        };
        self.t.pat_local.insert(p, local);
        b.list.push((name.sym, local, name.span));
    }

    /// Binds every name in `p` with the error type, so that later uses of
    /// the names don't report E0201.
    fn bind_names_as_error(&mut self, p: PatId, mutable: bool, b: &mut Bindings) {
        let subs: Vec<PatId> = match &self.m.pat(p).kind {
            PatKind::Binding(name) => {
                let name = *name;
                if !b.list.iter().any(|(s, _, _)| *s == name.sym) {
                    let local = match b.reuse.get(&name.sym) {
                        Some(&l) => l,
                        None => self.new_local(name, Ty::ERROR, mutable),
                    };
                    self.t.pat_local.insert(p, local);
                    b.list.push((name.sym, local, name.span));
                }
                vec![]
            }
            PatKind::Tuple(elems) => elems.clone(),
            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
            PatKind::Or(alts) => alts[..1].to_vec(),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
        };
        for sub in subs {
            self.t.pat_ty[sub.0 as usize] = Ty::ERROR;
            self.bind_names_as_error(sub, mutable, b);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn variant_pat(
        &mut self,
        p: PatId,
        ty: Ty,
        vi: u32,
        args: Option<&[PatId]>,
        name_span: Span,
        mode: BindMode,
        mutable: bool,
        b: &mut Bindings,
    ) {
        self.t.pat_variant.insert(p, vi);
        let def = self.t.tcx.adt_of(ty).unwrap().1;
        let variant = &def.variants()[vi as usize];
        let field_tys: Vec<Ty> = variant.fields.iter().map(|f| f.ty).collect();
        let args = args.unwrap_or(&[]);
        if args.len() != field_tys.len() {
            let msg = format!(
                "variant `{}.{}` has {} field(s), but the pattern has {}",
                def.name,
                variant.name,
                field_tys.len(),
                args.len()
            );
            self.err(Diagnostic::error("E0405", msg).primary(name_span, ""));
        }
        for (i, sub) in args.iter().enumerate() {
            let sub_ty = field_tys.get(i).copied().unwrap_or(Ty::ERROR);
            self.pat(*sub, sub_ty, mode, mutable, b);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn struct_pat(
        &mut self,
        p: PatId,
        ty: Ty,
        name: Ident,
        fields: &[FieldPat],
        rest: bool,
        mode: BindMode,
        mutable: bool,
        b: &mut Bindings,
    ) {
        let span = self.m.pat(p).span;
        let named = self.type_named(name);
        let def = match named.and_then(|t| self.t.tcx.adt_of(t)) {
            Some((_, def)) if named == Some(ty) && !def.is_enum() => def.clone(),
            _ => {
                if let Some(named) = named {
                    let what = format!("a pattern of type `{}`", self.ty_name(named));
                    self.pat_mismatch(span, ty, &what);
                }
                self.bind_names_as_error(p, mutable, b);
                return;
            }
        };
        let mut seen: Vec<(Symbol, Span)> = vec![];
        for f in fields {
            let Some(i) = def.field_index(f.name.sym) else {
                let msg = format!(
                    "struct `{}` has no field named `{}`",
                    def.name,
                    self.name(f.name.sym)
                );
                self.err(Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field"));
                self.t.pat_ty[f.pat.0 as usize] = Ty::ERROR;
                self.bind_names_as_error(f.pat, mutable, b);
                continue;
            };
            if let Some(&(_, first)) = seen.iter().find(|(s, _)| *s == f.name.sym) {
                let msg = format!(
                    "field `{}` is matched more than once",
                    self.name(f.name.sym)
                );
                self.err(
                    Diagnostic::error("E0223", msg)
                        .primary(f.name.span, "used again here")
                        .secondary(first, "first used here"),
                );
                continue;
            }
            seen.push((f.name.sym, f.name.span));
            self.pat(f.pat, def.fields()[i].ty, mode, mutable, b);
        }
        if !rest {
            let missing: Vec<String> = def
                .fields()
                .iter()
                .filter(|fd| !seen.iter().any(|(s, _)| *s == fd.sym))
                .map(|fd| format!("`{}`", fd.name))
                .collect();
            if !missing.is_empty() {
                let msg = format!("pattern does not mention field(s) {}", missing.join(", "));
                self.err(
                    Diagnostic::error("E0221", msg)
                        .primary(span, "")
                        .hint("add `..` at the end to ignore the other fields"),
                );
            }
        }
    }

    /// `p | q | ...`: every alternative must bind the same names, with the
    /// same types (E0404, E0202). The names map to the same locals.
    fn or_pat(&mut self, alts: &[PatId], ty: Ty, mode: BindMode, mutable: bool, b: &mut Bindings) {
        let mut first = Bindings {
            list: vec![],
            reuse: b.reuse.clone(),
        };
        self.pat(alts[0], ty, mode, mutable, &mut first);
        let reuse: HashMap<Symbol, LocalId> = first
            .list
            .iter()
            .map(|(s, l, _)| (*s, *l))
            .chain(b.reuse.iter().map(|(s, l)| (*s, *l)))
            .collect();
        for &alt in &alts[1..] {
            let mut other = Bindings {
                list: vec![],
                reuse: reuse.clone(),
            };
            self.pat(alt, ty, mode, mutable, &mut other);
            let alt_span = self.m.pat(alt).span;
            for (sym, _, span) in &first.list {
                if !other.list.iter().any(|(s, _, _)| s == sym) {
                    self.missing_in_alt(*sym, alt_span, *span);
                }
            }
            for (sym, _, span) in &other.list {
                if !first.list.iter().any(|(s, _, _)| s == sym) {
                    let first_span = self.m.pat(alts[0]).span;
                    self.missing_in_alt(*sym, first_span, *span);
                }
            }
        }
        for (sym, local, span) in first.list {
            if let Some(&(_, _, prev)) = b.list.iter().find(|(s, _, _)| *s == sym) {
                let msg = format!(
                    "`{}` is bound more than once in the same pattern",
                    self.name(sym)
                );
                self.err(
                    Diagnostic::error("E0406", msg)
                        .primary(span, "bound again here")
                        .secondary(prev, "first bound here"),
                );
                continue;
            }
            b.list.push((sym, local, span));
        }
    }

    fn missing_in_alt(&mut self, sym: Symbol, alt_span: Span, bound_at: Span) {
        let msg = format!(
            "variable `{}` is not bound in all alternatives",
            self.name(sym)
        );
        self.err(
            Diagnostic::error("E0404", msg)
                .primary(alt_span, "this alternative doesn't bind it")
                .secondary(bound_at, "bound here"),
        );
    }

    // ----- expressions ---------------------------------------------------

    pub(crate) fn match_expr(&mut self, scrut: ExprId, arms: &[Arm], expected: Option<Ty>) -> Ty {
        let scrut_ty = self.expr(scrut);
        let mut result = Ty::NEVER;
        for arm in arms {
            self.scopes.push(HashMap::new());
            self.bind_pat(arm.pat, scrut_ty, false);
            if let Some(g) = arm.guard {
                self.expect(g, Ty::BOOL);
            }
            let hint = if matches!(result, Ty::NEVER | Ty::ERROR) {
                expected
            } else {
                Some(result)
            };
            let ty = self.expr_with(arm.body, hint);
            let span = self.span(arm.body);
            result = self.join(result, ty, span);
            self.scopes.pop();
        }
        result
    }

    pub(crate) fn if_let(
        &mut self,
        pat: PatId,
        scrut: ExprId,
        then: &Block,
        els: Option<ExprId>,
        expected: Option<Ty>,
    ) -> Ty {
        let scrut_ty = self.expr(scrut);
        self.scopes.push(HashMap::new());
        self.bind_pat(pat, scrut_ty, false);
        let then_ty = self.block(then, expected);
        self.scopes.pop();
        self.if_else_ty(then, then_ty, els, expected)
    }

    pub(crate) fn while_let(&mut self, pat: PatId, scrut: ExprId, body: &Block) -> Ty {
        let scrut_ty = self.expr(scrut);
        self.scopes.push(HashMap::new());
        self.bind_pat(pat, scrut_ty, false);
        self.loops.push(LoopCx {
            kind: LoopKind::While,
            break_ty: None,
            expected: None,
        });
        let ty = self.block(body, Some(Ty::UNIT));
        self.loops.pop();
        self.scopes.pop();
        self.coerce(ty, Ty::UNIT, body.span);
        Ty::UNIT
    }
}

impl Checker<'_> {
    /// True if `p` matches every value of its type. Used for `let`, whose
    /// pattern can't fail (E0403).
    pub(crate) fn irrefutable(&self, p: PatId) -> bool {
        match &self.m.pat(p).kind {
            PatKind::Wild => true,
            PatKind::Binding(_) | PatKind::Variant { .. } => match self.t.pat_variant.get(&p) {
                None => true,
                Some(_) => {
                    let ty = self.t.pat_ty(p);
                    let single = self
                        .t
                        .tcx
                        .adt_of(ty)
                        .is_some_and(|(_, d)| d.variants().len() == 1);
                    let args_ok = match &self.m.pat(p).kind {
                        PatKind::Variant {
                            args: Some(args), ..
                        } => args.iter().all(|a| self.irrefutable(*a)),
                        _ => true,
                    };
                    single && args_ok
                }
            },
            PatKind::Tuple(elems) => elems.iter().all(|e| self.irrefutable(*e)),
            PatKind::Struct { fields, .. } => fields.iter().all(|f| self.irrefutable(f.pat)),
            PatKind::Or(alts) => alts.iter().any(|a| self.irrefutable(*a)),
            PatKind::Lit(_) | PatKind::Range(..) => false,
        }
    }
}

/// The value of an integer or `char` literal, for range checks.
pub(crate) fn lit_value(l: PatLit) -> Option<i128> {
    match l {
        PatLit::Int(v) => Some(v),
        PatLit::Char(c) => Some(c as i128),
        PatLit::Bool(_) => None,
    }
}
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index 4ecd624..c401730 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -111,6 +111,9 @@ pub struct Tables {
     pub variant: HashMap<ExprId, (Ty, u32)>,
     /// Type of every pattern, indexed by `PatId`.
     pub pat_ty: Vec<Ty>,
+    /// The variant matched by each variant pattern (including a bare name
+    /// that resolved to a unit variant).
+    pub pat_variant: HashMap<PatId, u32>,
     /// The local introduced by each binding pattern.
     pub pat_local: HashMap<PatId, LocalId>,
     /// Parsed format string of each `print`/`println`/`eprintln` call, keyed by the call.
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index 0e42e47..f78ea50 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -314,6 +314,22 @@ impl TyCtx {
         }
     }
 
+    /// True for types whose values are copied rather than moved: scalars,
+    /// `()`, and tuples made only of such types.
+    pub fn is_copy(&self, ty: Ty) -> bool {
+        match self.kind(ty) {
+            TyKind::Int(_)
+            | TyKind::Float(_)
+            | TyKind::Bool
+            | TyKind::Char
+            | TyKind::Unit
+            | TyKind::Never
+            | TyKind::Error => true,
+            TyKind::Tuple(elems) => elems.iter().all(|t| self.is_copy(*t)),
+            TyKind::Adt(_) | TyKind::Ref(..) => false,
+        }
+    }
+
     pub fn is_int(&self, ty: Ty) -> bool {
         self.int_ty(ty).is_some()
     }
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index f402eb2..f16b3d1 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -181,6 +181,49 @@ pub enum PatKind {
     Binding(Ident),
     /// `(p, q)`; `(p,)` is a one-element tuple pattern.
     Tuple(Vec<PatId>),
+    /// `1`, `-1`, `'a'`, `true`
+    Lit(PatLit),
+    /// `lo..=hi`, inclusive at both ends.
+    Range(PatLit, PatLit),
+    /// `V(p, ...)`, `E.V(p, ...)` or `E.V` (`args` is `None` without
+    /// parentheses). A bare `V` parses as a `Binding`; the type checker
+    /// decides whether it names a unit variant.
+    Variant {
+        enum_name: Option<Ident>,
+        name: Ident,
+        args: Option<Vec<PatId>>,
+    },
+    /// `Name { f: p, g, .. }`; the shorthand `g` is stored as `g: g`.
+    /// `rest` is true when `..` ends the field list.
+    Struct {
+        name: Ident,
+        fields: Vec<FieldPat>,
+        rest: bool,
+    },
+    /// `p | q | ...`
+    Or(Vec<PatId>),
+}
+
+/// A literal in a pattern. Integer literals carry their sign.
+#[derive(Clone, Copy, Debug, PartialEq)]
+pub enum PatLit {
+    Int(i128),
+    Char(char),
+    Bool(bool),
+}
+
+#[derive(Debug)]
+pub struct FieldPat {
+    pub name: Ident,
+    pub pat: PatId,
+}
+
+/// `pat if guard => body` in a `match`.
+#[derive(Debug)]
+pub struct Arm {
+    pub pat: PatId,
+    pub guard: Option<ExprId>,
+    pub body: ExprId,
 }
 
 #[derive(Debug)]
@@ -216,7 +259,13 @@ pub enum ExprKind {
     TupleField(ExprId, u32, Span),
     /// `if cond { then } else <else>` where `else` is a `Block` or `If` expr.
     If(ExprId, Block, Option<ExprId>),
+    /// `if let pat = scrutinee { then } else <else>`
+    IfLet(PatId, ExprId, Block, Option<ExprId>),
     While(ExprId, Block),
+    /// `while let pat = scrutinee { body }`
+    WhileLet(PatId, ExprId, Block),
+    /// `match scrutinee { arms }`
+    Match(ExprId, Vec<Arm>),
     Loop(Block),
     Block(Block),
     Break(Option<ExprId>),
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index 1d0dea5..044192f 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -147,6 +147,44 @@ impl Dumper<'_> {
                 parts.extend(elems.iter().map(|p| self.pat(*p)));
                 format!("({})", parts.join(" "))
             }
+            PatKind::Lit(l) => lit(*l),
+            PatKind::Range(lo, hi) => format!("{}..={}", lit(*lo), lit(*hi)),
+            PatKind::Variant {
+                enum_name,
+                name,
+                args,
+            } => {
+                let mut head = String::new();
+                if let Some(e) = enum_name {
+                    head = format!("{}.", self.name(e.sym));
+                }
+                head.push_str(self.name(name.sym));
+                match args {
+                    None => head,
+                    Some(args) => {
+                        let mut parts = vec![head];
+                        parts.extend(args.iter().map(|p| self.pat(*p)));
+                        format!("({})", parts.join(" "))
+                    }
+                }
+            }
+            PatKind::Struct { name, fields, rest } => {
+                let mut parts = vec![format!("struct {}", self.name(name.sym))];
+                parts.extend(
+                    fields
+                        .iter()
+                        .map(|f| format!("({} {})", self.name(f.name.sym), self.pat(f.pat))),
+                );
+                if *rest {
+                    parts.push("..".to_string());
+                }
+                format!("({})", parts.join(" "))
+            }
+            PatKind::Or(alts) => {
+                let mut parts = vec!["|".to_string()];
+                parts.extend(alts.iter().map(|p| self.pat(*p)));
+                format!("({})", parts.join(" "))
+            }
         }
     }
 
@@ -208,6 +246,39 @@ impl Dumper<'_> {
                 ),
                 None => format!("(if {} {})", self.expr(*c), self.block(then)),
             },
+            ExprKind::IfLet(p, scrut, then, els) => {
+                let head = format!(
+                    "if-let {} {} {}",
+                    self.pat(*p),
+                    self.expr(*scrut),
+                    self.block(then)
+                );
+                match els {
+                    Some(e) => format!("({head} {})", self.expr(*e)),
+                    None => format!("({head})"),
+                }
+            }
+            ExprKind::WhileLet(p, scrut, body) => format!(
+                "(while-let {} {} {})",
+                self.pat(*p),
+                self.expr(*scrut),
+                self.block(body)
+            ),
+            ExprKind::Match(scrut, arms) => {
+                let mut parts = vec![format!("match {}", self.expr(*scrut))];
+                for arm in arms {
+                    let guard = arm
+                        .guard
+                        .map(|g| format!(" if {}", self.expr(g)))
+                        .unwrap_or_default();
+                    parts.push(format!(
+                        "({}{guard} => {})",
+                        self.pat(arm.pat),
+                        self.expr(arm.body)
+                    ));
+                }
+                format!("({})", parts.join(" "))
+            }
             ExprKind::While(c, body) => format!("(while {} {})", self.expr(*c), self.block(body)),
             ExprKind::Loop(body) => format!("(loop {})", self.block(body)),
             ExprKind::Block(b) => self.block(b),
@@ -224,3 +295,11 @@ impl Dumper<'_> {
         }
     }
 }
+
+fn lit(l: PatLit) -> String {
+    match l {
+        PatLit::Int(v) => v.to_string(),
+        PatLit::Char(c) => format!("{c:?}"),
+        PatLit::Bool(b) => b.to_string(),
+    }
+}
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index a20e144..8e50367 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -66,6 +66,11 @@ impl Parser<'_> {
         self.tokens[self.pos].span
     }
 
+    /// The span of the last token consumed.
+    fn prev_span(&self) -> Span {
+        self.tokens[self.pos.saturating_sub(1)].span
+    }
+
     fn bump(&mut self) -> Token {
         let tok = self.tokens[self.pos].clone();
         if tok.kind != TokenKind::Eof {
@@ -568,7 +573,27 @@ impl Parser<'_> {
         Some((items, trailing_comma, end))
     }
 
+    /// A pattern, including `p | q` alternatives.
     fn parse_pattern(&mut self) -> Option<PatId> {
+        let first = self.parse_pattern_alt()?;
+        if !self.at(&TokenKind::Pipe) {
+            return Some(first);
+        }
+        let mut alts = vec![first];
+        while self.eat(&TokenKind::Pipe) {
+            self.skip_newlines();
+            alts.push(self.parse_pattern_alt()?);
+        }
+        let span = self
+            .module
+            .pat(first)
+            .span
+            .to(self.module.pat(*alts.last().unwrap()).span);
+        Some(self.module.alloc_pat(PatKind::Or(alts), span))
+    }
+
+    /// One alternative of a pattern (no top-level `|`).
+    fn parse_pattern_alt(&mut self) -> Option<PatId> {
         let span = self.peek_span();
         match *self.peek() {
             TokenKind::LParen => {
@@ -578,14 +603,20 @@ impl Parser<'_> {
                 }
                 Some(self.module.alloc_pat(PatKind::Tuple(elems), span.to(end)))
             }
-            TokenKind::Ident(sym) => {
-                self.bump();
-                let kind = if sym == self.underscore {
-                    PatKind::Wild
-                } else {
-                    PatKind::Binding(Ident { sym, span })
-                };
-                Some(self.module.alloc_pat(kind, span))
+            TokenKind::Ident(_) | TokenKind::SelfType => self.parse_named_pattern(),
+            TokenKind::Int(_)
+            | TokenKind::Minus
+            | TokenKind::Char(_)
+            | TokenKind::True
+            | TokenKind::False => {
+                let lo = self.parse_pat_lit()?;
+                if !self.eat(&TokenKind::DotDotEq) {
+                    let span = span.to(self.prev_span());
+                    return Some(self.module.alloc_pat(PatKind::Lit(lo), span));
+                }
+                let hi = self.parse_pat_lit()?;
+                let span = span.to(self.prev_span());
+                Some(self.module.alloc_pat(PatKind::Range(lo, hi), span))
             }
             _ => {
                 self.error_expected("a pattern");
@@ -594,6 +625,183 @@ impl Parser<'_> {
         }
     }
 
+    /// `-1`, `'a'`, `true` in a pattern.
+    fn parse_pat_lit(&mut self) -> Option<PatLit> {
+        let negative = self.eat(&TokenKind::Minus);
+        let lit = match *self.peek() {
+            TokenKind::Int(v) => PatLit::Int(if negative { -(v as i128) } else { v as i128 }),
+            TokenKind::Char(c) if !negative => PatLit::Char(c),
+            TokenKind::True if !negative => PatLit::Bool(true),
+            TokenKind::False if !negative => PatLit::Bool(false),
+            _ => {
+                let what = if negative {
+                    "an integer literal"
+                } else {
+                    "an integer, character or `bool` literal"
+                };
+                self.error_expected(what);
+                return None;
+            }
+        };
+        self.bump();
+        Some(lit)
+    }
+
+    /// Patterns that start with a name: `_`, `x`, `V(..)`, `E.V`, `E.V(..)`
+    /// and `S { .. }`.
+    fn parse_named_pattern(&mut self) -> Option<PatId> {
+        let first = self.pattern_name()?;
+        if first.sym == self.underscore {
+            return Some(self.module.alloc_pat(PatKind::Wild, first.span));
+        }
+        match self.peek() {
+            TokenKind::LParen => {
+                let (args, _, end) = self.parse_parenthesized(Self::parse_pattern)?;
+                let kind = PatKind::Variant {
+                    enum_name: None,
+                    name: first,
+                    args: Some(args),
+                };
+                Some(self.module.alloc_pat(kind, first.span.to(end)))
+            }
+            TokenKind::Dot => {
+                self.bump();
+                let name = self.expect_ident("a variant name")?;
+                let (args, end) = if self.at(&TokenKind::LParen) {
+                    let (args, _, end) = self.parse_parenthesized(Self::parse_pattern)?;
+                    (Some(args), end)
+                } else {
+                    (None, name.span)
+                };
+                let kind = PatKind::Variant {
+                    enum_name: Some(first),
+                    name,
+                    args,
+                };
+                Some(self.module.alloc_pat(kind, first.span.to(end)))
+            }
+            TokenKind::LBrace => self.parse_struct_pattern(first),
+            _ => Some(self.module.alloc_pat(PatKind::Binding(first), first.span)),
+        }
+    }
+
+    /// An identifier, or `Self` as a type name, at the start of a pattern.
+    fn pattern_name(&mut self) -> Option<Ident> {
+        if self.at(&TokenKind::SelfType) {
+            let span = self.bump().span;
+            return Some(Ident {
+                sym: self.self_type,
+                span,
+            });
+        }
+        self.expect_ident("a pattern")
+    }
+
+    /// `Name { f: p, g, .. }` after `Name`.
+    fn parse_struct_pattern(&mut self, name: Ident) -> Option<PatId> {
+        self.expect(TokenKind::LBrace)?;
+        let mut fields = vec![];
+        let mut rest = false;
+        loop {
+            self.skip_newlines();
+            if self.at(&TokenKind::RBrace) {
+                break;
+            }
+            if self.eat(&TokenKind::DotDot) {
+                rest = true;
+                self.skip_newlines();
+                break;
+            }
+            let field = self.expect_ident("a field name")?;
+            let pat = if self.eat(&TokenKind::Colon) {
+                self.parse_pattern()?
+            } else {
+                self.module.alloc_pat(PatKind::Binding(field), field.span)
+            };
+            fields.push(FieldPat { name: field, pat });
+            self.skip_newlines();
+            if !self.eat(&TokenKind::Comma) {
+                break;
+            }
+        }
+        let end = self.expect(TokenKind::RBrace)?;
+        let kind = PatKind::Struct { name, fields, rest };
+        Some(self.module.alloc_pat(kind, name.span.to(end)))
+    }
+
+    /// `match scrutinee { pat [if guard] => body ... }`; arms are separated
+    /// by newlines or commas.
+    fn parse_match(&mut self) -> Option<ExprId> {
+        let start = self.bump().span; // match
+        let scrut = self.parse_cond()?;
+        self.expect(TokenKind::LBrace)?;
+        let arms = self.with_struct_lits(true, |p| {
+            let mut arms = vec![];
+            loop {
+                while p.eat(&TokenKind::Newline) || p.eat(&TokenKind::Comma) {}
+                if p.at(&TokenKind::RBrace) {
+                    break;
+                }
+                let Some(arm) = p.parse_arm() else {
+                    // Skip the rest of the `match` so the error doesn't
+                    // cascade into the enclosing block.
+                    p.skip_to_close_brace();
+                    break;
+                };
+                arms.push(arm);
+                if !matches!(
+                    p.peek(),
+                    TokenKind::Newline | TokenKind::Comma | TokenKind::RBrace
+                ) {
+                    // Report it and carry on with the next arm.
+                    p.error_expected("a newline, `,` or `}` after the match arm");
+                }
+            }
+            Some(arms)
+        })?;
+        let end = self.expect(TokenKind::RBrace)?;
+        Some(self.alloc(ExprKind::Match(scrut, arms), start.to(end)))
+    }
+
+    /// `pat [if guard] => body`
+    fn parse_arm(&mut self) -> Option<Arm> {
+        let pat = self.parse_pattern()?;
+        let guard = if self.eat(&TokenKind::If) {
+            Some(self.parse_expr()?)
+        } else {
+            None
+        };
+        self.expect(TokenKind::FatArrow)?;
+        self.skip_newlines();
+        let body = self.parse_expr()?;
+        Some(Arm { pat, guard, body })
+    }
+
+    /// Skips tokens up to (not including) the `}` that closes the current
+    /// brace level.
+    fn skip_to_close_brace(&mut self) {
+        let mut depth = 0;
+        loop {
+            match self.peek() {
+                TokenKind::LBrace => depth += 1,
+                TokenKind::RBrace if depth == 0 => return,
+                TokenKind::RBrace => depth -= 1,
+                TokenKind::Eof => return,
+                _ => {}
+            }
+            self.bump();
+        }
+    }
+
+    /// `let pat = scrutinee` after `if` or `while`.
+    fn parse_let_cond(&mut self) -> Option<(PatId, ExprId)> {
+        self.expect(TokenKind::Let)?;
+        let pat = self.parse_pattern()?;
+        self.expect(TokenKind::Eq)?;
+        let scrut = self.parse_cond()?;
+        Some((pat, scrut))
+    }
+
     // ----- expressions ---------------------------------------------------
 
     fn parse_expr(&mut self) -> Option<ExprId> {
@@ -728,6 +936,14 @@ impl Parser<'_> {
                 return Some(self.alloc(ExprKind::Block(block), span));
             }
             TokenKind::If => return self.parse_if(),
+            TokenKind::Match => return self.parse_match(),
+            TokenKind::While if self.peek_at(1) == &TokenKind::Let => {
+                self.bump();
+                let (pat, scrut) = self.parse_let_cond()?;
+                let body = self.parse_block()?;
+                let span = span.to(body.span);
+                return Some(self.alloc(ExprKind::WhileLet(pat, scrut, body), span));
+            }
             TokenKind::While => {
                 self.bump();
                 let cond = self.parse_cond()?;
@@ -843,7 +1059,12 @@ impl Parser<'_> {
 
     fn parse_if(&mut self) -> Option<ExprId> {
         let start = self.bump().span; // if
-        let cond = self.parse_cond()?;
+        // `Ok(cond)` for `if cond`, `Err((pat, scrutinee))` for `if let`.
+        let head = if self.at(&TokenKind::Let) {
+            Err(self.parse_let_cond()?)
+        } else {
+            Ok(self.parse_cond()?)
+        };
         let then = self.parse_block()?;
         let mut end = then.span;
         // Allow `else` on the line after the closing `}`.
@@ -863,7 +1084,11 @@ impl Parser<'_> {
             self.pos = save;
             None
         };
-        Some(self.alloc(ExprKind::If(cond, then, els), start.to(end)))
+        let kind = match head {
+            Ok(cond) => ExprKind::If(cond, then, els),
+            Err((pat, scrut)) => ExprKind::IfLet(pat, scrut, then, els),
+        };
+        Some(self.alloc(kind, start.to(end)))
     }
 }
 
@@ -994,6 +1219,41 @@ mod tests {
         );
     }
 
+    #[test]
+    fn patterns() {
+        assert_eq!(
+            body("let (a, _, Point { x, y: 0, .. }) = t"),
+            "(block (let (tuple a _ (struct Point (x x) (y 0) ..)) t))"
+        );
+        assert_eq!(
+            body(
+                "match s {\n  Circle(r) => r\n  Shape.Rect(w, _) if w > 0.0 => w,\n  Shape.Empty | Other => 0.0\n}"
+            ),
+            "(block => (match s ((Circle r) => r) ((Shape.Rect w _) if (> w 0.0) => w) ((| Shape.Empty Other) => 0.0)))"
+        );
+        assert_eq!(
+            body("match n { -5..=-1 => 1, 0 => 2, 'a'..='z' | true => 3, _ => {\n 4\n } }"),
+            "(block => (match n (-5..=-1 => 1) (0 => 2) ((| 'a'..='z' true) => 3) (_ => (block => 4))))"
+        );
+        // The scrutinee can't be a struct literal; `{` starts the arms.
+        assert_eq!(
+            body("match p { Point { x, .. } => x }"),
+            "(block => (match p ((struct Point (x x) ..) => x)))"
+        );
+        assert_eq!(
+            body("if let Some(x) = o { x } else if let None = o { 0 } else { 1 }"),
+            "(block => (if-let (Some x) o (block => x) (if-let None o (block => 0) (block => 1))))"
+        );
+        assert_eq!(
+            body("while let Cons(h, _) = l { }"),
+            "(block => (while-let (Cons h _) l (block)))"
+        );
+        let (_, codes) = parse_str("fn f() { match x { 1.5 => 0 } }");
+        assert_eq!(codes, vec!["E0101"]);
+        let (_, codes) = parse_str("fn f() { match x { 1 => 0 2 => 1 } }");
+        assert_eq!(codes, vec!["E0101"]);
+    }
+
     #[test]
     fn enums() {
         assert_eq!(
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `match.fe`, `pattern_errors.fe`, the parser's `patterns` test and the FIR `match_tests_arms_in_order` test.

- [ ] **Step 5: Update the language documentation**

Add chapter 9 (pattern matching) and update the chapters that pointed forward to `match`, plus errors and README.

Modify `docs/language/01-lexical-structure.md`:

````diff
diff --git a/docs/language/01-lexical-structure.md b/docs/language/01-lexical-structure.md
index f49a395..d03aca7 100644
--- a/docs/language/01-lexical-structure.md
+++ b/docs/language/01-lexical-structure.md
@@ -70,7 +70,7 @@ fn let var type struct enum impl match if else for in while loop
 break continue return true false self Self
 ```
 
-`enum`, `match`, `for` and `in` are reserved now and will be used by planned features. `mut` is not a keyword: it only appears in `&mut self`.
+`for` and `in` are reserved now and will be used by planned features. `mut` is not a keyword: it only appears in `&mut self`.
 
 ## Operators and punctuation
 
````

Modify `docs/language/02-values-and-variables.md`:

````diff
diff --git a/docs/language/02-values-and-variables.md b/docs/language/02-values-and-variables.md
index 193d856..3488dd6 100644
--- a/docs/language/02-values-and-variables.md
+++ b/docs/language/02-values-and-variables.md
@@ -80,7 +80,7 @@ Every variable must be initialized when it is declared.
 let _ = compute()
 ```
 
-`_` is not a variable: you can't read it, and you can write `let _ = ...` as many times as you like. The left side of `let` is a *pattern*; `_` and a plain name are the two simplest patterns. More pattern forms come with tuples, structs and `match`.
+`_` is not a variable: you can't read it, and you can write `let _ = ...` as many times as you like. The left side of `let` is a *pattern*; `_` and a plain name are the two simplest patterns. Tuple and struct patterns can take a value apart; see [chapter 9](09-pattern-matching.md#patterns-in-let).
 
 ## Assignment
 
````

Modify `docs/language/04-functions-and-control-flow.md`:

````diff
diff --git a/docs/language/04-functions-and-control-flow.md b/docs/language/04-functions-and-control-flow.md
index 6cc79b2..a2dc8e8 100644
--- a/docs/language/04-functions-and-control-flow.md
+++ b/docs/language/04-functions-and-control-flow.md
@@ -68,4 +68,6 @@ fn check(n: int) -> int {
 let x = if ok { 1 } else { return 0 }
 ```
 
-*Planned:* `for` loops over ranges and collections (Plan 4), and `match` (Plan 2).
+`match`, `if let` and `while let` are described in [chapter 9](09-pattern-matching.md).
+
+*Planned:* `for` loops over ranges and collections (Plan 4).
````

Modify `docs/language/08-enums.md`:

````diff
diff --git a/docs/language/08-enums.md b/docs/language/08-enums.md
index 8ab369f..4008ae0 100644
--- a/docs/language/08-enums.md
+++ b/docs/language/08-enums.md
@@ -67,7 +67,17 @@ impl Shape {
 
 ## Using enum values
 
-You can't read a variant's fields with `.` (`s.r` is E0224), because the compiler can't know which variant `s` holds. To look inside an enum, use `match`, described in [chapter 9](09-pattern-matching.md).
+You can't read a variant's fields with `.` (`s.r` is E0224), because the compiler can't know which variant `s` holds. To look inside an enum, use `match` or `if let`, described in [chapter 9](09-pattern-matching.md):
+
+```ferro
+fn area(s: Shape) -> f64 {
+    match s {
+        Circle(r) => 3.14159 * r * r
+        Rect(w, h) => w * h
+        Empty => 0.0
+    }
+}
+```
 
 ## How enums are represented
 
````

Create `docs/language/09-pattern-matching.md`:

````markdown
# 9. Pattern matching

A *pattern* describes the shape of a value. It can test the value (is this a `Circle`? is this number between 1 and 9?) and take it apart into variables. Patterns appear in `match`, `if let`, `while let` and `let`.

## `match`

`match` compares a value against a list of arms, from top to bottom, and runs the first arm whose pattern matches:

```ferro
fn area(s: Shape) -> f64 {
    match s {
        Circle(r) => 3.14159 * r * r
        Rect(w, h) => w * h
        Empty => 0.0
    }
}
```

Each arm is `pattern => expression`. Arms are separated by newlines or commas. An arm's expression can be a block: `Circle(r) => { let d = r * 2.0; d * d }`.

`match` is an expression. Its value is the value of the arm that ran, so every arm must have the same type (E0202), except arms that never finish (`return`, `panic`, `break`, `continue`).

The value being matched (the *scrutinee*) is evaluated once. Like the condition of an `if`, it can't be a bare struct literal, because `{` starts the arms.

## Pattern forms

| Pattern | Matches |
|---|---|
| `_` | anything, and binds nothing |
| `name` | anything, and binds it to a new variable `name` |
| `1`, `-1`, `'a'`, `true` | that exact value (integers, `char` and `bool`) |
| `1..=9`, `'a'..='z'` | any value in the range, including both ends |
| `(p, q)` | a tuple whose elements match `p` and `q` |
| `Circle(p)`, `Shape.Circle(p)` | that variant, with fields matching the inner patterns |
| `Empty`, `Shape.Empty` | that unit variant |
| `Point { x: p, y }` | a struct whose fields match; `y` is short for `y: y` |
| `Point { x: 0, .. }` | the same, ignoring the fields that aren't listed |
| `p \| q` | either pattern |

Patterns nest: `Click(Point { x, y: 0 }, _)` matches a `Click` whose point has `y == 0` and binds its `x`.

Float literals can't be used as patterns.

### Variant names

Inside a pattern, the enum name can be left out: when the matched value's type is an enum, `Circle(r)` means `Shape.Circle(r)`. A bare name such as `Empty` is a unit variant if the enum has a variant by that name, and a new variable otherwise.

A bare name that is a variant of a *different* enum is an error (E0202) rather than a catch-all variable, since that is almost always a mistake.

### Guards

An arm can add a condition after its pattern with `if`. The arm runs only if the pattern matches **and** the guard is true; otherwise matching continues with the next arm. The guard can use the pattern's variables:

```ferro
let sign = match n {
    0 => 0
    x if x < 0 => -1
    _ => 1
}
```

### Alternatives

`p | q` matches if either side does. Every alternative must bind the same variables with the same types (E0404). For example, `Rect(w, _) | Circle(w)` works when both `w`s are `f64`.

A pattern can bind each name only once: `(x, x)` is E0406.

### Rules for each form

- A literal or range must have the type of the value it is matched against (E0202), and an integer literal must fit in that type (E0205).
- A range can't be empty: `10..=1` is E0407.
- A variant pattern must list one pattern per field (E0405), and `Shape.Triangle` is E0234 if there is no such variant.
- A struct pattern must mention every field, or end with `..` (E0221). Naming a field that doesn't exist is E0224.

## `if let`

`if let` runs a block when one pattern matches. It is a short form of a `match` with one interesting arm:

```ferro
if let Circle(r) = s {
    println("radius {}", r)
} else {
    println("not a circle")
}
```

The variables of the pattern are only in scope in the first block. Like `if`, `if let` is an expression, and `else if let` chains work.

## `while let`

`while let` repeats its body for as long as the pattern matches:

```ferro
var cur = Shape.Rect(1.0, 1.0)
while let Rect(w, h) = cur {
    cur = if w > 10.0 { Circle(w) } else { Rect(w + h, h) }
}
```

The scrutinee is evaluated again before each iteration. `break` and `continue` work as in `while`.

## Patterns in `let`

The left side of `let` is a pattern too, but it must match **every** possible value. This is called being *irrefutable*. Examples are `let (a, _) = pair`, `let Point { x, .. } = p`, and a variant of an enum that has only one variant. A pattern that can fail, such as `let Circle(r) = s` or `let 1 = n`, is E0403. Use `if let` or `match` for those.

## Matching through references

When a pattern like `Circle(r)` meets a reference (for example `self` in a `&self` method), it looks through the reference to the value. Variables bound below that point copy fields that are scalars or tuples of scalars. Other fields (structs and enums) are bound as references of the same kind:

```ferro
impl Event {
    fn x(&self) -> int {
        match self {
            Click(at, _) => at.x   // `at` is `&Point`
            _ => 0
        }
    }
}
```

## Exhaustiveness

*Coming next:* the compiler will check that every `match` covers every possible value. Until then, a `match` where no arm matches panics at run time with "entered unreachable code".
````

Modify `docs/language/11-errors.md`:

```diff
diff --git a/docs/language/11-errors.md b/docs/language/11-errors.md
index 6d7696d..9309a00 100644
--- a/docs/language/11-errors.md
+++ b/docs/language/11-errors.md
@@ -53,9 +53,9 @@ The compiler reports as many independent errors as it can in one run.
 | E0217 | The number of placeholders doesn't match the number of arguments, or `panic` got more than one argument |
 | E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()` |
 | E0219 | An operator applied to a type that doesn't support it, e.g. `true + true` or `-x` with `x: u8` |
-| E0221 | A struct literal that leaves out some fields |
-| E0223 | A struct literal that gives the same field twice |
-| E0224 | A field that doesn't exist, in a field access or a struct literal |
+| E0221 | A struct literal, or a struct pattern without `..`, that leaves out some fields |
+| E0223 | A struct literal or struct pattern that gives the same field twice |
+| E0224 | A field that doesn't exist, in a field access, struct literal or struct pattern |
 | E0225 | Calling a method or associated function that doesn't exist |
 | E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
 | E0228 | A struct, or an enum variant, that declares the same field twice |
@@ -64,7 +64,7 @@ The compiler reports as many independent errors as it can in one run.
 | E0231 | A `self` parameter in a function outside an `impl` block |
 | E0232 | A method called on the type (`Counter.get()`), or an associated function called on a value (`c.new()`) |
 | E0233 | An enum that declares the same variant twice |
-| E0234 | A variant that doesn't exist, e.g. `Shape.Triangle` |
+| E0234 | A variant that doesn't exist, e.g. `Shape.Triangle`, in an expression or a pattern |
 | E0235 | A variant used in the wrong form: `Shape.Circle` without its fields, `Shape.Empty()` with parentheses, or a struct literal for an enum |
 | E0299 | A feature that isn't supported yet (e.g. string values) |
 
@@ -74,4 +74,14 @@ The compiler reports as many independent errors as it can in one run.
 |---|---|
 | E0302 | Calling a `&mut self` method on something you may not modify: a `let` variable, or `self` inside a `&self` method |
 
-The other ownership errors arrive with Plan 3. Pattern errors (E04xx) arrive with `match`.
+The other ownership errors arrive with Plan 3.
+
+## Patterns (E04xx)
+
+| Code | Meaning |
+|---|---|
+| E0403 | A `let` pattern that doesn't match every value, e.g. `let Circle(r) = s` |
+| E0404 | An or-pattern whose alternatives bind different variables, e.g. `A(x) \| B` |
+| E0405 | A variant pattern with the wrong number of fields, e.g. `Circle(a, b)` |
+| E0406 | A pattern that binds the same name twice, e.g. `(x, x)` |
+| E0407 | An empty range pattern (`10..=1`), or a range of `bool`s |
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 76bc69f..e704f80 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -37,11 +37,10 @@ $ ferro run fib.fe
 6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
+9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`
 10. [The `ferro` tool](10-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 11. [Error reference](11-errors.md): every compiler error code and what it means
 
-Chapter 9 (pattern matching) is being written as that feature lands.
-
 ## Status
 
 | Area | Status |
@@ -55,7 +54,8 @@ Chapter 9 (pattern matching) is being written as that feature lands.
 | Overflow and division checks | Implemented |
 | Structs, methods, `impl`, `Self` | Implemented |
 | Enums with data | Implemented |
-| `match`, patterns, exhaustiveness checking | Planned (Plan 2) |
+| `match`, `if let`, `while let`, all pattern forms | Implemented |
+| Exhaustiveness and unreachable-arm checking | Planned (Plan 2) |
 | Ownership, borrows (`&T`, `&mut T`), `Box` | Planned (Plan 3) |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: match, if let, while let, and every pattern form (literals, ranges, variants, structs, |, guards)"
```

---

### Task 8: Exhaustiveness (E0401), unreachable arms (W0402), exact irrefutability, warnings end to end

Finishes spec §2.7 with the usefulness algorithm (Maranget, "Warnings for pattern matching", 2007) in the new `ferro_sema/src/exhaust.rs`.

- **Deconstructed patterns:** `DPat { ctor: Ctor, fields }`, where `Ctor` is one of `Wild`, `Single` (tuples, structs, `()`), `Variant(i)`, `Bool(b)`, `Range(lo, hi)` (integers, and chars as code points), `Opaque` (floats: only `_` covers them) or `Or`. Patterns look through references, so a column's type is the referent.
- **Range splitting:** before specializing on an integer or `char` column, the type's range is cut at every boundary that appears in the column. Each piece is then entirely inside or outside each row's range. `char` excludes the surrogates.
- **E0401:** a `match` is exhaustive if `_` is not useful after every unguarded arm. The witness is formatted in Ferro syntax (`Shape.Empty`, `(false, Color.Blue)`, `Point { x: 0, y: _ }`, `10..=19`, `..=-1`, `1..`). Each witness is added as a row so the next search finds a different one. Up to three are listed, then "and more".
- **W0402:** an arm whose pattern isn't useful after the unguarded arms above it. **W0403:** an `if let`/`while let` whose pattern always matches.
- **E0403** now uses the same algorithm, so `let (true, n) | (false, n) = pair` is accepted. Patterns that already have errors are skipped by all of these checks.
- **Warnings end to end:** `Frontend.warnings`. `compile_to_c` returns `Compiled { c, warnings }`, and `build_executable` returns the warnings. The CLI prints them to stderr on success. The harness reads `// warning: CODE @ LINE` annotations, lets a fail test compile when it expects only warnings, and fails any run test that produces warnings.

**Files:**
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_driver/src/main.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Create: `crates/ferro_sema/src/exhaust.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Modify: `crates/ferro_sema/src/pat.rs`
- Modify: `crates/ferro_tests/tests/harness.rs`
- Modify: `docs/language/09-pattern-matching.md`
- Modify: `docs/language/10-the-ferro-tool.md`
- Modify: `docs/language/11-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/exhaustiveness.fe`
- Test: `tests/run/exhaustive_lets.fe`

**Interfaces:**
- Consumes: Task 7's patterns, `Tables.pat_ty` / `pat_variant`, and `lit_value`.
- Produces:
  - `exhaust::{Ctor, DPat { ctor, fields }, DPat::{wild(), new(Ctor, Vec<DPat>)}, check_match(&TyCtx, Ty, &[(DPat, bool /*guarded*/)]) -> MatchReport { missing: Vec<String>, unreachable: Vec<usize> }, is_irrefutable(&TyCtx, Ty, &DPat) -> bool, MAX_WITNESSES}`.
  - `Checker::irrefutable(PatId, Ty) -> bool` (signature changes from Task 7), plus `dpat(PatId) -> Option<DPat>`, `check_arms`, `check_let_cond` in `pat.rs`.
  - Driver: `Frontend.warnings: Vec<Diagnostic>`, `compile_to_c(..) -> Result<Compiled { c: String, warnings: Vec<Diagnostic> }, Vec<Diagnostic>>`, `build_executable(..) -> Result<Vec<Diagnostic>, BuildError>`.
  - Codes: E0401, W0402, W0403.

- [ ] **Step 1: Write the failing tests**

Add the programs below. `exhaustiveness.fe` uses the new `// warning:` annotation, which the harness learns in Step 3. The algorithm's unit tests are at the bottom of the new `exhaust.rs`.

Create `tests/fail/exhaustiveness.fe`:

```ferro
type Shape enum {
    Circle(r: f64)
    Rect(w: f64, h: f64)
    Empty
}

type Color enum { Red, Green, Blue }

type Never enum {}

type Point struct { x: int, y: int }

fn missing_variant(s: Shape) -> f64 {
    match s { // error: E0401 @ 14
        Circle(r) => r
        Rect(w, _) => w
    }
}

fn guards_dont_count(c: Color) -> int {
    match c { // error: E0401 @ 21
        Red => 0
        Green if true => 1
        Green => 2
    }
}

fn int_gaps(n: u8) -> int {
    match n { // error: E0401 @ 29
        0..=99 => 0
        101..=255 => 1
    }
}

fn nested(p: (bool, Color)) -> int {
    match p { // error: E0401 @ 36
        (true, _) => 0
        (false, Red) | (false, Green) => 1
    }
}

fn struct_fields(p: Point) -> int {
    match p { // error: E0401 @ 43
        Point { x: 0, .. } => 0
        Point { y: 0, .. } => 1
    }
}

fn many_missing(n: int) -> int {
    match n { // error: E0401 @ 50
        0 => 0
    }
}

// An enum with no variants has no values, so an empty match covers it.
fn empty(n: Never) -> int {
    match n {}
}

fn unreachable_arms(s: Shape, c: char) -> int {
    let a = match s {
        _ => 0
        Empty => 1 // warning: W0402 @ 63
    }
    let b = match c {
        'a'..='z' => 0
        'm' => 1 // warning: W0402 @ 67
        _ => 2
    }
    a + b
}

fn irrefutable_lets(p: Point, t: (bool, int)) {
    let Point { x, y } = p
    let (true, n) | (false, n) = t
    if let (_, m) = t { } // warning: W0403 @ 76
    let _ = x + y + n
}

fn main() {}
```

Create `tests/run/exhaustive_lets.fe`:

```ferro
type Never enum {}
type E enum { A(x: int), B(x: int) }
type One enum { Only(v: (int, bool)) }

fn absurd(n: Never) -> int {
    match n {}
}

fn get(e: E) -> int {
    let A(x) | B(x) = e
    x
}

fn main() {
    println("{} {}", get(E.A(1)), get(E.B(2)))
    let Only((n, flag)) = One.Only((7, true))
    println("{} {}", n, flag)
    var i = 0
    var cur = E.A(0)
    while let A(v) = cur {
        i += 1
        if i == 2 { continue }
        if v > 3 { break }
        cur = A(v + 2)
    }
    println("{} {:?}", i, cur)
}

// expect:
// 1 2
// 7 true
// 4 A(4)
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `exhaustiveness.fe` reports an `expected [...] got [...]` mismatch (no E0401/W0402/W0403 yet), and `exhaustive_lets.fe` fails to compile (E0403 on `let A(x) | B(x) = e`).

- [ ] **Step 3: Implement**

Apply the changes below; `crates/ferro_sema/src/exhaust.rs` is new.

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index ddc09eb..97352f1 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -59,9 +59,12 @@ pub struct Frontend {
     pub module: Module,
     pub interner: Interner,
     pub tables: Tables,
+    /// Warnings from parsing and type checking (there were no errors).
+    pub warnings: Vec<Diagnostic>,
 }
 
-/// Parse and type-check. Returns all diagnostics if any error was reported.
+/// Parse and type-check. Returns all diagnostics, warnings included, if any
+/// error was reported.
 pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<Diagnostic>> {
     let mut diags = Diagnostics::new();
     let mut interner = Interner::new();
@@ -80,15 +83,22 @@ pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<D
         module,
         interner,
         tables,
+        warnings: diags.into_vec(),
     })
 }
 
+/// C source for a program, and the warnings found while compiling it.
+pub struct Compiled {
+    pub c: String,
+    pub warnings: Vec<Diagnostic>,
+}
+
 /// Run the whole pipeline up to C source.
 pub fn compile_to_c(
     file: &SourceFile,
     release: bool,
     timings: &mut Timings,
-) -> Result<String, Vec<Diagnostic>> {
+) -> Result<Compiled, Vec<Diagnostic>> {
     let fe = check(file, timings)?;
     let fir = stage("lower", timings, || {
         let fir = ferro_fir::lower_module(&fe.module, &fe.tables, &fe.interner);
@@ -103,7 +113,10 @@ pub fn compile_to_c(
     let c = stage("codegen", timings, || {
         ferro_codegen_c::generate(&fir, file, &CodegenOptions { checked: !release })
     });
-    Ok(c)
+    Ok(Compiled {
+        c,
+        warnings: fe.warnings,
+    })
 }
 
 pub fn render_diagnostics(diags: &[Diagnostic], file: &SourceFile) -> String {
@@ -164,14 +177,15 @@ pub fn temp_dir(prefix: &str) -> std::io::Result<PathBuf> {
     Ok(dir)
 }
 
-/// Compile `file` to a native executable at `out`.
+/// Compile `file` to a native executable at `out`. Returns the warnings.
 pub fn build_executable(
     file: &SourceFile,
     out: &Path,
     opts: &BuildOptions,
     timings: &mut Timings,
-) -> Result<(), BuildError> {
-    let c = compile_to_c(file, opts.release, timings).map_err(BuildError::Compile)?;
+) -> Result<Vec<Diagnostic>, BuildError> {
+    let Compiled { c, warnings } =
+        compile_to_c(file, opts.release, timings).map_err(BuildError::Compile)?;
     let io = |e: std::io::Error| BuildError::Io(e.to_string());
     let dir = temp_dir("ferro-build").map_err(io)?;
     let c_path = dir.join("main.c");
@@ -209,5 +223,5 @@ pub fn build_executable(
             String::from_utf8_lossy(&output.stderr).into_owned(),
         ));
     }
-    Ok(())
+    Ok(warnings)
 }
```

Modify `crates/ferro_driver/src/main.rs`:

```diff
diff --git a/crates/ferro_driver/src/main.rs b/crates/ferro_driver/src/main.rs
index 8cda028..3ecd7ad 100644
--- a/crates/ferro_driver/src/main.rs
+++ b/crates/ferro_driver/src/main.rs
@@ -113,14 +113,18 @@ fn main() -> ExitCode {
 fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> ExitCode {
     if args.command == "check" {
         return match ferro_driver::check(file, timings) {
-            Ok(_) => ExitCode::SUCCESS,
+            Ok(fe) => {
+                warn(&fe.warnings, file);
+                ExitCode::SUCCESS
+            }
             Err(diags) => report(&diags, file),
         };
     }
     if args.emit_c {
         match ferro_driver::compile_to_c(file, args.release, &mut Timings::default()) {
-            Ok(c) => {
-                if let Err(e) = std::fs::write(format!("{stem}.c"), c) {
+            // Warnings are reported by the build below.
+            Ok(compiled) => {
+                if let Err(e) = std::fs::write(format!("{stem}.c"), compiled.c) {
                     eprintln!("error: cannot write `{stem}.c`: {e}");
                     return ExitCode::from(1);
                 }
@@ -145,8 +149,14 @@ fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> Exi
         },
     };
     let code = match ferro_driver::build_executable(file, &out, &opts, timings) {
-        Ok(()) if args.command == "run" => execute(&out),
-        Ok(()) => ExitCode::SUCCESS,
+        Ok(warnings) => {
+            warn(&warnings, file);
+            if args.command == "run" {
+                execute(&out)
+            } else {
+                ExitCode::SUCCESS
+            }
+        }
         Err(BuildError::Compile(diags)) => report(&diags, file),
         Err(BuildError::Io(e)) => {
             eprintln!("error: {e}");
@@ -163,6 +173,19 @@ fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> Exi
     code
 }
 
+/// Prints warnings from a successful compile to stderr.
+fn warn(warnings: &[ferro_diag::Diagnostic], file: &SourceFile) {
+    if warnings.is_empty() {
+        return;
+    }
+    eprint!("{}", ferro_driver::render_diagnostics(warnings, file));
+    eprintln!(
+        "\nwarning: `{}` generated {} warning(s)",
+        file.name,
+        warnings.len()
+    );
+}
+
 fn report(diags: &[ferro_diag::Diagnostic], file: &SourceFile) -> ExitCode {
     eprint!("{}", ferro_driver::render_diagnostics(diags, file));
     let n = diags
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 61665ef..aae8c91 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -528,7 +528,7 @@ impl Checker<'_> {
                         }
                     };
                     self.bind_pat(*pat, local_ty, *mutable);
-                    if local_ty != Ty::ERROR && !self.irrefutable(*pat) {
+                    if !self.irrefutable(*pat, local_ty) {
                         let span = self.m.pat(*pat).span;
                         self.err(
                             Diagnostic::error("E0403", "refutable pattern in `let`")
```

Create `crates/ferro_sema/src/exhaust.rs`:

```rust
//! Exhaustiveness and reachability of patterns.
//!
//! This is the *usefulness* algorithm from Maranget, "Warnings for pattern
//! matching" (2007). A pattern vector `v` is useful with respect to a
//! matrix of earlier rows if some value matches `v` but no row. Then:
//!
//! - an arm is unreachable if its pattern isn't useful after the arms
//!   above it (guarded arms don't count as covering anything);
//! - a `match` is exhaustive if `_` isn't useful after all its arms, and
//!   the value that makes `_` useful is the *witness* in the error.
//!
//! Integer and `char` patterns are ranges. Before specializing on them,
//! the type's range is split at every range boundary that appears in the
//! column, so each piece is either fully inside or fully outside every row.

use crate::{Ty, TyCtx, TyKind};

/// The head constructor of a deconstructed pattern.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ctor {
    /// `_` or a binding: matches anything.
    Wild,
    /// The only constructor of a tuple, struct or `()`.
    Single,
    Variant(u32),
    Bool(bool),
    /// Integers, and `char`s as code points. Inclusive.
    Range(i128, i128),
    /// Values no pattern can name (floats): only a wildcard covers them.
    Opaque,
    /// `p | q`: the alternatives are the fields.
    Or,
}

/// A pattern reduced to a constructor and sub-patterns.
#[derive(Clone, Debug)]
pub(crate) struct DPat {
    pub ctor: Ctor,
    pub fields: Vec<DPat>,
}

impl DPat {
    pub fn wild() -> DPat {
        DPat {
            ctor: Ctor::Wild,
            fields: vec![],
        }
    }

    pub fn new(ctor: Ctor, fields: Vec<DPat>) -> DPat {
        DPat { ctor, fields }
    }
}

/// What checking one `match` found.
#[derive(Debug, Default)]
pub(crate) struct MatchReport {
    /// Up to `MAX_WITNESSES + 1` values no arm matches, already formatted.
    pub missing: Vec<String>,
    /// Indices of arms that can never run.
    pub unreachable: Vec<usize>,
}

/// How many missing patterns an error lists before saying "and more".
pub(crate) const MAX_WITNESSES: usize = 3;

/// Checks the arms of a `match` on a value of type `scrut_ty`. Each arm is
/// its pattern and whether it has a guard.
pub(crate) fn check_match(tcx: &TyCtx, scrut_ty: Ty, arms: &[(DPat, bool)]) -> MatchReport {
    let cx = Cx { tcx };
    let ty = cx.peel(scrut_ty);
    let mut report = MatchReport::default();
    let mut rows: Vec<Vec<DPat>> = vec![];
    for (i, (pat, guarded)) in arms.iter().enumerate() {
        if cx.useful(&rows, std::slice::from_ref(pat), &[ty]).is_none() {
            report.unreachable.push(i);
        }
        if !guarded {
            rows.push(vec![pat.clone()]);
        }
    }
    // Each witness is added as a row, so the next search finds a new one.
    while report.missing.len() <= MAX_WITNESSES {
        let Some(w) = cx.useful(&rows, &[DPat::wild()], &[ty]) else {
            break;
        };
        report.missing.push(cx.show(&w[0], ty));
        rows.push(w);
    }
    report
}

/// True if `pat` matches every value of type `ty`.
pub(crate) fn is_irrefutable(tcx: &TyCtx, ty: Ty, pat: &DPat) -> bool {
    let cx = Cx { tcx };
    let ty = cx.peel(ty);
    cx.useful(&[vec![pat.clone()]], &[DPat::wild()], &[ty])
        .is_none()
}

struct Cx<'a> {
    tcx: &'a TyCtx,
}

impl Cx<'_> {
    /// Patterns look through references, so columns hold the referent type.
    fn peel(&self, mut ty: Ty) -> Ty {
        while let TyKind::Ref(_, inner) = self.tcx.kind(ty) {
            ty = *inner;
        }
        ty
    }

    /// The types of the fields of constructor `c` of type `ty`.
    fn ctor_fields(&self, c: &Ctor, ty: Ty) -> Vec<Ty> {
        let tys: Vec<Ty> = match (c, self.tcx.kind(ty)) {
            (Ctor::Single, TyKind::Tuple(elems)) => elems.clone(),
            (Ctor::Single, TyKind::Adt(id)) => {
                self.tcx.adt(*id).fields().iter().map(|f| f.ty).collect()
            }
            (Ctor::Variant(v), TyKind::Adt(id)) => self.tcx.adt(*id).variants()[*v as usize]
                .fields
                .iter()
                .map(|f| f.ty)
                .collect(),
            _ => vec![],
        };
        tys.into_iter().map(|t| self.peel(t)).collect()
    }

    /// Every constructor of `ty`. Empty for types with no values.
    fn all_ctors(&self, ty: Ty) -> Vec<Ctor> {
        match self.tcx.kind(ty) {
            TyKind::Bool => vec![Ctor::Bool(false), Ctor::Bool(true)],
            TyKind::Int(it) => vec![Ctor::Range(it.min(), it.max())],
            // Code points, without the surrogates.
            TyKind::Char => vec![Ctor::Range(0, 0xD7FF), Ctor::Range(0xE000, 0x10FFFF)],
            TyKind::Adt(id) if self.tcx.adt(*id).is_enum() => {
                (0..self.tcx.adt(*id).variants().len())
                    .map(|v| Ctor::Variant(v as u32))
                    .collect()
            }
            TyKind::Adt(_) | TyKind::Tuple(_) | TyKind::Unit => vec![Ctor::Single],
            TyKind::Never => vec![],
            TyKind::Float(_) | TyKind::Ref(..) | TyKind::Error => vec![Ctor::Opaque],
        }
    }

    /// Is `v` useful with respect to `rows`? If so, returns a witness: a
    /// pattern vector matching values that `v` matches but no row does.
    /// `tys` are the column types.
    fn useful(&self, rows: &[Vec<DPat>], v: &[DPat], tys: &[Ty]) -> Option<Vec<DPat>> {
        let Some((head, rest)) = v.split_first() else {
            return rows.is_empty().then(Vec::new);
        };
        if head.ctor == Ctor::Or {
            return head.fields.iter().find_map(|alt| {
                let mut v = vec![alt.clone()];
                v.extend_from_slice(rest);
                self.useful(rows, &v, tys)
            });
        }
        let rows = expand_or_heads(rows);
        let ty = tys[0];
        let heads: Vec<&Ctor> = rows
            .iter()
            .map(|r| &r[0].ctor)
            .filter(|c| **c != Ctor::Wild)
            .collect();
        let candidates = match &head.ctor {
            Ctor::Wild => self.all_ctors(ty),
            c => vec![c.clone()],
        };
        let pieces = split(candidates, &heads);
        if head.ctor == Ctor::Wild {
            // If the rows' constructors leave some constructor out, only
            // the rows starting with a wildcard can match it.
            let missing = pieces.iter().find(|c| !heads.iter().any(|h| covers(h, c)));
            if let Some(missing) = missing {
                let default: Vec<Vec<DPat>> = rows
                    .iter()
                    .filter(|r| r[0].ctor == Ctor::Wild)
                    .map(|r| r[1..].to_vec())
                    .collect();
                let w = self.useful(&default, rest, &tys[1..])?;
                let head_w = if heads.is_empty() {
                    DPat::wild()
                } else {
                    let n = self.ctor_fields(missing, ty).len();
                    DPat::new(missing.clone(), vec![DPat::wild(); n])
                };
                return Some(prepend(head_w, w));
            }
        }
        for c in &pieces {
            let field_tys = self.ctor_fields(c, ty);
            let n = field_tys.len();
            let spec: Vec<Vec<DPat>> = rows.iter().filter_map(|r| specialize(r, c, n)).collect();
            let mut v2 = if head.ctor == Ctor::Wild {
                vec![DPat::wild(); n]
            } else {
                head.fields.clone()
            };
            v2.extend_from_slice(rest);
            let mut tys2 = field_tys;
            tys2.extend_from_slice(&tys[1..]);
            if let Some(w) = self.useful(&spec, &v2, &tys2) {
                let (fields, rest_w) = w.split_at(n);
                return Some(prepend(
                    DPat::new(c.clone(), fields.to_vec()),
                    rest_w.to_vec(),
                ));
            }
        }
        None
    }

    /// Formats a witness pattern of type `ty` in Ferro syntax.
    fn show(&self, p: &DPat, ty: Ty) -> String {
        let fields = |c: &Ctor| -> Vec<String> {
            let tys = self.ctor_fields(c, ty);
            p.fields
                .iter()
                .zip(tys)
                .map(|(f, t)| self.show(f, t))
                .collect()
        };
        match (&p.ctor, self.tcx.kind(ty)) {
            (Ctor::Variant(v), TyKind::Adt(id)) => {
                let def = self.tcx.adt(*id);
                let name = format!("{}.{}", def.name, def.variants()[*v as usize].name);
                let fs = fields(&p.ctor);
                if fs.is_empty() {
                    name
                } else {
                    format!("{name}({})", fs.join(", "))
                }
            }
            (Ctor::Single, TyKind::Tuple(_)) => {
                let fs = fields(&p.ctor);
                if fs.len() == 1 {
                    format!("({},)", fs[0])
                } else {
                    format!("({})", fs.join(", "))
                }
            }
            (Ctor::Single, TyKind::Adt(id)) => {
                let def = self.tcx.adt(*id);
                let fs = fields(&p.ctor);
                if fs.iter().all(|f| f == "_") {
                    return format!("{} {{ .. }}", def.name);
                }
                let parts: Vec<String> = def
                    .fields()
                    .iter()
                    .zip(fs)
                    .map(|(fd, f)| format!("{}: {f}", fd.name))
                    .collect();
                format!("{} {{ {} }}", def.name, parts.join(", "))
            }
            (Ctor::Single, _) => "()".to_string(),
            (Ctor::Bool(b), _) => b.to_string(),
            (Ctor::Range(lo, hi), TyKind::Char) => {
                let ch = |v: i128| format!("{:?}", char::from_u32(v.max(0) as u32).unwrap_or('?'));
                if lo == hi {
                    ch(*lo)
                } else {
                    format!("{}..={}", ch(*lo), ch(*hi))
                }
            }
            (Ctor::Range(lo, hi), TyKind::Int(it)) => {
                // Ranges reaching the type's limits are written open-ended.
                match (*lo == it.min(), *hi == it.max()) {
                    _ if lo == hi => lo.to_string(),
                    (true, true) => "_".to_string(),
                    (true, false) => format!("..={hi}"),
                    (false, true) => format!("{lo}.."),
                    (false, false) => format!("{lo}..={hi}"),
                }
            }
            _ => "_".to_string(),
        }
    }
}

fn prepend(head: DPat, mut rest: Vec<DPat>) -> Vec<DPat> {
    rest.insert(0, head);
    rest
}

/// Replaces each row whose first pattern is `p | q` by one row per
/// alternative.
fn expand_or_heads(rows: &[Vec<DPat>]) -> Vec<Vec<DPat>> {
    let mut out = vec![];
    for row in rows {
        if row[0].ctor == Ctor::Or {
            let alts: Vec<Vec<DPat>> = row[0]
                .fields
                .iter()
                .map(|alt| prepend(alt.clone(), row[1..].to_vec()))
                .collect();
            out.extend(expand_or_heads(&alts));
        } else {
            out.push(row.clone());
        }
    }
    out
}

/// Splits each range in `ctors` at the boundaries of the ranges in
/// `heads`, so every piece is inside or outside each head range.
fn split(ctors: Vec<Ctor>, heads: &[&Ctor]) -> Vec<Ctor> {
    let mut out = vec![];
    for c in ctors {
        let Ctor::Range(lo, hi) = c else {
            out.push(c);
            continue;
        };
        let mut bounds = vec![lo, hi + 1];
        for h in heads {
            if let Ctor::Range(a, b) = h {
                for x in [*a, *b + 1] {
                    if x > lo && x <= hi {
                        bounds.push(x);
                    }
                }
            }
        }
        bounds.sort_unstable();
        bounds.dedup();
        out.extend(bounds.windows(2).map(|w| Ctor::Range(w[0], w[1] - 1)));
    }
    out
}

/// Does a pattern with head constructor `h` match every value of the
/// (already split) constructor `c`?
fn covers(h: &Ctor, c: &Ctor) -> bool {
    match (h, c) {
        (Ctor::Wild, _) => true,
        (Ctor::Single, Ctor::Single) => true,
        (Ctor::Variant(a), Ctor::Variant(b)) => a == b,
        (Ctor::Bool(a), Ctor::Bool(b)) => a == b,
        (Ctor::Range(l, h), Ctor::Range(a, b)) => l <= a && b <= h,
        _ => false,
    }
}

/// The row with its head replaced by the head's fields, if the head
/// matches constructor `c` (which has `n` fields); `None` otherwise.
fn specialize(row: &[DPat], c: &Ctor, n: usize) -> Option<Vec<DPat>> {
    let head = &row[0];
    let mut out = match head.ctor {
        Ctor::Wild => vec![DPat::wild(); n],
        _ if covers(&head.ctor, c) => head.fields.clone(),
        _ => return None,
    };
    out.extend_from_slice(&row[1..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(lo: i128, hi: i128) -> DPat {
        DPat::new(Ctor::Range(lo, hi), vec![])
    }

    fn b(v: bool) -> DPat {
        DPat::new(Ctor::Bool(v), vec![])
    }

    fn tuple(fields: Vec<DPat>) -> DPat {
        DPat::new(Ctor::Single, fields)
    }

    #[test]
    fn integer_ranges() {
        let tcx = TyCtx::new();
        let arms = |pats: Vec<DPat>| pats.into_iter().map(|p| (p, false)).collect::<Vec<_>>();
        // u8 fully covered by three ranges.
        let r = check_match(
            &tcx,
            Ty::U8,
            &arms(vec![range(0, 9), range(10, 200), range(201, 255)]),
        );
        assert!(r.missing.is_empty() && r.unreachable.is_empty());
        // A gap is reported as the missing range.
        let r = check_match(&tcx, Ty::U8, &arms(vec![range(0, 9), range(20, 255)]));
        assert_eq!(r.missing, vec!["10..=19"]);
        let r = check_match(&tcx, Ty::U8, &arms(vec![range(1, 9)]));
        assert_eq!(r.missing, vec!["0", "10.."]);
        // A range covered by earlier ranges is unreachable.
        let r = check_match(
            &tcx,
            Ty::U8,
            &arms(vec![range(0, 100), range(50, 255), range(60, 70)]),
        );
        assert_eq!(r.unreachable, vec![2]);
        // i64 with no catch-all.
        let r = check_match(&tcx, Ty::I64, &arms(vec![range(0, 0)]));
        assert_eq!(r.missing, vec!["..=-1", "1.."]);
    }

    #[test]
    fn tuples_of_bools() {
        let mut tcx = TyCtx::new();
        let ty = tcx.intern(TyKind::Tuple(vec![Ty::BOOL, Ty::BOOL]));
        let arms = vec![
            (tuple(vec![b(true), DPat::wild()]), false),
            (tuple(vec![DPat::wild(), b(true)]), false),
        ];
        let r = check_match(&tcx, ty, &arms);
        assert_eq!(r.missing, vec!["(false, false)"]);
        // A guarded arm doesn't count towards exhaustiveness.
        let arms = vec![(DPat::wild(), true)];
        let r = check_match(&tcx, ty, &arms);
        assert_eq!(r.missing, vec!["_"]);
        assert!(is_irrefutable(
            &tcx,
            ty,
            &tuple(vec![DPat::wild(), DPat::wild()])
        ));
        assert!(!is_irrefutable(
            &tcx,
            ty,
            &tuple(vec![b(true), DPat::wild()])
        ));
        // `(true, _) | (false, _)` covers everything.
        let or = DPat::new(
            Ctor::Or,
            vec![
                tuple(vec![b(true), DPat::wild()]),
                tuple(vec![b(false), DPat::wild()]),
            ],
        );
        assert!(is_irrefutable(&tcx, ty, &or));
    }

    #[test]
    fn chars_skip_surrogates() {
        let tcx = TyCtx::new();
        let arms = vec![(range(0, 0xD7FF), false), (range(0xE000, 0x10FFFF), false)];
        assert!(check_match(&tcx, Ty::CHAR, &arms).missing.is_empty());
        let arms = vec![(range('a' as i128, 'z' as i128), false)];
        let r = check_match(&tcx, Ty::CHAR, &arms);
        assert_eq!(r.missing[0], "'\\0'..='`'");
    }
}
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 3653f81..7cfc236 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -2,6 +2,7 @@
 //! by `ExprId` that later stages read alongside the AST.
 
 mod check;
+mod exhaust;
 mod expr;
 pub mod format;
 mod pat;
```

Modify `crates/ferro_sema/src/pat.rs`:

```diff
diff --git a/crates/ferro_sema/src/pat.rs b/crates/ferro_sema/src/pat.rs
index 1329791..de30e94 100644
--- a/crates/ferro_sema/src/pat.rs
+++ b/crates/ferro_sema/src/pat.rs
@@ -8,6 +8,7 @@ use ferro_syntax::Symbol;
 use ferro_syntax::ast::*;
 
 use crate::check::{Checker, LoopCx, LoopKind};
+use crate::exhaust::{self, Ctor, DPat};
 use crate::{LocalId, Ty, TyKind};
 
 /// How a binding captures the value it matches. Matching a structural
@@ -276,8 +277,10 @@ impl Checker<'_> {
     }
 
     /// Binds every name in `p` with the error type, so that later uses of
-    /// the names don't report E0201.
+    /// the names don't report E0201. Marking `p` as an error also keeps
+    /// the exhaustiveness checks from reporting on it.
     fn bind_names_as_error(&mut self, p: PatId, mutable: bool, b: &mut Bindings) {
+        self.t.pat_ty[p.0 as usize] = Ty::ERROR;
         let subs: Vec<PatId> = match &self.m.pat(p).kind {
             PatKind::Binding(name) => {
                 let name = *name;
@@ -298,7 +301,6 @@ impl Checker<'_> {
             PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
         };
         for sub in subs {
-            self.t.pat_ty[sub.0 as usize] = Ty::ERROR;
             self.bind_names_as_error(sub, mutable, b);
         }
     }
@@ -370,7 +372,6 @@ impl Checker<'_> {
                     self.name(f.name.sym)
                 );
                 self.err(Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field"));
-                self.t.pat_ty[f.pat.0 as usize] = Ty::ERROR;
                 self.bind_names_as_error(f.pat, mutable, b);
                 continue;
             };
@@ -490,6 +491,7 @@ impl Checker<'_> {
             result = self.join(result, ty, span);
             self.scopes.pop();
         }
+        self.check_arms(scrut, scrut_ty, arms);
         result
     }
 
@@ -504,6 +506,7 @@ impl Checker<'_> {
         let scrut_ty = self.expr(scrut);
         self.scopes.push(HashMap::new());
         self.bind_pat(pat, scrut_ty, false);
+        self.check_let_cond(pat, scrut_ty, "if let", "use `let` instead");
         let then_ty = self.block(then, expected);
         self.scopes.pop();
         self.if_else_ty(then, then_ty, els, expected)
@@ -513,6 +516,12 @@ impl Checker<'_> {
         let scrut_ty = self.expr(scrut);
         self.scopes.push(HashMap::new());
         self.bind_pat(pat, scrut_ty, false);
+        self.check_let_cond(
+            pat,
+            scrut_ty,
+            "while let",
+            "this loop only ends with `break`; use `loop` with a `let` inside",
+        );
         self.loops.push(LoopCx {
             kind: LoopKind::While,
             break_ty: None,
@@ -527,35 +536,140 @@ impl Checker<'_> {
 }
 
 impl Checker<'_> {
-    /// True if `p` matches every value of its type. Used for `let`, whose
-    /// pattern can't fail (E0403).
-    pub(crate) fn irrefutable(&self, p: PatId) -> bool {
-        match &self.m.pat(p).kind {
-            PatKind::Wild => true,
-            PatKind::Binding(_) | PatKind::Variant { .. } => match self.t.pat_variant.get(&p) {
-                None => true,
-                Some(_) => {
-                    let ty = self.t.pat_ty(p);
-                    let single = self
-                        .t
-                        .tcx
-                        .adt_of(ty)
-                        .is_some_and(|(_, d)| d.variants().len() == 1);
-                    let args_ok = match &self.m.pat(p).kind {
-                        PatKind::Variant {
-                            args: Some(args), ..
-                        } => args.iter().all(|a| self.irrefutable(*a)),
-                        _ => true,
-                    };
-                    single && args_ok
-                }
+    /// `p` as a deconstructed pattern for the exhaustiveness checker, or
+    /// `None` if it contains errors (already reported).
+    fn dpat(&self, p: PatId) -> Option<DPat> {
+        let ty = self.t.pat_ty(p);
+        if ty == Ty::ERROR {
+            return None;
+        }
+        let variant = self.t.pat_variant.get(&p).copied();
+        Some(match &self.m.pat(p).kind {
+            PatKind::Wild => DPat::wild(),
+            PatKind::Binding(_) => match variant {
+                Some(v) => DPat::new(Ctor::Variant(v), vec![]),
+                None => DPat::wild(),
             },
-            PatKind::Tuple(elems) => elems.iter().all(|e| self.irrefutable(*e)),
-            PatKind::Struct { fields, .. } => fields.iter().all(|f| self.irrefutable(f.pat)),
-            PatKind::Or(alts) => alts.iter().any(|a| self.irrefutable(*a)),
-            PatKind::Lit(_) | PatKind::Range(..) => false,
+            PatKind::Variant { args, .. } => {
+                let args = args.as_deref().unwrap_or(&[]);
+                let (_, def) = self.t.tcx.adt_of(ty)?;
+                let v = variant?;
+                if def.variants()[v as usize].fields.len() != args.len() {
+                    return None;
+                }
+                let fields = args.iter().map(|a| self.dpat(*a)).collect::<Option<_>>()?;
+                DPat::new(Ctor::Variant(v), fields)
+            }
+            PatKind::Tuple(elems) => {
+                let fields = elems.iter().map(|e| self.dpat(*e)).collect::<Option<_>>()?;
+                DPat::new(Ctor::Single, fields)
+            }
+            PatKind::Struct { fields, .. } => {
+                let (_, def) = self.t.tcx.adt_of(ty)?;
+                // One sub-pattern per declared field; unmentioned ones are `_`.
+                let mut subs = vec![DPat::wild(); def.fields().len()];
+                for f in fields {
+                    let i = def.field_index(f.name.sym)?;
+                    subs[i] = self.dpat(f.pat)?;
+                }
+                DPat::new(Ctor::Single, subs)
+            }
+            PatKind::Lit(PatLit::Bool(b)) => DPat::new(Ctor::Bool(*b), vec![]),
+            PatKind::Lit(l) => {
+                let v = lit_value(*l)?;
+                DPat::new(Ctor::Range(v, v), vec![])
+            }
+            PatKind::Range(lo, hi) => {
+                let (lo, hi) = (lit_value(*lo)?, lit_value(*hi)?);
+                if lo > hi {
+                    return None;
+                }
+                DPat::new(Ctor::Range(lo, hi), vec![])
+            }
+            PatKind::Or(alts) => {
+                let alts = alts.iter().map(|a| self.dpat(*a)).collect::<Option<_>>()?;
+                DPat::new(Ctor::Or, alts)
+            }
+        })
+    }
+
+    /// True if `p` matches every value of type `ty`. Patterns with errors
+    /// count as irrefutable, so they don't cause a second error.
+    pub(crate) fn irrefutable(&self, p: PatId, ty: Ty) -> bool {
+        match self.dpat(p) {
+            Some(d) => exhaust::is_irrefutable(&self.t.tcx, ty, &d),
+            None => true,
         }
     }
+
+    /// Reports a `match` that doesn't cover every value (E0401) and arms
+    /// that can never run (W0402).
+    fn check_arms(&mut self, scrut: ExprId, scrut_ty: Ty, arms: &[Arm]) {
+        if scrut_ty == Ty::ERROR {
+            return;
+        }
+        let Some(pats) = arms
+            .iter()
+            .map(|a| self.dpat(a.pat).map(|d| (d, a.guard.is_some())))
+            .collect::<Option<Vec<_>>>()
+        else {
+            return;
+        };
+        let report = exhaust::check_match(&self.t.tcx, scrut_ty, &pats);
+        for i in report.unreachable {
+            let span = self.m.pat(arms[i].pat).span;
+            self.err(
+                Diagnostic::warning("W0402", "unreachable pattern")
+                    .primary(span, "this arm can never run")
+                    .note("the arms above it already match every value it matches"),
+            );
+        }
+        if !report.missing.is_empty() {
+            let span = self.span(scrut);
+            let list = witness_list(&report.missing);
+            let msg = format!("non-exhaustive patterns: {list} not covered");
+            self.err(
+                Diagnostic::error("E0401", msg)
+                    .primary(span, "no arm matches these values")
+                    .hint(
+                        "add arms for the missing cases, or a `_ =>` arm to match everything else",
+                    ),
+            );
+        }
+    }
+
+    /// W0403 for an `if let` / `while let` whose pattern always matches.
+    fn check_let_cond(&mut self, pat: PatId, ty: Ty, what: &str, instead: &str) {
+        let Some(d) = self.dpat(pat) else {
+            return;
+        };
+        if ty == Ty::ERROR || !exhaust::is_irrefutable(&self.t.tcx, ty, &d) {
+            return;
+        }
+        let span = self.m.pat(pat).span;
+        self.err(
+            Diagnostic::warning("W0403", format!("irrefutable `{what}` pattern"))
+                .primary(span, "this pattern always matches")
+                .hint(instead.to_string()),
+        );
+    }
+}
+
+/// `` `A` ``, `` `A` and `B` ``, `` `A`, `B` and `C` ``, or the first
+/// three and "more" when the list was cut short.
+fn witness_list(missing: &[String]) -> String {
+    let quoted: Vec<String> = missing
+        .iter()
+        .take(exhaust::MAX_WITNESSES)
+        .map(|m| format!("`{m}`"))
+        .collect();
+    if missing.len() > exhaust::MAX_WITNESSES {
+        return format!("{} and more", quoted.join(", "));
+    }
+    match quoted.split_last() {
+        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
+        _ => quoted.join(""),
+    }
 }
 
 /// The value of an integer or `char` literal, for range checks.
```

Modify `crates/ferro_tests/tests/harness.rs`:

```diff
diff --git a/crates/ferro_tests/tests/harness.rs b/crates/ferro_tests/tests/harness.rs
index fbf0b98..260cdd4 100644
--- a/crates/ferro_tests/tests/harness.rs
+++ b/crates/ferro_tests/tests/harness.rs
@@ -16,8 +16,10 @@
 //!
 //! Each `expect-stderr` text must appear as a full line of stderr, in order.
 //!
-//! `tests/fail/*.fe`: must fail to compile with exactly the listed errors:
-//! `// error: E0201 @ 3` means error code E0201 with its primary label on line 3.
+//! `tests/fail/*.fe`: must produce exactly the listed errors and warnings:
+//! `// error: E0201 @ 3` means error code E0201 with its primary label on
+//! line 3, and `// warning: W0402 @ 7` a warning on line 7. A file with only
+//! warnings compiles. `tests/run` programs must compile without warnings.
 
 use std::path::{Path, PathBuf};
 use std::process::Command;
@@ -89,14 +91,19 @@ fn parse_expect(src: &str) -> Expect {
     }
 }
 
+/// The `// error:` and `// warning:` annotations, as (code, line).
 fn parse_errors(src: &str) -> Vec<(String, usize)> {
     let mut errors: Vec<(String, usize)> = src
         .lines()
-        .filter_map(|l| l.split_once("// error:").map(|(_, rest)| rest))
+        .filter_map(|l| {
+            l.split_once("// error:")
+                .or_else(|| l.split_once("// warning:"))
+                .map(|(_, rest)| rest)
+        })
         .map(|rest| {
             let (code, line) = rest
                 .split_once('@')
-                .expect("expected `// error: CODE @ LINE`");
+                .expect("expected `// error: CODE @ LINE` or `// warning: CODE @ LINE`");
             (
                 code.trim().to_string(),
                 line.trim().parse().expect("bad line number"),
@@ -118,7 +125,14 @@ fn run_one(path: &Path, out_dir: &Path, sanitize: bool, cc: &Option<String>) ->
         cc: cc.clone(),
     };
     match ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
-        Ok(()) => {}
+        Ok(w) if w.is_empty() => {}
+        Ok(w) => {
+            return Err(format!(
+                "{}: unexpected warnings:\n{}",
+                file.name,
+                ferro_driver::render_diagnostics(&w, &file)
+            ));
+        }
         Err(BuildError::Compile(d)) => {
             return Err(format!(
                 "{}: failed to compile:\n{}",
@@ -213,17 +227,11 @@ fn fail_tests() {
         let expected = parse_errors(&file.text);
         assert!(
             !expected.is_empty(),
-            "{}: no `// error:` annotations",
+            "{}: no `// error:` or `// warning:` annotations",
             file.name
         );
         let diags = match ferro_driver::check(&file, &mut Timings::default()) {
-            Ok(_) => {
-                failures.push(format!(
-                    "{}: compiled successfully but errors were expected",
-                    file.name
-                ));
-                continue;
-            }
+            Ok(fe) => fe.warnings,
             Err(d) => d,
         };
         let mut got: Vec<(String, usize)> = diags
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including the `exhaust` unit tests, `exhaustiveness.fe` and `exhaustive_lets.fe`. `ferro run` on a program with an unreachable arm prints `warning[W0402]` to stderr and still runs.

- [ ] **Step 5: Update the language documentation**

Complete chapter 9's exhaustiveness section, document warnings in chapters 10 and 11, and update the README.

Modify `docs/language/09-pattern-matching.md`:

````diff
diff --git a/docs/language/09-pattern-matching.md b/docs/language/09-pattern-matching.md
index cc49fd8..6cf87a4 100644
--- a/docs/language/09-pattern-matching.md
+++ b/docs/language/09-pattern-matching.md
@@ -101,7 +101,7 @@ The scrutinee is evaluated again before each iteration. `break` and `continue` w
 
 ## Patterns in `let`
 
-The left side of `let` is a pattern too, but it must match **every** possible value. This is called being *irrefutable*. Examples are `let (a, _) = pair`, `let Point { x, .. } = p`, and a variant of an enum that has only one variant. A pattern that can fail, such as `let Circle(r) = s` or `let 1 = n`, is E0403. Use `if let` or `match` for those.
+The left side of `let` is a pattern too, but it must match **every** possible value. This is called being *irrefutable*. Examples are `let (a, _) = pair`, `let Point { x, .. } = p`, and a variant of an enum that has only one variant. A pattern that can fail, such as `let Circle(r) = s` or `let 1 = n`, is E0403. Use `if let` or `match` for those. (See [below](#patterns-in-let-exactly) for how this is decided.)
 
 ## Matching through references
 
@@ -120,4 +120,45 @@ impl Event {
 
 ## Exhaustiveness
 
-*Coming next:* the compiler will check that every `match` covers every possible value. Until then, a `match` where no arm matches panics at run time with "entered unreachable code".
+A `match` must cover every possible value of its scrutinee. If some value isn't matched by any arm, the program doesn't compile (E0401), and the error shows example values that are missing:
+
+```
+error[E0401]: non-exhaustive patterns: `Shape.Empty` not covered
+ --> main.fe:2:11
+  |
+2 |     match s {
+  |           ^ no arm matches these values
+  = hint: add arms for the missing cases, or a `_ =>` arm to match everything else
+```
+
+The check understands every pattern form. Enum variants, `true`/`false` and tuples combine as you would expect. Integer and `char` ranges are checked exactly: `0..=99` and `101..=255` on a `u8` leave out `100`. A missing integer range that reaches the end of the type is written open-ended, as in `..=-1` or `1..`.
+
+Arms with a guard don't count towards covering values, because the guard might be false. Add an unguarded arm for those values too:
+
+```ferro
+match c {
+    Red => 0
+    Green if fancy => 1
+    Green => 2      // needed: the guarded arm may not run
+    Blue => 3
+}
+```
+
+An enum with no variants has no values, so `match x {}` on one is complete.
+
+### Unreachable arms
+
+An arm that can never run, because the arms above it already match everything it matches, is reported with warning W0402. The program still compiles:
+
+```ferro
+match s {
+    _ => 0
+    Empty => 1      // warning[W0402]: unreachable pattern
+}
+```
+
+An `if let` or `while let` whose pattern always matches gets warning W0403: use a plain `let`, or `loop`, instead.
+
+### Patterns in `let`, exactly
+
+The same analysis decides whether a `let` pattern is irrefutable (E0403). So `let (true, n) | (false, n) = pair` is accepted: together the two alternatives match every pair.
````

Modify `docs/language/10-the-ferro-tool.md`:

```diff
diff --git a/docs/language/10-the-ferro-tool.md b/docs/language/10-the-ferro-tool.md
index 3abc145..5ec596c 100644
--- a/docs/language/10-the-ferro-tool.md
+++ b/docs/language/10-the-ferro-tool.md
@@ -8,7 +8,9 @@ ferro <command> <file.fe> [options]
 |---|---|
 | `ferro run main.fe` | Compiles to a temporary executable and runs it. The exit status is the program's own. |
 | `ferro build main.fe` | Compiles to an executable named after the file (`./main`). |
-| `ferro check main.fe` | Reports errors without generating code. This is the fastest way to check a program. |
+| `ferro check main.fe` | Reports errors and warnings without generating code. This is the fastest way to check a program. |
+
+All three commands print warnings to stderr. Warnings don't change the exit status.
 
 | Option | Meaning |
 |---|---|
```

Modify `docs/language/11-errors.md`:

````diff
diff --git a/docs/language/11-errors.md b/docs/language/11-errors.md
index 9309a00..b766089 100644
--- a/docs/language/11-errors.md
+++ b/docs/language/11-errors.md
@@ -1,6 +1,6 @@
 # 11. Error reference
 
-Every compiler error has a code. Errors print in this format:
+Every compiler error and warning has a code. Errors print in this format:
 
 ```
 error[E0201]: cannot find value `x` in this scope
@@ -12,6 +12,8 @@ error[E0201]: cannot find value `x` in this scope
 
 The compiler reports as many independent errors as it can in one run.
 
+Warnings (codes starting with `W`) print the same way, but with `warning[...]`. They don't stop the program from compiling. `ferro run`, `build` and `check` print them to stderr.
+
 ## Lexing (E00xx)
 
 | Code | Meaning |
@@ -80,8 +82,16 @@ The other ownership errors arrive with Plan 3.
 
 | Code | Meaning |
 |---|---|
+| E0401 | A `match` that doesn't cover every value; the message lists missing values |
 | E0403 | A `let` pattern that doesn't match every value, e.g. `let Circle(r) = s` |
 | E0404 | An or-pattern whose alternatives bind different variables, e.g. `A(x) \| B` |
 | E0405 | A variant pattern with the wrong number of fields, e.g. `Circle(a, b)` |
 | E0406 | A pattern that binds the same name twice, e.g. `(x, x)` |
 | E0407 | An empty range pattern (`10..=1`), or a range of `bool`s |
+
+## Warnings (Wxxxx)
+
+| Code | Meaning |
+|---|---|
+| W0402 | An unreachable `match` arm: the arms above it already match everything it matches |
+| W0403 | An `if let` or `while let` whose pattern always matches |
````

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index e704f80..d85e2fd 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -37,7 +37,7 @@ $ ferro run fib.fe
 6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
-9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`
+9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, exhaustiveness
 10. [The `ferro` tool](10-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 11. [Error reference](11-errors.md): every compiler error code and what it means
 
@@ -55,7 +55,7 @@ $ ferro run fib.fe
 | Structs, methods, `impl`, `Self` | Implemented |
 | Enums with data | Implemented |
 | `match`, `if let`, `while let`, all pattern forms | Implemented |
-| Exhaustiveness and unreachable-arm checking | Planned (Plan 2) |
+| Exhaustiveness and unreachable-arm checking | Implemented |
 | Ownership, borrows (`&T`, `&mut T`), `Box` | Planned (Plan 3) |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: exhaustiveness (E0401 with witnesses), unreachable arms (W0402), irrefutable let checks, warnings in driver and harness"
```

---

## Done criteria for Plan 2

- [ ] All eight tasks are committed, each with its tests and docs.
- [ ] `cargo test --workspace` passes: run tests (cc and, if installed, tcc), sanitized run tests, fail tests, and unit tests.
- [ ] `CC=clang cargo test -p ferro_tests` passes too.
- [ ] `cargo clippy --workspace --all-targets` reports nothing and `cargo fmt --all -- --check` is clean.
- [ ] Every error and warning code the compiler can emit is listed in `docs/language/11-errors.md`, and `docs/language/README.md`'s status table marks structs, methods, enums, `match` and exhaustiveness as implemented.
