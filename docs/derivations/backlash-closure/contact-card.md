+++
[[row]]
id = "KA-403"
carrier = "N18a-32, BD-084, BD-155"
pending = "N18a-32"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-32, BD-084, BD-155)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Backlash Crossing and Inelastic Closure — Contact Card (`backlash-closure/contact-card`, KA-403)

- **Formula derivation:** [docs/derivations/formulas/inelastic-closure.md](../formulas/inelastic-closure.md) (`formula = "inelastic-closure"`)
- **Section:** `§18.7, §18.16` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `N18a-32, BD-084, BD-155`
- **Fixture identity:** `backlash-closure/contact-card` (`same_as = ""`; distinct from Sinew's `backlash-closure/actuator-card`, `KA-302`)

## Illustrative Card Constants (`DESIGN`)

- $J_r = 10^{-4}\,\text{kg}\cdot\text{m}^2$
- $\omega_0 = 5\,\text{rad/s}$
- $N = 10$
- $\beta = 0.5^\circ = \pi/360\,\text{rad}$
- $J_2 = I_{\text{out}} = 0.05\,\text{kg}\cdot\text{m}^2$

## Card Arithmetic

Applying `docs/derivations/formulas/inelastic-closure.md`:

- Crossing time: $t_{\text{cross}} = \frac{\beta N}{\omega_0} = \frac{0.5 \cdot (\pi/180) \cdot 10}{5} = \frac{\pi}{180}\,\text{s} \approx 0.017453\,\text{s} = 17.4533\,\text{ms}$ (printed `17.5 ms`).
- Reflected inertia and output closing speed: $J_1 = N^2 J_r = 0.01\,\text{kg}\cdot\text{m}^2$, $\Delta\omega = \omega_0 / N = 0.5\,\text{rad/s}$.
- Post-impact output speed: $\omega_c = \frac{J_1 \Delta\omega}{J_1 + J_2} = \frac{0.01 \times 0.5}{0.01 + 0.05} = \frac{1}{12}\,\text{rad/s} \approx 0.083333\,\text{rad/s}$ (printed `0.083 rad/s`).

## Error Budget and Negative Control

- Tolerance: within $1\%$ (`GATE-TRAC-04`).
- Negative control: torque-command dead zone (`BD-155:trac-backlash-deadzone`) produces no gap crossing impact.
