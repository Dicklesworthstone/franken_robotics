+++
[[row]]
id = "KA-548"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "phylum_bucket_breakeven (BD-171)", "phylum_payoff_inequality (N17a-04)"]
carrier = "BD-171, N17a-04"
+++

# Break-Even World Count for an Extra Bucket (`spark-bucket-breakeven`, KA-548)

- **Authority:** §21.11, Appendix M.20, `N21-KA` Notes 4 and 6.
- **Classification:** `DESIGN arithmetic` (inputs $L$, $t$, $\Omega$ are a planning `HYPOTHESIS`; launch latency is measured by the hardware fingerprint).
- **Tolerance:** `to-set` (`obligation: tolerance`).
- **Control:** `none stated` (`obligation: control`; first control owed by `N38b-32`: launch cost omitted so splitting always pays).

## Exact Rational Derivation

Splitting $N$ worlds into a tighter bucket saves $(1 - 1/\Omega) \cdot t$ per world-step at a fixed extra-bucket launch overhead $L$, paying off strictly when:
$$N \cdot \left(1 - \frac{1}{\Omega}\right) \cdot t > L \iff N > \frac{L}{(1 - 1/\Omega) \cdot t}.$$

For $\Omega = 1.3 = 13/10$ and $t = 0.5\;\mu\text{s} = 1/2\;\mu\text{s}$:
$$\left(1 - \frac{1}{\Omega}\right) \cdot t = \left(1 - \frac{10}{13}\right) \cdot \frac{1}{2} = \frac{3}{26}\;\mu\text{s} \approx 0.115385\;\mu\text{s}.$$
- At $L = 60 \times 5\;\mu\text{s} = 300\;\mu\text{s}$:
  $$N_{\text{break-even}} = \frac{300}{3/26} = 2{,}600\text{ worlds (exact)}.$$
- At $L = 60 \times 10\;\mu\text{s} = 600\;\mu\text{s}$:
  $$N_{\text{break-even}} = \frac{600}{3/26} = 5{,}200\text{ worlds (exact)}.$$
