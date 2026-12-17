+++
rows = ["KA-615"]
carrier = "N24a-10"
pending = "N24a-10"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24a-10, BD-190)"]
+++
# Docking Boundary Comparator Known Answer (KA-615)

- **Section:** `§24.10`, `§24.16` | **Owner gate:** `GATE-ARENA-03` | **Due:** `M1`
- **Tier / site:** `G1 · host, cuda, metal` | **Tolerance:** `exact`
- **Carriers:** `N24a-10`, `BD-190`

## Analytic Derivation

- At exact dyadic rationals `U = 3/4` and `eps = 5/16`, the two worlds' readings coincide (`separation = 0`), so a strict inequality comparator `<` must return `fail`.
- Across the 65,536-case boundary screen, the `2^-21` fast-path guard routes near-boundary cases to exact arithmetic with zero misclassifications.
