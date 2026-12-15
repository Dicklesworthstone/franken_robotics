+++
[[row]]
id = "KA-547"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_padding_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "phylum_bucket_planner_padding (BD-171)", "phylum_padding_overhead_bounds (N17a-04)"]
carrier = "BD-171, N17a-04"
+++

# Size-Bucket Padding Overhead $\Omega_p$ (`spark-padding-overhead`, KA-547)

- **Authority:** §21.11, Appendix M.20, `N21-KA` Notes 1, 4, and 6.
- **Classification:** `DESIGN arithmetic`.
- **Tolerance:** `to-set` (carrier `BD-171` / `N17a-04` sets numeric tolerance before gate citation).

## Exact Rational Derivation

For a bucket of capacity $L_{\max}$ and member sizes $L \le L_{\max}$ with mean-to-max ratio $r = \mathbb{E}[L] / L_{\max} \in (0, 1]$, the order-$p$ padding overhead is
$$\Omega_p = \frac{L_{\max}^p}{\mathbb{E}[L^p]}, \qquad \frac{1}{r} \le \Omega_p \le r^{-p}$$
(by Jensen's inequality $\mathbb{E}[L]^p \le \mathbb{E}[L^p] \le L_{\max}^{p-1}\mathbb{E}[L]$ for $p \ge 1$).

### 1. Even 50/50 mix of $L \in \{18, 35\}$, $L_{\max} = 35$
- $r = 26.5 / 35 = 53/70$.
- $p = 1$: $\Omega_1 = 35 / 26.5 = 70 / 53 \approx 1.3208$ (`1.32`).
- $p = 2$: $\mathbb{E}[L^2] = (324 + 1225)/2 = 774.5$, $\Omega_2 = 1225 / 774.5 = 2450 / 1549 \approx 1.5817$ (`1.58`).
- $p = 3$: $\mathbb{E}[L^3] = (5832 + 42875)/2 = 24353.5$, $\Omega_3 = 42875 / 24353.5 = 85750 / 48707 \approx 1.7605$ (`1.76`).
- Bounds check: $1/r = 70/53 \approx 1.321 \le \Omega_p \le (70/53)^p$.

### 2. Skewed 90/10 mix ($90\%$ at $18$, $10\%$ at $35$), $L_{\max} = 35$
- $\mathbb{E}[L] = 0.9 \cdot 18 + 0.1 \cdot 35 = 19.7$, $r = 197/350$.
- $p = 1$: $\Omega_1 = 35 / 19.7 = 350 / 197 \approx 1.7766$ (`1.78`, printed `1.8`).
- $p = 2$: $\mathbb{E}[L^2] = 0.9 \cdot 324 + 0.1 \cdot 1225 = 414.1$, $\Omega_2 = 12250 / 4141 \approx 2.9582$ (`2.96`, printed `3.0`).
- $p = 3$: $\mathbb{E}[L^3] = 0.9 \cdot 5832 + 0.1 \cdot 42875 = 9536.3$, $\Omega_3 = 428750 / 95363 \approx 4.4960$ (`4.50`, printed `4.5`).

### 3. Worst-member bucket bounds
- Worst member $L = 25$ in a $36$ bucket: $\Omega_1 \le 36/25 = 1.44$, $\Omega_3 \le (36/25)^3 = 46656/15625 = 2.985984$ (`2.99`).
- Worst member $L = 33$ in a $48$ bucket: $\Omega_1 \le 48/33 = 16/11 \approx 1.4545$ (`1.45`), $\Omega_3 \le (48/33)^3 = 4096/1331 \approx 3.0774$ (`3.08`, printed `3.1`).

## Reconciliation Note 1 (36-bucket vs 48-bucket and `OPEN-SPARK-3`)

The chapter text quotes the worst case of the 36 bucket (25 degrees of freedom) and the appendix row quotes the 48 bucket (33 degrees of freedom). Both are exact arithmetic and both are entered. The default capacity set is itself stated two ways in the plan (`{12, 18, 24, 36, 48, 64}` and `{12, 18, 24, 32, 48, 64}`); this registry stores the general formula and all four worked cases, and the bucket-set decision (`OPEN-SPARK-3`, `N21b-18`, frozen at M2) decides which bucket rows apply.

## Negative control (owner-set, Note 4)

`(set: N17a-04)`: using $\mathbb{E}[L]^p$ in place of $\mathbb{E}[L^p]$, or using the mean size in place of the maximum as bucket capacity (producing $\Omega_1 < 1/r$), must be caught.
