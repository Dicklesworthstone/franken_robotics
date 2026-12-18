+++
[[row]]
id = "KA-797"
tests = ["frob-conformance::num_known_answers::ka_797_kscale_power_of_two (N35-30)", "frob-kernels::scale::ka_797_kscale_diagonal_bounds (BD-156)"]
carrier = "BD-156, N35-30"
pending = "N35-30"
+++

# Exact Diagonal Power-of-Two Scaling (`num-kscale-diagonal`, KA-797)

- **Authority:** §35.10, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-TRAC-10` (M2; `BD-156` scaling gate).
- **Classification:** `DESIGN`.

## Derivation

Write `H_ii = m * 2^(e_i)` with `m in [1, 2)` and integer binary exponent `e_i = floor(log2(H_ii))`. Setting `D_ii = 2^(-ceil(e_i / 2))` gives scaled diagonal `D_ii^2 * H_ii = m * 2^(e_i - 2 * ceil(e_i / 2))`:

- If `e_i = 2k` is even, `e_i - 2k = 0`, so `D_ii^2 * H_ii = m in [1, 2)`.
- If `e_i = 2k - 1` is odd, `e_i - 2k = -1`, so `D_ii^2 * H_ii = m / 2 in [1/2, 1)`.
- In both cases `D_ii^2 * H_ii in [1/2, 2)` with zero significand rounding.

Worked example: `H_ii = 10^-8`. Since `2^-27 = 7.45058...e-9 <= 10^-8 < 2^-26 = 1.49011...e-8`, we have `e = -27`, `ceil(-27 / 2) = -13`, `D = 2^13 = 8,192`, and `D^2 * H_ii = 2^26 * 10^-8 = 67,108,864 * 10^-8 = 0.67108864` (`0.671`).

## Negative control

None stated at plan time; remains `obligation: control` until `N38b-34` registers its M2 proposal.
