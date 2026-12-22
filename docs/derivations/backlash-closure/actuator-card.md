+++
[[row]]
id = "KA-302"
carrier = "N15a-09, N15a-12"
tests = ["frob-actuate::inelastic_closure_values (N15a-09)", "frob-conformance::expected_values (N15a-12)", "scripts/e2e/sinew_joint_rows.sh (N15a-12)"]
+++

# Inelastic Backlash Gap Closure — Actuator Card (`backlash-closure/actuator-card`, KA-302)

- **Formula derivation:** [docs/derivations/formulas/inelastic-closure.md](../formulas/inelastic-closure.md) (`formula = "inelastic-closure"`)
- **Section:** `§15.6` | **Owner gate:** `GATE-SINEW-04` | **Due:** `M1`
- **Fixture identity:** `backlash-closure/actuator-card` (`same_as = ""`; distinct from Contact chapter card `backlash-closure/contact-card`, `KA-403`)

## Illustrative Card Constants (`DESIGN`)

- $N = 9$
- $J_r = 10^{-4}\,\text{kg}\cdot\text{m}^2$
- $J_2 = 0.02\,\text{kg}\cdot\text{m}^2$
- $\Delta\omega = 2\,\text{rad/s}$

## Card Arithmetic

Applying `docs/derivations/formulas/inelastic-closure.md`:

- $J_1 = N^2 J_r = 9^2 \times 10^{-4} = 0.0081 = \frac{81}{10000}\,\text{kg}\cdot\text{m}^2$
- $J_1 + J_2 = 0.0081 + 0.02 = 0.0281 = \frac{281}{10000}\,\text{kg}\cdot\text{m}^2$
- $\omega_c = \frac{J_1\,\Delta\omega}{J_1 + J_2} = \frac{0.0081 \times 2}{0.0281} = \frac{162}{281} \approx 0.576512\,\text{rad/s}$ (printed `0.577 rad/s`)
- $\Delta E = \frac{1}{2}\,\frac{J_1 J_2}{J_1 + J_2}\,(\Delta\omega)^2 = \frac{1}{2}\cdot\frac{0.0081 \times 0.02}{0.0281}\cdot 4 = \frac{81}{7025} \approx 0.011530\,\text{J}$ (printed `0.0115 J`)

## Error Budget and Negative Control

- Tolerance: within $1\%$ (`GATE-SINEW-04`, G1 · all tiers, referee exact).
- Negative control: backlash modelled as a torque dead zone (`N15a-12:mutant-backlash-deadzone`) produces no tooth impact and zero impact energy loss.
