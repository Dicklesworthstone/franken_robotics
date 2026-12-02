# ADR-SPARK-10: Split-Product Double-Float Accumulators and Start-Up Compiler Canaries

## Status

accepted

## Decision

1. Double-float (`f32dd`) accumulators use the explicit Dekker/Veltkamp split product (splitter `4097`, 17 floating-point operations) rather than a fused multiply-add (`fma`).
2. Every device backend proves at start-up, via the `K-canary` probe suite (`N21b-36`), that its target compiler preserved the error-free transformations (`TwoSum` and split `TwoProd`) without algebraic reassociation or FMA contraction. A failing canary refuses device execution with `FROB-REF-609`.

## Reason

Fused multiply-add is banned in batched Spark kernels to keep CPU, CUDA, and Metal arithmetic inside a single reproducible semantics. If a backend compiler silently folds or reassociates an error-free transformation, compensation terms vanish with no runtime error; a start-up canary turns silent miscompilation into a deterministic refusal.

## Alternatives rejected

- The FMA-based 3-operation `TwoProd` used in the suite's renderer (depends on hardware FMA semantics banned by `ADR-SPARK-02`).
- Trusting compiler optimization flags without runtime start-up verification on the target driver.

## Enforcement

- `FROB-REF-609` (start-up `K-canary` refusal when error-free transformations are folded or broken)
- `FROB-REF-251` (shared-dialect lint banning FMA intrinsics)
- `GATE-SPARK-02` (CPU-versus-device numerical agreement gate)
- `KILL-D1` (cross-backend floating-kernel bit-equality kill gate)

## Governed beads

- `N21a-21` (`frob-kir`: `f32dd` pair, error-free sum, split product with splitter 4097, lowering without fusing)
- `N21b-36` (`frob-kernels`: `f32dd` accumulators and start-up canaries `K-canary`)
- `BD-017`, `BD-176` (cross-backend floating divergence ledger and `KILL-D1`)

## Revisit when

- `KILL-D1` fires and floating-kernel cross-backend agreement policy is revised.
- A new compiler or ISA requires additional start-up canary probes to rule out newly introduced algebraic rewrites.
