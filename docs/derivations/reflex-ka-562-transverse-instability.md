+++
rows = ["KA-562"]
tests = ["frob-gait::conformance::n22a_32_antisymmetric_block_catches_unstable_multiplier_and_marks_fixk_incomplete"]
carrier = "N22a-31, N22a-32, N22a-38, N22c-03"
+++

# Reflex Known Answer `KA-562` (`reflex-ka-562-transverse-instability`)

- **Section:** §22.9.2, §22.16
- **Owner gate:** GATE-GAIT-01
- **Tier / sites:** `G1` · host
- **Due:** `M4`
- **Carrying beads:** N22a-31, N22a-32, N22a-38, N22c-03

## Case and Truth

- **Case:** Planted transverse instability: x_dot = -x, y_dot = +y with symmetry y -> -y, period T
- **Truth:** On Fix(K) = {y = 0} multiplier is exp(-T) (0.3678794 at T=1); full-space antisymmetric multiplier is exp(+T) = 2.7182818 > 1
- **Negative control:** Symmetry-restricted computation calls the orbit stable and must be marked incomplete (N22a-31, N22a-32, N22a-38, N22c-03)

## Derivation

System $\dot{x}=-x, \dot{y}=+y$ under symmetry $y \mapsto -y$ has $\text{Fix}(K)=\{y=0\}$ multiplier $e^{-T}$ ($0.3678794$ at $T=1$) and transverse antisymmetric multiplier $e^{+T}$ ($2.7182818 > 1$). DESIGN tolerance proposal: $10^{-8}$ relative.
