+++
rows = ["KA-621", "KA-1015"]
carrier = "N24b-06"
pending = "N24b-06"
tests = [
  "known_answers_arena::arena_registry_loads (N24-KA; carriers: N24b-06, N24b-15, N24b-16, BD-259)",
  "ka_tenfold_registry::registry::tenfold_rows::retry_cost_limit (N39-KA)",
  "ka_tenfold_registry::registry::tenfold_rows::shared_fixtures (N39-KA)",
]
+++
# Qualification Retry Cost Known Answer (KA-621)

- **Section:** `§24.13` | **Owner gate:** `GATE-ARENA-05` | **Due:** `M1`
- **Shared fixture note:** accepts downstream `same_as = "KA-621"` rows sharing this fixture (including `N39-KA` at M3)
- **Tier / site:** `G1 · host` | **Tolerance:** `printed-digits(3)` (exact for counts `99, 178, 328, 478`)
- **Carriers:** `N24b-06`, `N24b-15`, `N24b-16`, `BD-259`
- **Control obligation:** `none stated` (owed to `N38b-33`)

## Analytic Derivation

- For `alpha = 0.05` and `alpha_i = alpha / [i*(i + 1)]`, relative sample cost `ln(1/alpha_i) / ln(1/alpha)`:
  - `i = 1`: `ln(40)/ln(20) = 1.231378 -> 1.23`; `n_tie = ceil(ln(0.025/4)/ln(0.95)) = 99`; preferring count at `n = 64` is `478` of `2,145`.
  - `i = 10`: `ln(2,200)/ln(20) = 2.568889 -> 2.57`; `n_tie = ceil(ln(0.05/440)/ln(0.95)) = 178`.
  - `i = 100`: `ln(202,000)/ln(20) = 4.078149 -> 4.08`.
  - `i = 500`: `ln(5,010,000)/ln(20) = 5.149984 -> 5.15`; `n_tie = ceil(ln(0.05/1,002,000)/ln(0.95)) = 328`.

## Ten-Fold Harness Alias (`KA-1015`, `same_as = "KA-621"`)

- **`KA-1015`** (`N39-KA`, `§39.3, §24.13`, `same_as = "KA-621"`, carriers `N39a-06`, `N39a-09`): states the large-`p*` retry-cost limit `ln(α_i) / ln(0.05)` (`1.23, 2.57, 4.08, 5.15` at `i = 1, 10, 100, 500`); the integer-size ratios at `p* = 0.99` give `1.23, 2.56, 4.07, 5.13`, missing `2.57, 4.08, 5.15`.
- **Tolerance rule:** **rule 2 of N38b-27** (`printed-digits(3)`, half a unit in the last printed digit `±0.005`, matching `KA-621`; constant-level control ratio `1` vs `1.23` is rejected).

What the control gives (`N38b-33`, `KA-621`, `NC-2672`, `frob-conformance/nc-2672`, due `M1`): spending a constant significance level `alpha` at every retry request instead of `alpha_i = alpha / (i * (i + 1))` holds the retry cost ratio at `1.00` throughout instead of `1.23, 2.57, 4.08, 5.15`.
