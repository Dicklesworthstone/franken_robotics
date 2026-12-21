+++
rows = ["KA-1008"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
]
+++

# Ten-Fold Two Estimands on 25 Serial Missions (`two-estimands-25`, KA-1008)

- **Section:** `§39.20, Appendix D.9` (owner `GATE-TENFOLD-10`)
- **Fixture file:** `crates/frob-conformance/fixtures/tenfold/two_estimands_25.json`
- **Fixture digest:** `fixture_blake3 = blake3:d93175cd6374c674d08348a66712b34d2e1889ecce5b34f59c5705085d86e1c7`
- **Tolerance rules (N38b-27):**
  - `KA-1008`: rule 1 of N38b-27 (exact rationals `625/62` and `300/31`)

## Exact Derivation

25 serial missions with deadline `H = 100 s`:
- Rival arm B: `25` missions × `50 s` each = `1,250 s`, `25` accepted (`rate_B = 25 / 1,250 = 1/50`).
- Candidate arm A: `24` missions × `1 s` accepted + `1` timeout charged `100 s` unaccepted = `124 s`, `24` accepted (`rate_A = 24 / 124 = 6/31`).
- Time-ratio estimand: `R_time = 1,250 / 124 = 625/62 ≈ 10.080645` (printed `10.081`, above 10).
- Rate-ratio estimand: `R_rate = (24/124) / (25/1,250) = (6/31) × 50 = 300/31 ≈ 9.677419` (printed `9.677`, below 10).
