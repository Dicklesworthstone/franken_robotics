+++
rows = ["KA-1013"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
]
+++

# Ten-Fold Phase Ablation Accounting Bounds (`ablation-bounds`, KA-1013)

- **Section:** `§39.22` (owner `GATE-TENFOLD-13`)
- **Tolerance rules (N38b-27):**
  - `KA-1013`: rule 1 of N38b-27 (exact rationals `10/7`, `10/3`, `70/73`, `73/70`, `2/3`)

## Exact Derivation

1. Unremoved training share `s = 7/10`:
   - Keeping training caps any ablation removing the complementary `1 - s` at `1 / s = 10/7 ≈ 1.4286` (printed `1.43`).
   - Removing training completely caps gain at `1 / (1 - s) = 10/3 ≈ 3.3333` (printed `3.33`).
2. 50 designs at `35 min` training and `1.5 min` agent time each:
   - Training = `50 × 35 = 1,750 min`; agent = `50 × 1.5 = 75 min`; total = `1,825 min`.
   - Training share = `1,750 / 1,825 = 70/73 ≈ 95.89%` (printed `95.9%`).
   - Information alone (eliminating agent time) is capped at `1,825 / 1,750 = 73/70 ≈ 1.0429` (printed `1.04`).
   - Adding acquisition at `45 s = 0.75 min` per design (`37.5 min` total): agent share of `(agent + acquisition)` is `75 / (75 + 37.5) = 75 / 112.5 = 2/3`.
