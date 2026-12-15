+++
[[row]]
id = "KA-550"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "fleet_ceiling_arithmetic (BD-370)"]
carrier = "BD-370"
+++

# Heterogeneous Fleet Speedup Ceiling (`spark-fleet-ceiling`, KA-550)

- **Authority:** §21.17, Appendix M.20, `N21-KA` Notes 4 and 6.
- **Classification:** `DESIGN arithmetic`.
- **Tolerance:** `exact`.
- **Control:** `none stated` (`obligation: control`; first control owed by `N38b-32`: taking the Mac's share against one card instead of the pair, yielding $0.25$ against $0.125$).

## Exact Rational Derivation

1. With a pair of RTX 4090 GPUs providing aggregate throughput $2$ (in units of one RTX 4090), adding a Mac GPU whose throughput is fraction $\alpha$ of one RTX 4090 adds fractional throughput $\alpha / 2$:
   - At $\alpha = 0.25 = 1/4$: $\alpha / 2 = 1/8 = 0.125$.
   - At $\alpha = 0.60 = 3/5$: $\alpha / 2 = 3/10 = 0.30$.
2. Offloading a fraction $g$ of work from the critical machine yields campaign speedup at most $1/(1 - g)$, so achieving a $1.5\times = 3/2$ campaign speedup requires:
   $$\frac{1}{1 - g} \ge \frac{3}{2} \iff g \ge \frac{1}{3}.$$
