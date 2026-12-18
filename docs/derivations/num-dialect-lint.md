+++
[[row]]
id = "KA-805"
tests = ["frob-kir::dialect_lint::tests::lint_rejects_transcendental (BD-013)", "frob-kir::dialect_lint::tests::lint_rejects_fma_explicit (BD-013)", "frob-kir::dialect_lint::tests::lint_accepts_reference_skeleton (BD-013)", "frob-kernels::prelude::dialect_sources_are_clean (BD-013)", "frob-kernels::prelude::prelude_bad_dialect_fixtures_all_rejected (BD-013)"]
carrier = "N35-18, BD-013"
+++

# Shared-Dialect and Kernel Build-Time Lint (`num-dialect-lint`, KA-805)

- **Authority:** §35.6, Appendix M.34, `N35-KA`, `BD-013`, `N35-18`.
- **Owner:** empty (no gate cited at plan time; executed by `BD-013` and `N35-18`).
- **Classification:** `DESIGN`.

## Derivation

To prevent non-portable rounding across CUDA, Metal, and CPU backends, the static dialect and kernel lint rejects `mul_add` / explicit FMA, `sin`, `cos`, `exp`, `ln`, `powf` (and their C/CUDA/Metal counterparts `fmaf`, `sinf`, `rsqrt`, etc.), and fast-math/contraction flags at build time with `FROB-REF-251`. IEEE-754 `sqrt` is correctly rounded to 0.5 ulp across all target backends and is permitted.

## Negative control

None stated at plan time; remains `obligation: control` until `N35-18` registers its corpus of one planted file per banned construct, each rejected with `FROB-REF-251`.
