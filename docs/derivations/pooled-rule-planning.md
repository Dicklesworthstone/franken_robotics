+++
rows = ["KA-1019"]
carrier = "N39a-33"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
  "ka_tenfold_registry::registry::tenfold_rows::tolerance_reasons_name_rules (N39-KA)",
]
+++

# Ten-Fold Pooled-Rule Planning Table (`pooled-rule-planning`, KA-1019)

- **Section:** `§39.7, §39.18` (carrier `N39a-33`; re-run by pilot `N39b-16` at `M7`)
- **Label:** `FACT` — planning-time Monte Carlo simulation (`N39a-33`), omitting completion non-inferiority; to be re-run or re-read before a gate cites it (`N39b-16`).
- **Tolerance rules (N38b-27):**
  - `KA-1019`: rule 4 of N38b-27 (numerical-method / Monte Carlo budget `0.015`)

## Planning Table (`P(ten-fold)` at true ratio `5 / 7 / 8.5 / 10 / 12 / 15 / 20`; `P(withdrawn)` at `2 / 3 / 5`)

- `m = 24, s = 0.5`: `0.000 / 0.002 / 0.08 / 0.50 / 0.94 / 1.00 / 1.00` and `1.00 / 0.50 / 0.000`
- `m = 24, s = 0.8`: `0.000 / 0.03 / 0.20 / 0.49 / 0.83 / 0.98 / 1.00` and `0.98 / 0.50 / 0.005`
- `m = 12, s = 0.8`: `0.002 / 0.05 / 0.19 / 0.39 / 0.65 / 0.89 / 0.98` and `0.93 / 0.50 / 0.03`
- `m = 6, s = 0.8`: `0.006 / 0.05 / 0.12 / 0.23 / 0.38 / 0.57 / 0.77` and `0.86 / 0.49 / 0.08`
- `m = 4` (`s = 0.8` for withdrawn rates; `ten-fold` unreachable for any `s`): `0.81 / 0.50 / 0.13`
- Negative control: setting the median per-family ratio to `R` instead of the ratio of means moves `P(withdrawn)` at `R = 3` (`m = 24, s = 0.8`) near `0.07` rather than `0.50`.
