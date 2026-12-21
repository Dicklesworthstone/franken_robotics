+++
rows = ["KA-1000", "KA-1001"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
  "ka_tenfold_registry::registry::tenfold_rows::tolerance_reasons_name_rules (N39-KA)",
]
+++

# Ten-Fold Fixture C Warm-Regime Amortization (`tenfold-warm-c`, KA-1000, KA-1001)

- **Section:** `§39.17` (owner `GATE-TENFOLD-03`)
- **Fixture file:** `crates/frob-conformance/fixtures/tenfold/fixture_c_warm.json`
- **Fixture digest:** `fixture_blake3 = blake3:358fd4c9afe351286d7c61e226d3940cf3c7157afdc5907cbf01a7f2455cc8c5`
- **Tolerance rules (N38b-27):**
  - `KA-1000`: rule 1 of N38b-27 for exact rationals and rule 2 of N38b-27 for decimals printed to three places (`printed-digits(3)`)
  - `KA-1001`: rule 1 of N38b-27 (exact integer crossover `N* = 5` and exact rational at `N = 10`)

## Exact Arithmetic Derivation

Standing asset build costs `S_A = 14,400 s`, `S_B = 0 s`; per-amendment restricted mean times `b̄ = 4,050 s`, `ā = 470 s`.
`R_warm(N) = (S_B + N·b̄) / (S_A + N·ā) = 4,050·N / (14,400 + 470·N)`.

- **`KA-1000` (warm ratios):**
  - `N = 1`: `4,050 / 14,870 = 405/1,487 ≈ 0.27236` (printed `0.272`).
  - `N = 10`: `40,500 / 19,100 = 405/191 ≈ 2.12042` (printed `2.120`).
  - `N = 100`: `405,000 / 61,400 = 2,025/307 ≈ 6.59609` (printed `6.596`).
  - Asymptotic limit (`N -> ∞`): `4,050 / 470 = 405/47 ≈ 8.61702` (printed `8.617`).
- **`KA-1001` (crossover):**
  `S_A + N·ā <= S_B + N·b̄` iff `14,400 <= 3,580·N` iff `N >= 14,400/3,580 = 720/179 ≈ 4.0223`, so smallest integer `N* = 5`.
  Warm verdict is evaluated at `N = 10`, where the class measures `405/191 ≈ 2.12`.
