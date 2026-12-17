+++
rows = ["KA-618"]
carrier = "N24b-14"
pending = "N24b-14"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24b-14, N24b-21, N24c-08)"]
+++
# Sequential Peeking Inflation Known Answer (KA-618)

- **Section:** `§24.12`, `§24.16` | **Owner gate:** none (carrying bead `N24b-14` records no gate) | **Due:** `M1`
- **Tier / site:** `G0 · host` | **Tolerance:** `printed-digits(3)` (`13/256` exact rational)
- **Carriers:** `N24b-14`, `N24b-21`, `N24c-08`

## Analytic Derivation

- Exact rational dynamic programming over null symmetric Bernoulli pairs (`p = 1/2`) absorbing at the first look `k` whose exact one-sided binomial tail `P(Bin(k, 1/2) >= s) <= 0.05`:
  - `k = 8`: exact `13/256 = 5.078125% -> 5.08%` (first rejection possible at `k = 5, s = 5`, then `k = 6..8`).
  - `k = 16`: `8.76%`.
  - `k = 32`: `12.9%`.
  - `k = 64`: `17.4%`.
