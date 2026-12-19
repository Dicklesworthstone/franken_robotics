+++
rows = ["KA-662"]
carrier = "BD-272, N26a-14, N26a-15, N26a-16"
+++

# KA-662: Artifact Guard — Box-Cone Traction and Penetration-Pump Arithmetic (§26.6, §26.14)

- **Owner gate:** `GATE-NEMESIS-06` | **Due:** `M3` | **Tier · site:** `G1 · lockstep, referee` | **Label:** `DESIGN`
- **Truth:** Each planted simulator artifact is labelled `artifact-candidate`, naming the contact/integration variant that removed it.
- **Negative control (`CX-295`, `BD-272:nemesis-guard-off`):** A genuine planted failure survives every law variant; disabling the artifact guard promotes these artifacts as genuine failures.

## 1. Box-Cone Traction Artifact

Consider a rigid block of mass $m = 10\text{ kg}$ resting on a flat surface under standard gravity $g = 9.81\text{ m/s}^2$ with Coulomb friction coefficient $\mu = 0.5$:

- Normal force:
  $$F_N = m g = 10 \times 9.81 = 98.1\text{ N}.$$
- True circular Coulomb friction cone maximum tangential traction in any direction:
  $$F_{\text{circle}} = \mu F_N = 0.5 \times 98.1 = 49.05\text{ N}.$$
- Box-linearized friction pyramid ($|F_x| \le \mu F_N$ and $|F_y| \le \mu F_N$) along a $45^\circ$ diagonal ($F_x = F_y = \mu F_N$):
  $$F_{\text{box,diag}} = \sqrt{F_x^2 + F_y^2} = \sqrt{2}\,\mu F_N = \sqrt{2} \times 49.05 = 69.367175\dots\text{ N} \approx 69.37\text{ N}.$$
- Effective diagonal friction coefficient $\sqrt{2}\,\mu = 0.7071\dots$ exceeds a slope $\tan\theta = 0.6$ whereas true $\mu = 0.5 < 0.6$ slips. Replaying under the exact second-order cone variant removes the spurious hold and labels the case `artifact-candidate`.

## 2. Energy-Pumping Penetration Recovery Artifact

Consider a rigid body of mass $m = 1\text{ kg}$ with an initial overlap depth $\delta = 1\text{ mm} = 10^{-3}\text{ m}$ resolved over one step $\Delta t = 2\text{ ms} = 2 \times 10^{-3}\text{ s}$:

- **Kinematic Baumgarte / velocity-impulse penetration removal** injects an exit speed:
  $$v = \frac{\delta}{\Delta t} = \frac{10^{-3}\text{ m}}{2 \times 10^{-3}\text{ s}} = 0.5\text{ m/s}.$$
- **Kinetic energy injected per penetration-recovery event:**
  $$E_{\text{kin}} = \tfrac{1}{2} m v^2 = \tfrac{1}{2} (1\text{ kg})(0.5\text{ m/s})^2 = 0.125\text{ J}.$$
- **Compliant penalty contact law** with stiffness $k = 10^5\text{ N/m}$ at the same overlap $\delta = 10^{-3}\text{ m}$ stores elastic potential energy:
  $$E_{\text{spring}} = \tfrac{1}{2} k \delta^2 = \tfrac{1}{2} (10^5\text{ N/m})(10^{-3}\text{ m})^2 = 0.05\text{ J}.$$
- Comparing the two: $E_{\text{kin}} = 0.125\text{ J} = 2.5 \times E_{\text{spring}}$, pumping $0.075\text{ J}$ of spurious mechanical energy per contact event. Replaying under the compliant-law variant removes the failure and labels it `artifact-candidate`.
