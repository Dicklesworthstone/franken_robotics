+++
rows = ["KA-1016"]
carrier = "N39a-09"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::level_series_exact (N39-KA)",
]
+++

# Ten-Fold Committed Submission Level Series at α = 0.05 (`level-series-0.05`, KA-1016)

- **Section:** `§39.3, §24.13` (carrier `N39a-09`; separate `α = 0.05` card of general identity `KA-760`)
- **Tolerance rules (N38b-27):**
  - `KA-1016`: rule 1 of N38b-27 (exact rationals `1/40, 1/120, 1/240, 1/400, 1/600` and `(1/20)·m/(m + 1)`)

## Exact Derivation

For `α = 1/20` and `α_i = α / [i·(i + 1)] = (1/20)·(1/i - 1/(i + 1))`:
- `i = 1..5`: `1/40, 1/120, 1/240, 1/400, 1/600`.
- Telescoping spent budget after `m` submissions: `Σ_{i=1..m} α_i = (1/20)·(1 - 1/(m + 1)) = (1/20)·m/(m + 1) < 1/20`.
- Negative control: reopening a campaign must not reset the mission-and-campaign-keyed submission index (otherwise submission 6 spends `1/40` again).
