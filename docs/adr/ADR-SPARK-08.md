# ADR-SPARK-08: Survivor-Only Bit-Identical Kernel Specialization

## Status

accepted

## Decision

1. Per-design kernel specialization (constant folding and loop unrolling) is built **only** for surviving candidate designs, **only** when our own measured step profile clears the optimization-funding screen (`N21a-27`), and **only** when proved bit-identical to the generic data-driven kernel.
2. Generic data-driven kernels remain the default execution path; sparsity in constraint assembly and solve is carried as data and measured separately.

## Reason

An incumbent step trace caps recursion-only per-design specialization near 1.2x speedup while incurring roughly 96 s of cold compile latency per specialized design. Restricting specialization to long-lived survivors and requiring bit-identity prevents compile-time regressions and silent numerical drift.

## Alternatives rejected

- Generating specialized per-design kernels on the default simulation path (ceiling 1.19x to 1.25x with ~96 s cold compile overhead).
- Allowing specialized kernels to deviate numerically from the generic kernel.

## Enforcement

- `INV-SPARK-09` (bit-identity between specialized and generic kernels)
- `FROB-REF-613` (refusal on specialization bit-divergence or unprofiled default specialization)
- `GATE-SPARK-14` (specialized-kernel bit-identity and speedup gate)
- `KILL-SPECIALIZE` (kill gate: fall back to data-driven generic kernels only)

## Governed beads

- `BD-371` (specialized kernels for survivors at `GATE-SPARK-14`)
- `N21c-17` (pilot: three kernel arms on 12-joint quadruped at 8,192 worlds)
- `N21c-18` (first reading of `KILL-SPECIALIZE`)

## Revisit when

- `KILL-SPECIALIZE` fires at first reading (`N21c-18`) or final reading (`BD-371`), retiring per-design specialization in favor of generic data-driven kernels.
- Measured profile data on our own solver shows a survivor workload clearing the funding threshold with positive net wall-clock gain.
