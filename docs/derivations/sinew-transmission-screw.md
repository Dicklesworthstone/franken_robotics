+++
[[row]]
id = "KA-321"
carrier = "N15a-17, N15a-18"
tests = ["frob-actuate::screw_efficiencies (N15a-17)", "frob-actuate::screw_lock_boundary_values (N15a-18)"]
+++

# Power Screw Four-Quadrant Efficiencies and Self-Locking

## Derivation (KA-321)

Model a power screw of lead angle $a \in (0, \pi/2)$ and friction angle $\phi = \arctan(\mu) \ge 0$
as a block on an inclined plane of slope $a$:

1. **Forward (raising load):** The tangential driving force is $F_t = W\tan(a + \phi)$ against the
   ideal frictionless force $W\tan a$, giving forward efficiency:

   $$\eta_f = \frac{\tan a}{\tan(a + \phi)}.$$

2. **Back-driving (load lowering):** The tangential restraining force from the nut is
   $F_t = W\tan(a - \phi)$ against the ideal $W\tan a$, giving back-drive efficiency:

   $$\eta_b = \frac{\tan(a - \phi)}{\tan a}.$$

3. **Self-locking condition:** $\eta_b \le 0 \iff a - \phi \le 0 \iff \phi \ge a$.
   At $\phi = a$ exactly, $\eta_b = 0$ and the screw locks with zero back-driven motion under pure
   external load.

Illustrative check points (`BD-074`, `N15a-18`):
- $a = 5^\circ$, $\phi = 3^\circ$: $\eta_f = \tan 5^\circ / \tan 8^\circ = 0.62247$, $\eta_b = \tan 2^\circ / \tan 5^\circ = 0.39914$.
- $a = 5^\circ$, $\phi = 5^\circ$: $\eta_b = 0$ (exact lock boundary).
- $a = 3^\circ$, $\phi = 5^\circ$: $\eta_b = \tan(-2^\circ)/\tan 3^\circ = -0.66631 < 0$ (self-locked).

## Error Budget and Negative Control

- Tolerance: `to set` (`GATE-SINEW-08`, G1 · host; owned by `N15a-17`, `N15a-18`).
- Negative control: single-multiplier law (`BD-074:mutant-gear-single-eta`) never reaches $\eta_b \le 0$.
