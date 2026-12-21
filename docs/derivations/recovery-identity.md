+++
rows = ["KA-1012"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
]
+++

# Ten-Fold Three-Arm Recovery Identity (`recovery-identity`, KA-1012)

- **Section:** `§39.22, Appendix D.9` (owner `GATE-TENFOLD-13`)
- **Tolerance rules (N38b-27):**
  - `KA-1012`: rule 1 of N38b-27 (exact rational threshold `7/25 = 0.28` and domain boundary `T_F < T_B`)

## Exact Derivation

Recovery ratio `r_T = (T_B - T_W) / (T_B - T_F)`:
- With `T_F = (1/10)·T_B`: denominator is `(9/10)·T_B`. Then `r_T >= 4/5` iff `T_B - T_W >= (4/5)·(9/10)·T_B = (18/25)·T_B` iff `T_W <= (7/25)·T_B = 0.28·T_B`.
- When `T_F >= T_B`, denominator `T_B - T_F <= 0`, so there is `"no saving to recover"` and `r_T` is undefined (never divided by a non-positive saving).
- When `T_W < T_F < T_B`, numerator exceeds denominator so `r_T > 1`.
