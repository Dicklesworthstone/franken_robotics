+++
rows = ["KA-594"]
carrier = "N24a-05"
pending = "N24a-05"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24a-05, BD-121, N24c-10)"]
+++
# Requirement Normalization Known Answer (KA-594)

- **Section:** `§24.5`, `§24.16` | **Owner gate:** `GATE-ARENA-03` | **Due:** `M1`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact` (unitless rational margins)
- **Carriers:** `N24a-05`, `BD-121`, `N24c-10` (battery row 6)

## Analytic Derivation

- Clearance margin `0.02 m` divided by clearance scale `0.10 m` gives `(2/100)/(1/10) = 1/5 = 0.2`.
- In millimetres, `20 mm / 100 mm = 1/5 = 0.2` identically.
- Thermal margin `3 K` divided by thermal scale `10 K` gives `3/10 = 0.3`.
- Because `0.2 < 0.3`, the clearance atom binds under both SI metre and millimetre units.
- **Negative control:** composing unnormalized raw margins yields `min(0.02, 3) = 0.02` in metres (clearance binds) but `min(20, 3) = 3` in millimetres (thermal binds), flipping the binding atom.
