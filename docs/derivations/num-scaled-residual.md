+++
[[row]]
id = "KA-798"
tests = ["frob-conformance::num_known_answers::ka_798_scaled_residual_verdict (N35-30)", "frob-kernels::scale::ka_798_scaled_stopping_criterion (BD-156)"]
carrier = "N35-30, BD-156"
pending = "N35-30"
+++

# Scaled Residual Convergence Check (`num-scaled-residual`, KA-798)

- **Authority:** §35.10, §35.14, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-TRAC-10` (M2; `BD-156`).
- **Classification:** `DESIGN`.

## Derivation

For `H = diag(1, 10^-8)` and residual `r = (0, 10^-7)`, the true error in the second unknown is `delta_x_2 = r_2 / H_22 = 10^-7 / 10^-8 = 10` (order-one failure). Under the exact power-of-two scaling rule of `KA-797`, `D = diag(1, 2^13) = diag(1, 8,192)`, giving scaled residual `D * r = (0, 8,192 * 10^-7) = (0, 8.192 * 10^-4)`. The plan's decimal illustration `D = diag(1, 10^4)` gives `(0, 10^-3)` (carried alongside the exact rule, not a disagreement). Both exceed the `10^-6` stopping tolerance and fail as required.

## Negative control

An unscaled absolute residual test compares `||r|| = 10^-7 <= 10^-6` and falsely reports convergence despite an error of `10` in the second unknown.
