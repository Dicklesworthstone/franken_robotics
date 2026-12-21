+++
rows = ["KA-1002", "KA-1003", "KA-1004", "KA-1020"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::binomial_tails_exact (N39-KA)",
]
+++

# Ten-Fold Exact Binomial Sign Guard and Holm Levels (`exact-guard`, KA-1002 to KA-1004, KA-1020)

- **Section:** `§39.17, §39.7` (`KA-1002` to `KA-1004`, owner `GATE-TENFOLD-03`), `§39.7, §39.18` (`KA-1020`, carrier `N39a-34`)
- **Tolerance rules (N38b-27):**
  - `KA-1002`: rule 1 of N38b-27 (exact binomial integer arithmetic over `2^n`)
  - `KA-1003`: rule 1 of N38b-27 (exact binomial arithmetic over `2^24` at `α/4 = 1/80`)
  - `KA-1004`: rule 1 of N38b-27 (exact rational `1/16`)
  - `KA-1020`: rule 1 of N38b-27 (exact rationals `1/60`, `1/40`, `1/20`)

## Exact Arithmetic Derivation

Under `H_0: p = 1/2`, the exact upper tail is `P(X >= k) = (Σ_{j=k..n} C(n, j)) / 2^n`.

- **`KA-1002` (critical counts at `α = 1/20`):**
  `5/5` (`1/32 = 0.03125`), `6/6` (`1/64 = 0.015625`), `7/8` (`9/256 = 0.03515625`),
  `10/12` (`79/4,096 = 0.019287`), `12/16` (`2,517/65,536 = 0.038406`),
  `17/24` (`536,155/16,777,216 ≈ 0.03196`, whereas `16/24` is `1,271,626/16,777,216 ≈ 0.07579 > 0.05`),
  `22/32` (`107,594,213/4,294,967,296 ≈ 0.025051`, whereas `21/32` is `236,618,693/4,294,967,296 ≈ 0.055092 > 0.05`).
- **`KA-1003` (Holm across 4 cells, `α/4 = 1/80 = 0.0125`):**
  At `n = 24`, `P(X >= 18) = 190,051/16,777,216 ≈ 0.01133 <= 1/80`, whereas `P(X >= 17) ≈ 0.03196 > 1/80`.
- **`KA-1004` (`m = 4` refusal):**
  `P(X >= 4) = 1/16 = 0.0625 > 1/20`; no count reaches `α = 0.05`, so a 4-family confirmatory cell is refused.
- **`KA-1020` (Holm levels after one of four cells opens descriptive, `k = 3`, N39a-34):**
  Levels `α/3 = 1/60 ≈ 0.016667`, `α/2 = 1/40 = 0.025`, `α/1 = 1/20 = 0.05`.
