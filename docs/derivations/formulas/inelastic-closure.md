# Formula Derivation: Inelastic Closure of a Backlash Gap (`inelastic-closure`)

Formula shared by two distinct illustrative fixture cards (`N38b-48`, `ADR-GAUNT-06`, Appendix M.37):

- Actuator chapter card: `KA-302` (`backlash-closure/actuator-card`, `docs/derivations/backlash-closure/actuator-card.md`)
- Contact chapter card: `KA-403` (`backlash-closure/contact-card`, `docs/derivations/backlash-closure/contact-card.md`)

Both cards serve this one physical formula with different design constants and keep separate fixture identities with empty `same_as`.

## Physical Model

Consider a motor rotor of inertia $J_r$ coupled through a gear ratio $N > 0$ to an output link of inertia $J_2$ initially at rest, across an open output-side backlash gap of angular width $\beta \ge 0$.

1. **Reflected rotor inertia at the output shaft:**
   $$J_1 = N^2 J_r.$$

2. **Output-referred relative closing speed:**
   When specified directly at the output, the closing speed is $\Delta\omega$.
   When specified via the rotor angular velocity $\omega_0$, the output-referred closing speed is
   $$\Delta\omega = \frac{\omega_0}{N}.$$

3. **Gap crossing time (for rotor angular velocity $\omega_0 > 0$ across output gap $\beta$ in radians):**
   The rotor must rotate by $\beta N$ radians to close an output gap of $\beta$ radians, so
   $$t_{\text{cross}} = \frac{\beta N}{\omega_0}.$$
   With $\beta$ expressed in degrees ($\beta_{\deg}$), $\beta = \beta_{\deg}\cdot\frac{\pi}{180}$.

4. **Inelastic closure ($e_r = 0$, conservation of angular momentum):**
   At tooth contact, the reflected rotor inertia $J_1$ moving at $\Delta\omega$ locks onto the output link $J_2$ at rest with zero restitution:
   $$J_1\,\Delta\omega = (J_1 + J_2)\,\omega_c \implies \omega_c = \frac{J_1\,\Delta\omega}{J_1 + J_2} = \frac{J_r N\,\omega_0}{N^2 J_r + J_2}.$$

5. **Kinetic energy dissipated by the inelastic impact:**
   $$\Delta E = \frac{1}{2} J_1 (\Delta\omega)^2 - \frac{1}{2} (J_1 + J_2)\omega_c^2 = \frac{1}{2}\,\frac{J_1 J_2}{J_1 + J_2}\,(\Delta\omega)^2.$$

## Distinct Cards Served

- `backlash-closure/actuator-card` (`KA-302`, §15.6): $N = 9$, $J_r = 10^{-4}\,\text{kg}\cdot\text{m}^2$, $J_2 = 0.02\,\text{kg}\cdot\text{m}^2$, $\Delta\omega = 2\,\text{rad/s}$ $\Rightarrow \omega_c \approx 0.577\,\text{rad/s}$, $\Delta E \approx 0.0115\,\text{J}$.
- `backlash-closure/contact-card` (`KA-403`, §18.7/§18.16): $N = 10$, $J_r = 10^{-4}\,\text{kg}\cdot\text{m}^2$, $\omega_0 = 5\,\text{rad/s}$, $\beta = 0.5^\circ$, $J_2 = 0.05\,\text{kg}\cdot\text{m}^2$ $\Rightarrow t_{\text{cross}} \approx 17.5\,\text{ms}$, $\omega_c \approx 0.083\,\text{rad/s}$.
