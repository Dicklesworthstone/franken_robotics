+++
[[row]]
id = "KA-799"
tests = ["frob-kernels::conditioning::ka_799_kappa_hat_lower_bound_and_newton_error (BD-179)", "frob-conformance::conditioning::ka_799_gate_spark_18_certificate (N21b-38)"]
carrier = "BD-179, N21b-38, N35-29, N35-27"
pending = "BD-179"
+++

# Cholesky-Diagonal Conditioning Lower Bound (`num-conditioning-kappa-hat`, KA-799)

- **Authority:** §35.10, §35.15, Appendix M.34, `N35-KA`, `OPEN-NUM-4`.
- **Owner:** `GATE-SPARK-18` (M2).
- **Classification:** `DESIGN` (threshold and refinement count frozen by `N35-29`).

## Derivation

For a symmetric positive-definite matrix `A = L * L^T`, every diagonal entry `L_ii` satisfies `sigma_min(L) <= L_ii <= sigma_max(L)` (since `L_ii = e_i^T L e_i <= ||L||_2` and `1/L_ii = (L^-1)_ii <= ||L^-1||_2`). Therefore `kappa_hat = (max_i L_ii / min_i L_ii)^2 <= (sigma_max(L) / sigma_min(L))^2 = kappa_2(A)`. Over `10^4` contact states per reference robot, `kappa_hat` never exceeds `kappa_2` computed in `f64`, and the `f32` Newton-step relative error against `f64` stays within `10 * kappa_2 * u` (and within `10^-3` on near-rigid states under the `stiff` profile).

## Negative control

None stated at plan time; remains `obligation: control` until `N38b-34` registers its M2 proposal.
