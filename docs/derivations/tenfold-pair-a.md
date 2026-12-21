+++
rows = ["KA-996", "KA-997", "KA-998", "KA-999", "KA-1021"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::fixture_a_closes (N39-KA)",
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
]
+++

# Ten-Fold Fixture A Single-Pair Phase Ledger (`tenfold-pair-a`, KA-996 to KA-999, KA-1021)

- **Section:** `§39.17` (`KA-996` to `KA-999`, owner `GATE-TENFOLD-03`), `§39.7, §39.17` (`KA-1021`, carrier `N39a-36`)
- **Fixture files:**
  - `crates/frob-conformance/fixtures/tenfold/fixture_a_arm_b.json` (`fixture_blake3 = blake3:0bd21db45428509a3c15c23162d400c53edaaa642efd24ff6146d2c8c96394eb`)
  - `crates/frob-conformance/fixtures/tenfold/fixture_a_arm_a.json` (`fixture_blake3 = blake3:cd02509d0af242c67805d44268efcb755925d8403bd5794f83a95e1f9d1441f3`)
- **Tolerance rules (N38b-27):**
  - `KA-996`: rule 1 of N38b-27 (exact rational `6`)
  - `KA-997`: rule 1 of N38b-27 (exact rationals `41/75` and `75/34`)
  - `KA-998`: rule 1 of N38b-27 (exact rationals `7/60` and `60/7`)
  - `KA-999`: rule 1 of N38b-27 (exact rationals `2/75`, `75/73`, and `10/9`)
  - `KA-1021`: rule 1 of N38b-27 (exact per-phase rationals `164/5`, `45`, `0`, and `n/a`)

## Exact Arithmetic Derivation

Cold pair at `H = 14,400 s` across the thirteen exclusive phases (B then A, in seconds):
`author` 900/600, `propose` 1,080/360, `check` 240/20, `synthesize` 0/0, `compile` 540/12,
`screen` 0/96, `train` 4,920/150, `evaluate` 360/60, `qualify` 0/40, `certify` 0/0,
`diagnose` 600/30, `wait` 180/42, `adjudicate` 180/90; `unattributed` 0/0.

- **`KA-996` (pair ratio and closure, INV-TENFOLD-04):**
  `Σ B = 9,000 s`, `Σ A = 1,500 s`, ratio `9,000 / 1,500 = 6`.
  Control (DESIGN): omitting `wait` and `adjudicate` yields `8,640 / 1,368 = 120/19 ≈ 6.316`, outside exact tolerance.
- **`KA-997` (training removed):**
  Rival training share `4,920 / 9,000 = 41/75 ≈ 54.67%`; removing it leaves `4,080 s` and caps speedup at `9,000 / 4,080 = 75/34 ≈ 2.206`.
  Control: arm A's own training share is `150 / 1,500 = 1/10`, giving wrong ceiling `10/9 ≈ 1.11`.
- **`KA-998` (unremovable floor):**
  Arm A `author + propose + adjudicate = 600 + 360 + 90 = 1,050 s`, which is `1,050 / 9,000 = 7/60 ≈ 11.67%` of arm B's clock; cap `9,000 / 1,050 = 60/7 ≈ 8.571`.
- **`KA-999` (small 2.67% phase):**
  Rival `check` is `240 / 9,000 = 2/75 ≈ 2.67%`; removing it caps gain at `1 / (1 - 2/75) = 75/73 ≈ 1.027`, below the 10% fundability threshold where `1 / 0.9 = 10/9 ≈ 1.11`.
- **`KA-1021` (per-phase ratio, N39a-36):**
  `train = 4,920/150 = 164/5 = 32.8`, `compile = 540/12 = 45`, `screen = 0/96 = 0`; zero-over-zero phases (`synthesize`, `certify`) print `n/a` (never `0` or `NaN`).
