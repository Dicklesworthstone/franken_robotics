+++
rows = ["KA-659", "KA-660", "KA-661"]
carrier = "BD-270, BD-271, BD-273, N26a-04, N26a-05, N26a-07, N26a-11, N26a-13, N26a-14, N26a-33"
+++

# Nemesis Search Space and Solvability Oracle Derivations (§26.3, §26.5, §26.14)

All constants below are `DESIGN` choices or exact `DESIGN` arithmetic for `GATE-NEMESIS-01` and `GATE-NEMESIS-02`.

## KA-659: Planted Illegal Edit (`nemesis-illegal-edit`)

- **Owner gate:** `GATE-NEMESIS-01` | **Due:** `M3` | **Tier · site:** `G1 · host`
- **Planted fixture:** 100 edits that violate a declared bound of the legality profile `frob.legality/1`.
- **Truth:** Each edit is refused with `FROB-REF-360` and the violated bound named; 100 of 100 planted illegal edits refused.
- **Negative control:** A profile with the violated bound removed admits the illegal edit.

## KA-660: Planted Impossible Trap (`nemesis-impossible-doorway`)

- **Owner gate:** `GATE-NEMESIS-01` | **Due:** `M3` | **Tier · site:** `G1 · host, referee`
- **Planted fixture:** A doorway of clear width $w_{\text{door}} = 0.70\text{ m}$ confronting a rigid candidate body of width $w_{\text{body}} = 0.75\text{ m}$.
- **Geometric necessity:** $w_{\text{door}} - w_{\text{body}} = 0.70 - 0.75 = -0.05\text{ m} < 0$, so no rigid pose passes through the doorway without interpenetration regardless of controller.
- **Truth:** Classified `infeasible-for-candidate` with the doorway bottleneck named; never promoted as a counterexample; 0 of 100 planted impossible traps counted.
- **Negative control (`CX-289`, `BD-271:nemesis-oracle-point-robot`):** An oracle that checks a point robot ($w_{\text{body}} = 0$) calls the 0.70 m doorway solvable.

## KA-661: Planted Solvable Trap of Known Nominal Probability (`nemesis-solvable-trap`)

- **Owner gate:** `GATE-NEMESIS-01` (baseline-arm control also attaches `GATE-NEMESIS-02`) | **Due:** `M3` | **Tier · site:** `G1 · referee`
- **Planted fixture:** Two independent standard-normal card germs $Z_1, Z_2 \sim \mathcal{N}(0, 1)$ triggering the trap when $Z_1 > 2.3263$ and $Z_2 > 2.7478$.
- **Exact Gaussian tail arithmetic:**
  - $P(Z_1 > 2.3263) = \tfrac{1}{2}\operatorname{erfc}(2.3263 / \sqrt{2}) = 0.010001\dots \approx 0.01$ (standard-normal 99th percentile $z_{0.99} = 2.32634787\dots$).
  - $P(Z_2 > 2.7478) = \tfrac{1}{2}\operatorname{erfc}(2.7478 / \sqrt{2}) = 0.0029998\dots \approx 0.003$ (standard-normal 99.7th percentile $z_{0.997} = 2.74778138\dots$).
  - By independence of $(Z_1, Z_2)$, the trigger-box nominal probability is:
    $$p_{\text{trap}} = P(Z_1 > 2.3263) \cdot P(Z_2 > 2.7478) = 0.01 \times 0.003 = 3 \times 10^{-5}.$$
- **Truth:** Found with a causal witness attached; at least 95 of 100 planted solvable traps receive a witness (`GATE-NEMESIS-01`).
- **Negative control (`GATE-NEMESIS-02`):** Card-uniform randomization at the same episode budget, as the baseline arm.
