+++
[[row]]
id = "KA-942"
carrier = "BD-367"
pending = "BD-367"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-367)", "traction_known_answers::ka_traction_late_rows_recompute (N18-KA)"]
+++

# Response-Batch Cholesky Flop-Count Identity (KA-942)

- **Section:** `§18.19` | **Owner gate:** `GATE-TRAC-11` | **Due:** `M4`
- **Tier / sites:** `G0` · `host`
- **Carriers:** `BD-367`

## Derivation

For $n = 96$ unknowns: Cholesky factorisation costs $n^3/3 = 294{,}912$ flops and each triangular back-solve pair costs $2n^2 = 18{,}432$ flops.
- Full solve per column: $313{,}344$ flops; for $m = 64$ columns, $20{,}054{,}016$ flops.
- Shared single factor + $64$ solves: $294{,}912 + 64 \cdot 18{,}432 = 1{,}474{,}560$ flops.
- Exact speedup ratio: $20{,}054{,}016 / 1{,}474{,}560 = 68/5 = 13.6$.
- Threshold for $10\times$: $R(m) = \frac{17m}{16 + m}$; $R(22) = 374/38 = 9.8421 < 10$, $R(23) = 391/39 = 10.0256 \ge 10$.
- Against a baseline that also factors once, the ratio is identically $1$.
