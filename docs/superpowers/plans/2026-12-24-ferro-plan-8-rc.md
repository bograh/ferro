# Ferro Plan 8: `Rc[T]`

**Goal:** Programs can share a value between several owners with `Rc[T]`. Everything works except `Rc[dyn Trait]`, which comes with plan 11.

**Spec:** [v0.2 design](../specs/2026-12-24-ferro-v0.2-design.md), section 6. **Reasoning and attack programs:** [traits notes](../specs/2026-12-24-ferro-v0.2-notes/traits.md), section 7 and programs A3 and A10.

## Constraints

- Programs that don't use `Rc` give the same diagnostics, exit status and generated C as before. That includes programs with a type or variable of their own called `Rc`.
- The rules of plans 1 to 7 still hold: no third-party crates, clippy and fmt clean at every commit, ISO C11 output, clean under ASan and UBSan with gcc and clang, builds with Rust 1.88.
- No new error codes.
- Plan 7 changes the same files at the same time, so the new code goes into new files and the changes elsewhere stay small.

## Shared names

```rust
// ferro_sema
TyKind::Rc(Ty)
TyCtx::rc_inner(&self, ty: Ty) -> Option<Ty>
pub enum RcFn { New, TryUnwrap, PtrEq, Count }
MethodRes::Rc(RcFn)            // `r.clone()` is MethodRes::Clone, as for every type

// ferro_fir
Callee::Rc(RcFn)               // the types come from the arguments and the destination
```

`Callee::Rc` is a call, like the methods of `Vec`, and holds no types. So specialization and the borrow checker have nothing to do for it.

## Tasks

### 1. Types (`ferro_sema/src/ty.rs`, `endless.rs`, `exhaust.rs`)

- [ ] `TyKind::Rc`, with an answer to every question about types. It is never `Copy`, always needs a drop, has no empty value, holds its contents on the heap (so a type may contain itself through it), and patterns don't look into it.
- [ ] `Rc[T]` is `Clone` for every `T`: only the handle is copied.
- [ ] `deref_mutability` gives `Some(false)` as soon as an `Rc` is on the way.

### 2. The checker (`ferro_sema/src/rc.rs`, small arms elsewhere)

- [ ] The name `Rc` gives way to the program's own types and variables.
- [ ] The four functions. `Rc.count` and `Rc.ptr_eq` take references, through boxes too.
- [ ] Everything reached through an `Rc` is read-only (E0302) and can't be moved out (E0305), with messages that name the `Rc`.
- [ ] `&Rc[T]` is passed as `&T`, never as `&mut T`.
- [ ] An `Rc` can't hold a reference (E0310).

### 3. Lowering and C (`ferro_fir/src/lower/rc.rs`, `ferro_codegen_c`)

- [ ] The pointer points at the value. A 16-byte header before it, in the same allocation, holds the count.
- [ ] Clone raises the count; drop lowers it, and the last one drops the contents and frees the memory.

### 4. Tests and docs

- [ ] Run tests for sharing, containers, a shared tree, a persistent list, `try_unwrap`, counts, drop flags and self-assignment, all under the sanitizers.
- [ ] Fail tests for every rule of task 2, with A3 and A10 of the notes.
- [ ] A guide chapter, the error reference, syntax highlighting, and `examples/rc.fe`.

## Done when

- [ ] All tests pass with gcc and clang.
- [ ] The comparison with the state before this plan shows no difference for programs without `Rc`.
- [ ] An attack round of at least 40 programs finds no write through a shared handle, no use after free, no double free and no leak.
