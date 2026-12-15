+++
[[row]]
id = "KA-549"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "spark_specialization_ceiling (BD-371)", "spark_three_arm_pilot_ceiling (N21c-17)"]
carrier = "BD-371, N21c-17"
+++

# Specialization Speedup Ceiling from a Step Trace (`spark-specialization-ceiling`, KA-549)

- **Authority:** §21.18, Appendix M.20, `N21-KA` Notes 4 and 6.
- **Classification:** `DESIGN arithmetic`.
- **Tolerance:** `to-set` (`obligation: tolerance`).
- **Control:** `none stated` (`obligation: control`; first control owed by `N38b-32`: specializable share inverted, yielding $4.9\times$ instead of $1.25\times$).

## Exact Rational Derivation

By Amdahl's law, if a step takes total time $T = 262\text{ ns}$ and the specializable stages take $T_s = 53\text{ ns}$ (non-specializable residual $T_r = 262 - 53 = 209\text{ ns}$, share $s = 53/262 \approx 20.23\%$):
1. Infinitely fast specialized recursion ($T_s \to 0$):
   $$S_\infty = \frac{262}{209} \approx 1.2536\quad (\text{printed } 1.25).$$
2. Specialized recursion twice as fast ($T_s \to 53/2 = 26.5\text{ ns}$):
   $$S_2 = \frac{262}{209 + 26.5} = \frac{524}{471} \approx 1.1125\quad (\text{printed } 1.11).$$
3. Specializable share $s = 16\% = 4/25$:
   $$S_\infty(0.16) = \frac{1}{1 - 0.16} = \frac{25}{21} \approx 1.1905\quad (\text{printed } 1.19).$$
4. Reaching ceiling $S_\infty \ge 1.5 = 3/2$ requires:
   $$\frac{1}{1 - s} \ge \frac{3}{2} \iff s \ge \frac{1}{3}.$$
