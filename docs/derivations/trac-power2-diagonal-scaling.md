+++
[[row]]
id = "KA-422"
carrier = "N18b-25, BD-156"
pending = "N18b-25"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-25, BD-156)"]
+++

# Power-of-Two Diagonal Scaling Bit Identity (KA-422)

- **Section:** `§18.12 (PO-TRAC-03, GATE-TRAC-10)` | **Owner gate:** `GATE-TRAC-10` | **Due:** `M2`
- **Tier / sites:** `G3` · `host, referee, strict, lockstep, cuda, metal`
- **Carriers:** `N18b-25, BD-156`

## Derivation

Multiplying a symmetric positive-definite matrix $H$ by a diagonal power-of-two matrix $S = \mathrm{diag}(2^{k_i})$ shifts only IEEE-754 exponents (exact, zero mantissa rounding absent overflow/underflow), so $\mathrm{chol}(S H S) = S\,\mathrm{chol}(H)$ bit for bit (`PO-TRAC-03`, `GATE-TRAC-10`; Newton-step `f32`/`f64` error $\le 0.5\%$ default / $5\%$ near-rigid; over-bound cards return `FROB-REF-244`).
Owner-set negative control (N18b-25): decimal scaling $10^{-\lceil\log_{10}\rceil}$ perturbs mantissas and breaks bit identity.
