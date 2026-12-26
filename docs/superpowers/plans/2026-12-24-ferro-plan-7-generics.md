# Ferro Plan 7: Generics

**Goal:** Programs can write their own generic functions, types and `impl` blocks, with the bounds `Copy`, `Clone`, `Eq` and `Ord`.

**Spec:** [v0.2 design](../specs/2026-12-24-ferro-v0.2-design.md), section 2. **Reasoning, code locations and attack programs:** [generics notes](../specs/2026-12-24-ferro-v0.2-notes/generics.md). The spec wins where they differ. Known difference: an `impl` header may add bounds (`impl[K: Eq, V: Clone] Map[K, V]`).

## Constraints

- Every valid v0.1 program gives the same diagnostics, exit status and generated C as before, except for numbering.
- Every error is reported once, in the generic body or at the call, and never because of how a function is used elsewhere.
- No third-party crates. Clippy and fmt clean at every commit. ISO C11 output, clean under ASan and UBSan with gcc and clang. Builds with Rust 1.88 (no `if let` match guards).
- New codes: E0241, E0242, E0243.
- Matches on `TyKind`, `MethodRes`, `Callee` and similar enums that decide whether something is safe are exhaustive.

## Shared names

```rust
// ferro_syntax::ast
pub struct GenericParam { pub name: Ident, pub bounds: Vec<Ident> }
// `generics: Vec<GenericParam>` on FnDecl, StructDecl, EnumDecl and ImplDecl
// ImplDecl.ty: TypeExpr                 `impl Name` or `impl[T] Name[T]`
// ExprKind::TypeArgs(ExprId, Vec<ExprId>)   `f[int, bool]`: two or more items, or one that can only be a type
// ExprKind::Type(TypeExpr)                  an item that can only be a type, such as `&T`
// ExprKind::StructLit(ExprId, ..)       the name is an expression: `Name`, `Name[int]`
// `f[int]` with one item that is also an expression stays ExprKind::Index

// ferro_sema::ty
TyKind::Param(ParamId)
pub enum Bound { Copy, Clone, Eq, Ord }          // plan 9 adds the program's own traits
pub struct ParamDef { pub name: String, pub span: Span, pub bounds: Vec<Bound> }
pub struct TemplateId(pub u32);
pub struct AdtTemplate { pub name: String, pub span: Span, pub params: Vec<ParamId>, pub kind: AdtKind, pub builtin: Option<BuiltinEnum> }
// AdtDef.generic: Option<(TemplateId, Vec<Ty>)>
TyCtx::instance(&mut self, t: TemplateId, args: Vec<Ty>) -> Ty
TyCtx::subst(&mut self, ty: Ty, map: &HashMap<ParamId, Ty>) -> Ty
TyCtx::has_param(&self, ty: Ty) -> bool
TyCtx::satisfies(&self, ty: Ty, b: Bound) -> bool   // the one place that decides whether a bound holds

// ferro_sema::tables
// FnInfo.generics: Vec<ParamId>         the impl's parameters, then the function's own
// Tables.type_args: HashMap<ExprId, Vec<Ty>>   for each call of a generic function, keyed by the call

// ferro_fir
// Callee::Fn(usize, Vec<Ty>)            no type arguments for an ordinary function
// FirFn.generics: Vec<ParamId>
ferro_fir::mono::specialize(m: FirModule) -> Result<FirModule, Box<Diagnostic>>   // the result has no TyKind::Param in any function
```

## Tasks

| # | Task | Owns | After |
|---|---|---|---|
| 1 | Syntax | `ferro_syntax`, site highlighting; the smallest edits elsewhere to keep the build green | |
| 2 | Types: parameters, templates, instances, substitution, every type query; `Option` and `Result` on templates; exhaustiveness; the C generator skips types with parameters | `ferro_sema/src/{ty,exhaust}.rs`, `ferro_codegen_c/src/types.rs` | |
| 3 | Items and scopes, inference, explicit arguments, what a body may do with `T`, references as type arguments, endless and infinitely large types | `ferro_sema` | 1, 2 |
| 4 | Generic calls in FIR, lowering, `specialize`, growth check, operators on specialized types | `ferro_fir`, `ferro_borrowck`, `ferro_codegen_c`, `ferro_driver` | 2 |
| 5 | Attack tests, sanitized run tests, guide chapter, error reference, benchmark module | `tests`, `web`, `bench`, `examples` | 3, 4 |

Tasks 1 and 2 run in parallel, then 3 and 4. Plan 8 (`Rc`) starts beside 3 and 4.

**Operators on `T`.** `a == b` on `T: Eq` borrows both operands, because `T` isn't `Copy`. When `T` becomes `int`, the operands are still places that are read, so specialized FIR may hold `Eq` on borrowed places of any type that satisfies the bound. The validator and the C generator must accept that. The same goes for `Ord`, `.clone()` and `contains`.

## Done when

- [x] All attack programs of the notes are tests with the verdicts given there.
- [x] Generic run tests are clean under the sanitizers for `int`, `()`, `String`, `Box[int]`, `Vec[String]`, a struct and an enum.
- [x] A comparison with the previous branch shows no change for programs without generics.
- [x] The 50,000-line benchmark is no slower.
- [x] The guide has a chapter on generics.

## Results

- Checking the 50,000-line program takes 298 ms (median of 20 runs), against 351 ms for v0.1.0 on the same machine.
- Attack 9 (returning a reference) is reported twice: once for the return type, once for the `&` in the body.
- **Finite but huge programs.** A row of types or functions that each use the next one twice needs 2^n copies. More than 10,000 types from one declaration, or 10,000 copies of one function, is E0242. For functions this is only found by `build` and `run`, because `check` doesn't make the copies.
- **Two bugs from v0.1.0** turned up in the attacks and are fixed here, both with a use after free: `Box.new(reference)`, and `&mut {r}` for a reference `r`. Both are E0310 now.
