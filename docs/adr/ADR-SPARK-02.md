# ADR-SPARK-02: Shared C-Dialect Skeletons and Dimension-Typed Kernel IR

## Status

accepted

## Decision

1. Hand-written kernel skeletons use one shared C-dialect source (`BD-013`, `N21a-10`) compiled for `batch-cpu`, CUDA, and Metal.
2. Derived arithmetic is represented in the kernel intermediate representation (`frob-kir`, schema `frob.kir/1`), which adds bounded loops and resource metadata while preserving dimension typing.
3. The IR and shared dialect contain no sine, cosine, transcendental helpers, fused multiply-add (`fma`), or approximate/fast-math modes.
4. Prior-art notice: "one kernel source for several backends" is prior art and is not a claim of this project. The narrower claim — arithmetic derived once, emitted for three backends, with measured disagreement stored per kernel — may be made only after `GATE-SPARK-02` passes.
5. If `KILL-KIR` fires at M2, this ADR is amended (arithmetic becomes hand-written while the shared-dialect skeleton pattern remains unchanged), never deleted.

## Reason

The shared C-dialect pattern already works across the suite; introducing a second source language or backend-specific fast-math intrinsics would double the verification surface that must stay inside a single determinism class.

## Alternatives rejected

- Slang shading/compute language.
- A custom Rust-to-PTX compiler.
- `rust-gpu`, CubeCL, or Burn as kernel authoring frontends.
- A kernel IR with built-in transcendentals, automatic FMA fusion, and an approximate math mode.

## Enforcement

- `FROB-REF-251` (shared-dialect lint refusing banned constructs, FMA, fast-math, transcendentals, and grid-wide barriers)
- `PO-SPARK-01`, `PO-SPARK-03` (IR emission and dimension-typing proof obligations)
- `GATE-SPARK-00`, `GATE-SPARK-02` (three-backend compilation and CPU-versus-device agreement gates)
- `KILL-KIR` (derivation toolchain kill gate)

## Governed beads

- `BD-013` (shared-dialect prelude v0 and dialect lint)
- `BD-018` (`frob-kir` v0 straight-line programs, emitters, dimension checker)
- `N21a-10` (hand-written shared-dialect skeletons)
- `N21a-13` (pilot C-14: derived kernel arithmetic on three M0 bodies)
- `N21a-16` (`frob-kir` bounded loops and resource metadata)
- `BD-221` (`KILL-KIR` decision reading)

## Revisit when

- `KILL-KIR` fires at M2 (amend to hand-written arithmetic while retaining shared-dialect skeletons).
- A future determinism tier requires a strictly scoped IR extension backed by proof obligations and start-up canaries.
