+++
[[row]]
id = "KA-803"
tests = ["frob-conformance::numerics_licence::ka_803_pairing_variance_and_lyapunov_time (N35-08)"]
carrier = "N35-08, N35-07"
pending = "N35-08"
+++

# Paired-Difference Variance and Divergence Horizon (`num-pairing-arithmetic`, KA-803)

- **Authority:** §35.3, Appendix M.34, `N35-KA`.
- **Owner:** empty (no gate cited at plan time; executed by `N35-08`).
- **Classification:** `DESIGN`.

## Derivation

1. For two equal-variance arms with correlation `rho`, `Var(X - Y) = 2 * sigma^2 * (1 - rho)`. Dropping pair correlation from `rho = 0.95` to `rho = 0.50` multiplies the required episode count for the same confidence width by `(1 - 0.50) / (1 - 0.95) = 0.50 / 0.05 = 10` (exact rational `10`).
2. Under chaotic divergence at Lyapunov exponent `lambda`, a single-precision 1-ulp initial perturbation (`2^-24`) grows to `O(1)` at horizon `t = ln(2^24) / lambda = 24 * ln(2) / lambda = 16.6355323334... / lambda`, rounded to two decimal places as `16.64 / lambda` seconds.

## Negative control

None stated at plan time; remains `obligation: control` until `N38b-34` registers its M2 proposal.
