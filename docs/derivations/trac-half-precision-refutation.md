+++
[[row]]
id = "KA-423"
carrier = "N18b-27"
pending = "N18b-27"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-27)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Half-Precision Contact Factor Refutation (KA-423)

- **Section:** `§18.12` | **Owner gate:** `GATE-TRAC-10` | **Due:** `M2`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N18b-27`

## Derivation

For a rank-one contact Delassus operator of size $3 \times 16 = 48$ with proximal shift $\rho = 10^{-2}\,\mathrm{tr}(W)/48$:
- Exact condition number: $\kappa = 1 + 48/0.01 = 4{,}801$.
- IEEE-754 binary16 unit round-off $u_{16} = 2^{-11} = 1/2048 \approx 4.8828\times 10^{-4}$ gives exact $\kappa u_{16} = 4801/2048 = 2.344238\ldots > 1$ (iterative refinement fails to contract).
- Cost ratios $9k/n$: $9\cdot 7/27 = 7/3 = 2.333$ ($2.3$), $9\cdot 6/35 = 54/35 = 1.543$ ($1.5$), $9\cdot 6/18 = 3.0$.
- Half-precision requests return `FROB-REF-245`.
Owner-set negative controls (N18b-27): permissive `f16`→`f32` fallback; using $u_{16} = 2^{-10}$ gives $4801/1024 = 4.688$.
