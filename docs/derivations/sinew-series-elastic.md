+++
pilot = "PILOT-SINEW-01"

[[row]]
id = "KA-335"
carrier = "N15b-19, N15b-18"
tests = ["frob-conformance::sinew_series_elastic_hand_values (N15b-19)", "frob-actuate::two_mass_resonance (N15b-18)", "scripts/e2e/sinew_series_elastic.sh (N15b-18)"]
+++

# Two-Mass Series-Elastic Drive Resonance (Frontier)

## Derivation (KA-335)

A rotor of reflected inertia $J_1 = N^2 J_r$ connected through a series spring of stiffness $k$ to
a link of inertia $J_2$ with zero damping satisfies:

$$J_1\,\ddot{\theta}_1 + k(\theta_1 - \theta_2) = 0, \qquad J_2\,\ddot{\theta}_2 + k(\theta_2 - \theta_1) = 0.$$

Subtracting the two equations for relative deflection $\delta = \theta_1 - \theta_2$:

$$\ddot{\delta} + k\left(\frac{1}{J_1} + \frac{1}{J_2}\right)\delta = 0 \implies \omega = \sqrt{k\,\frac{J_1 + J_2}{J_1\,J_2}}.$$

Illustrative fixtures (`N15b-18`, `N15b-19`: $J_1 = 0.0081\text{ kg}\cdot\text{m}^2$, $J_2 = 0.02\text{ kg}\cdot\text{m}^2$):
- $k = 100\text{ N}\cdot\text{m/rad}$: $\omega = \sqrt{100 \times 0.0281 / 0.000162} = 131.70\text{ rad/s}$.
- $k = 500\text{ N}\cdot\text{m/rad}$: $\omega = 294.50\text{ rad/s}$.

## Error Budget and Negative Controls

- Tolerance: relative $0.01$ ($1\%$ at the referee step, `KILL-SINEW-SEA`, M6, G1 · referee).
- Negative controls (`(set: N15b-18)`): `N15b-18:mutant-spring-explicit` and
  `N15b-18:mutant-spring-periodic`.
