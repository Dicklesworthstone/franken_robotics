+++
[[row]]
id = "KA-796"
tests = ["frob-conformance::num_known_answers::ka_796_cholesky_power2_equivariance (N35-30)", "frob-kernels::conditioning::ka_796_cholesky_po_num_02 (BD-179)"]
carrier = "BD-179, N21b-38, N35-30"
pending = "BD-179"
+++

# Power-of-Two Cholesky Equivariance (`num-cholesky-power2-scale`, KA-796)

- **Authority:** §35.10, §35.14, Appendix M.34, `N35-KA`, `PO-NUM-02`.
- **Owner:** `GATE-SPARK-18` (M2).
- **Classification:** `DESIGN`.

## Derivation

Let `D = diag(2^(k_1), ..., 2^(k_n))` be a diagonal matrix of exact powers of two and `H` be symmetric positive definite. Absent exponent overflow or subnormal underflow, every intermediate product, subtraction, division, and `sqrt` in Cholesky factorization `chol(D * H * D)` carries the exact same IEEE-754 significand bits as `chol(H)` with exponents shifted by `k_i` (`fl(2^a * x) = 2^a * x` exactly, and `sqrt(2^(2a) * x) = 2^a * sqrt(x)` exactly). Hence `chol_fl(D * H * D) == D * chol_fl(H)` bit-for-bit across `10^4` test matrices per backend (`PO-NUM-02`, `GATE-SPARK-18`).

## Negative control

Scaling by `10` (which carries factor `5`, not a power of two) introduces significand rounding differences between `chol_fl(D * H * D)` and `D * chol_fl(H)`, breaking bit-identity.
