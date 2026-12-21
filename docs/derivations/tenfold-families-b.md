+++
rows = ["KA-992", "KA-993", "KA-994", "KA-995", "KA-1017"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::fixture_b_sums (N39-KA)",
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
]
+++

# Ten-Fold Fixture B Six-Family Reference (`tenfold-families-b`, KA-992 to KA-995, KA-1017)

- **Section:** `§39.17` (`KA-992` to `KA-995`, owner `GATE-TENFOLD-03`), `§39.7, §39.20` (`KA-1017`, carrier `N39a-28`)
- **Fixture file:** `crates/frob-conformance/fixtures/tenfold/fixture_b_families.json`
- **Fixture digest:** `fixture_blake3 = blake3:09dd22bd97037dc486481fd95de9c6f2564fe4b388651989d1a24d1901ec4ea3`
- **Tolerance rules (N38b-27):**
  - `KA-992`: rule 1 of N38b-27 (exact rational `45/17`)
  - `KA-993`: rule 1 of N38b-27 (exact per-family rationals `6, 7, 48/7, 54/7, 13/16, 9`)
  - `KA-994`: rule 1 of N38b-27 (exact rationals `15/4 = 3.75` and `6`)
  - `KA-995`: rule 1 of N38b-27 (exact count and verdict rule)
  - `KA-1017`: rule 1 of N38b-27 (exact rational bootstrap indices and endpoints)

## Exact Arithmetic Derivation

Six synthetic families at deadline `H = 14,400 s` with `(T_B, T_A)` pairs:
`(9,000, 1,500)`, `(6,300, 900)`, `(14,400 c, 2,100)`, `(5,400, 700)`, `(11,700, 14,400 c)`, `(7,200, 800)`.

- **`KA-992` (pooled ratio):**
  `Σ min(T_B, H) = 9,000 + 6,300 + 14,400 + 5,400 + 11,700 + 7,200 = 54,000 s`;
  `Σ min(T_A, H) = 1,500 + 900 + 2,100 + 700 + 14,400 + 800 = 20,400 s`;
  `R̂ = 54,000 / 20,400 = 45/17 ≈ 2.6470588` (printed `2.647`).
  Controls: arithmetic mean of per-family ratios is `6.2307` (prints `6.23`); dropping censored family 5 yields `42,300 / 6,000 = 141/20 = 7.05`.
- **`KA-993` (per-family ratios):**
  `9,000/1,500 = 6`, `6,300/900 = 7`, `14,400/2,100 = 48/7 ≈ 6.857` (lower bound because arm B is censored),
  `5,400/700 = 54/7 ≈ 7.714`, `11,700/14,400 = 13/16 = 0.8125`, `7,200/800 = 9`.
- **`KA-994` (completion ceiling):**
  One miss in six (`q = 1/6`): `Σ min(T_A, H) >= 14,400`, so `R̂ <= 54,000 / 14,400 = 15/4 = 3.75` on these rival times, and `<= 1/q = 6` on any rival times bounded by `H`.
- **`KA-995` (verdict under floor):**
  `n = 6 < 10` confirmatory floor, and the exact binomial guard at `n = 6` requires `6` of `6` families above `5`, whereas only `5` of `6` exceed `5` (family 5 is `13/16`). Under a registered cell with these proportions the verdict is `withdrawn`.
- **`KA-1017` (FACT — seeded family bootstrap reference, N39a-28):**
  Seed `39`, `B = 10,000` family resamples on Fixture B: `p_0 = 9,569/20,000`, `k_L = 398`, `k_U = 9,380`, `L = 612/469` (printed `1.304`), `U = 126/17` (printed `7.412`).
  Source: planning-time seeded bootstrap (`N39a-28`); to be re-run or re-read before a gate cites it.
