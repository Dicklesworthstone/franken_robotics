# ADR-SPARK-03: Three Kernel Classes (Floating, Exact-Integer, Guarded)

## Status

accepted

## Decision

1. Every Spark kernel belongs to exactly one of three kernel classes: **floating**, **exact-integer**, or **guarded** (single-precision fast path with derived error bound and exact fallback).
2. A strict predicate or a digest is never computed in bare floating point.
3. Kernel representation class is chosen before stage placement and recorded in the kernel manifest (`frob.kernel/1`).

## Reason

A recorded plan-time pilot mislabelled 23,890 of 65,536 near-boundary cases when using a bare `f32` comparison and mislabelled zero cases with exact integers. Choosing the representation class before placement eliminates silent branch divergence across CPU, CUDA, and Metal.

## Alternatives rejected

- Tuned floating-point epsilons around decision boundaries.
- Bare `f32`/`f64` floating-point comparisons for strict predicates or digests.

## Enforcement

- `FROB-REF-252` (select lint refusing bare floating-point strict predicates and digests)
- `PO-SPARK-02` (guarded-kernel error-bound derivation proof obligation)
- `GATE-SPARK-08` (exact and guarded boundary-corpus gate)

## Governed beads

- `BD-053` (`frob-kir`: exact and guarded predicate classes, select lint, error-bound derivation)
- `BD-030` (exact-integer kernel primitives and boundary corpus)
- `N21a-17` (guarded single-precision kernels with exact fallback)
- `N21a-22` (representation selection prior to placement)

## Revisit when

- A fourth kernel representation class (such as fixed-point `q16_16` / `q32_32` piloted in `N21a-26` if an embedded target is planned) requires formal lowering and boundary proof rules.
