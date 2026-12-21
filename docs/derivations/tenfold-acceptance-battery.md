+++
rows = ["KA-1014"]
carrier = "N39a-06"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::battery_sizes (N39-KA)",
]
+++

# Ten-Fold Acceptance Battery Sizes (`tenfold-acceptance-battery`, KA-1014)

- **Section:** `§39.3, §24.13` (carrier `N39a-06`)
- **Tolerance rules (N38b-27):**
  - `KA-1014`: rule 1 of N38b-27 (exact integers `n_i = ceil(ln(α_i) / ln(p*))`)

## Exact Derivation

With zero allowed failures and submission levels `α_i = 0.05 / [i·(i + 1)]` (and single-test level `α = 0.05`), the minimum battery size is `n_i = ceil(ln(α_i) / ln(p*))`:

- `p* = 0.99`: single-test `299`; submissions `1, 2, 3, 10` -> `368, 477, 546, 766`.
- `p* = 0.9`: submissions `1, 2, 3, 10` -> `36, 46, 53, 74`.
- `p* = 0.9999`: single-test `29,956`; submission `10` (`α_10 = 0.05/110`) -> `76,959`.
