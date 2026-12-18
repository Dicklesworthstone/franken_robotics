+++
[[row]]
id = "KA-403"
carrier = "N18a-32, BD-084, BD-155"
pending = "N18a-32"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-32, BD-084, BD-155)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Backlash Crossing and Inelastic Closure — Contact Card (KA-403)

- **Section:** `§18.7, §18.16` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `N18a-32, BD-084, BD-155`

## Derivation

Distinct fixture identity `backlash-closure/contact-card` (kept apart from Sinew's `sinew-backlash-closure` KA-302; linked via `N38b-48`).
With rotor inertia $J = 10^{-4}\,\mathrm{kg\cdot m^2}$, $\omega_0 = 5\,\mathrm{rad/s}$, ratio $N = 10$, output gap $\beta = 0.5^\circ = \pi/360\,\mathrm{rad}$, and $I_{\text{out}} = 0.05\,\mathrm{kg\cdot m^2}$:
- Crossing time: $t_{\text{cross}} = \frac{\beta N}{\omega_0} = \frac{\pi}{180}\,\mathrm{s} = 17.4533\,\mathrm{ms} \approx 17.5\,\mathrm{ms}$.
- Post-impact output speed (inelastic momentum conservation): $\omega_{\text{out}} = \frac{J N \omega_0}{J N^2 + I_{\text{out}}} = \frac{0.005}{0.01 + 0.05} = \frac{1}{12}\,\mathrm{rad/s} = 0.083333\,\mathrm{rad/s} \approx 0.083\,\mathrm{rad/s}$.
Tolerance: 1% (`GATE-TRAC-04`). Negative control: torque-command dead zone produces no gap crossing impact.
