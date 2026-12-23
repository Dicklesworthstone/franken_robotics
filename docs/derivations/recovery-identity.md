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
  - `KA-1012`: rule 1 of N38b-27 (exact comparison of integer powers, and domain boundary `T_F < T_B`)

## Exact Derivation

The recovery ratio is `r_T = ln(T_B/T_W) / ln(T_B/T_F)`: the share of the speed-up of F over B that W reaches, on
the log scale, where speed-ups add. For `T_F < T_B` and a share `p/q` with `0 < p <= q`, multiplying by the positive
`q * ln(T_B/T_F)` and exponentiating gives

`r_T >= p/q` iff `(T_B/T_W)^q >= (T_B/T_F)^p` iff `T_W^q <= T_B^(q-p) * T_F^p`,

which is a comparison of rationals.

- At `p/q = 4/5` the condition is `T_W^5 <= T_B * T_F^4`. `T_F = T_B/32` and `T_W = T_B/16` give equality.
- With `T_F = (1/10)*T_B` it is `T_W <= 10^(-4/5)*T_B`. `0.1584^5 = 0.0000997...` is below `10^-4` and
  `0.1585^5 = 0.00010003...` is above it.
- If F is also at least ten times faster than W, then `T_B/T_F >= 10 * T_B/T_W`. Together with `r_T >= 4/5` this needs
  `T_B/T_F >= 10^5`. Below that a stratum cannot be a tie by this ratio and ten-fold against W.
- The linear share `(T_B - T_W)/(T_B - T_F)`, used until 2026-12-22, does not have this property: for 1000, 200 and 20
  it is `40/49 > 4/5` although F is ten times faster than W (`ADR-TENFOLD-01`).
- When `T_F >= T_B`, F has no gain over B, so there is `"no saving to recover"` and `r_T` is undefined.
- When `T_W < T_F < T_B`, `T_B/T_W > T_B/T_F` so `r_T > 1`.
