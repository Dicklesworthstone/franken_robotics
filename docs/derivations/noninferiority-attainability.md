+++
rows = ["KA-1018"]
carrier = "N39a-30"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::noninferiority_counts (N39-KA)",
]
+++

# Ten-Fold Non-Inferiority Attainability at Margin 0.05 (`noninferiority-attainability`, KA-1018)

- **Section:** `§39.7, §39.20` (carriers `N39a-30`, `N39a-31`)
- **Tolerance rules (N38b-27):**
  - `KA-1018`: rule 1 of N38b-27 (exact integer counts `59, 93, 124, 153`, plus outward bound `-0.1174` at `m = 24`)

## Exact Derivation

Exact one-sided binomial test of `H_0: p_worse >= 0.05` at level `α = 0.05`:
`P(Bin(m, 1/20) <= W) = (Σ_{j=0..W} C(m, j) · 19^(m - j)) / 20^m < 1/20`.

- `W = 0`: `m = 59` (`(19/20)^59 ≈ 0.04849 < 0.05 <= (19/20)^58 ≈ 0.05105`).
- `W = 1`: `m = 93`.
- `W = 2`: `m = 124`.
- `W = 3`: `m = 153`.
- At `m = 24` with `W = 0`, the best attainable lower bound on completion difference is `-(1 - 0.05^(1/24)) = -0.117346...` -> printed outward `-0.1174`, which cannot clear `-0.05`.
