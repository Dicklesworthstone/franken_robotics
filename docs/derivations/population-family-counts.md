+++
rows = ["KA-1010"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
]
+++

# Ten-Fold Population Family Counts (`population-family-counts`, KA-1010)

- **Section:** `§39.20, Appendix D.9` (owner `GATE-TENFOLD-10`)
- **Tolerance rules (N38b-27):**
  - `KA-1010`: rule 1 of N38b-27 (exact integers `32, 46, 49, 182`)

## Exact Derivation

1. Rare-tail visibility bound `n >= ln(1/α) / ln(1.1)`:
   - `α = 0.05`: `ln(20) / ln(1.1) = 31.434...` -> `n = 32`
   - `α = 0.0125`: `ln(80) / ln(1.1) = 45.988...` -> `n = 46`
   - `α = 0.01`: `ln(100) / ln(1.1) = 48.329...` -> `n = 49`
2. Bounded paired-contrast Hoeffding lower bound `X̄ - 11·H·√(ln(1/α) / (2n))` on the all-fast sample (`X̄ = H`, range `11·H`):
   `1 - 11·√(ln(20) / (2n)) >= 0` iff `n >= 121·ln(20) / 2 = 181.2416...` -> `n = 182` (nonnegative at `182`, negative at `181`).
