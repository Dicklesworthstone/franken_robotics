+++
[[row]]
id = "KA-788"
tests = ["frob-conformance::decision_equivalence::ka_788_boundary_sensitive_discordance (N35-09)", "frob-conformance::decision_equivalence::ka_788_gate_spark_16_discordant_pair (BD-177)"]
carrier = "N35-09, BD-177, N35-12"
pending = "N35-09"
+++

# Boundary-Sensitive Decision Discordance (`num-boundary-discordance`, KA-788)

- **Authority:** §35.4, §35.14, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-16` (M2).
- **Classification:** `DESIGN`.

## Derivation

For task success predicate `x >= 1 m`, placement A terminates at `x_A = 1.0000001 m` (pass) and placement B terminates at `x_B = 0.9999999 m` (fail). The absolute state separation is `|x_A - x_B| = 2 * 10^-7 m`, well inside any kinematic tolerance envelope, yet the task verdicts disagree. Decision equivalence therefore classifies the pair as discordant and marks both placements `boundary-sensitive`.

## Negative control

A state-only comparison inspects `|x_A - x_B| = 2 * 10^-7 m`, reports agreement, and silently misses the flipped task decision.
