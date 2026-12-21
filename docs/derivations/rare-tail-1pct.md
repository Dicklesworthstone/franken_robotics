+++
rows = ["KA-891", "KA-1009", "KA-1011"]
tests = [
  "known_answers_delivery::rare_tail_numbers (N41-KA)",
  "known_answers_delivery::arithmetic_rows_recomputed (N41-KA)",
  "known_answers_delivery::shared_fixtures (N41-KA)",
  "ka_tenfold_registry::registry::tenfold_rows::shared_fixtures (N39-KA)",
  "ka_tenfold_registry::registry::tenfold_rows::tolerance_reasons_name_rules (N39-KA)",
]
+++

# Rare-Tail 1% Suite Arm Known Answer (KA-891)

- **Allocation block:** `KA-891` (`N41-KA`, `§41.5`, `§45.12`)
- **Fixture:** `rare-tail-1pct` (shared with `N39-KA`'s ten-fold rare-tail row via the higher-number `same_as` rule: whichever row receives the higher allocated KA number carries `same_as` naming the lower; `N41-KA` lands first at `M0` and writes this derivation file, and `N39-KA` appends its row id)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `printed-digits(4)` — **rule 2 of N38b-27: printed digits** (`10.98`, `1.8215` to 4 decimal places, `0.78568` to 5 decimal places, `20` exact)
- **Label:** `DESIGN`
- **Due:** `M3` (`N41-31`)

## Exact Arithmetic Derivation

- Deadline `1,000 s`; rival runtime constant `20 s`; candidate runtime `1 s` on `99%` (`99/100`) of families and `999 s` on `1%` (`1/100`) of families.
- Candidate mean:
  `(99/100) * 1 + (1/100) * 999 = (99 + 999) / 100 = 1098 / 100 = 10.98 s` (exact).
- Population speedup ratio:
  `20 / (1098 / 100) = 2000 / 1098 = 1000 / 549 = 1.82149362477...` -> `1.8215` to 4 decimal places.
- Probability a 24-family sample misses the 1% tail completely:
  `(99/100)^24 = 0.785678140807...` -> `0.78568` to 5 decimal places.
- On any tail-missing sample every family has candidate `1 s` and rival `20 s`, so a percentile bootstrap reports ratio `20 / 1 = 20`.
- Protected by planted control `CX-622` (`N41-CX`).

## Ten-Fold Harness Rows (`KA-1009`, `KA-1011`)

- **`KA-1009`** (`N39-KA`, `§39.20, Appendix D.9`, owner `GATE-TENFOLD-10`, `same_as = "KA-891"`): higher-numbered peer of `KA-891` (`1009 > 891`), carrying `same_as = "KA-891"` on fixture `rare-tail-1pct`. Tolerance: **rule 2 of N38b-27** (`printed-digits(4)`: `1.8215` to `10^-4`, `0.78568` to `10^-5`).
- **`KA-1011`** (`N39-KA`, `§39.20, Appendix D.9`, owner `GATE-TENFOLD-10`, `FACT`): 2,000 simulated campaigns of 24 families on this rare-tail population; the bounded paired-contrast test certifies ten-fold in `0`, while the percentile bootstrap certifies it in `78.6% ± 3 points` (`0.786 ± 0.03`). Tolerance: **rule 4 of N38b-27** (Monte Carlo budget `± 3 percentage points = 0.03`, exact count `0` on contrast test). Source: planning computation; to be re-run or re-read before a gate cites it when `GATE-TENFOLD-10` is measured through `N39b-22`'s harness.
