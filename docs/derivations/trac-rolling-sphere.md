+++
[[row]]
id = "KA-388"
carrier = "BD-085, BD-161"
pending = "BD-085"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-085, BD-161)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Solid Sphere Rolling Without Slip (KA-388)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee, strict, lockstep`
- **Carriers:** `BD-085, BD-161`

## Derivation

For a solid sphere ($I = \frac{2}{5} m r^2$) rolling without slip down an incline of angle $\alpha$,
$a = \frac{g\sin\alpha}{1 + I/(mr^2)} = \frac{5}{7} g\sin\alpha$.
At $g = 9.81\,\mathrm{m/s^2}$, $\alpha = 10^\circ$, $r = 0.1\,\mathrm{m}$, $\mu = 0.5$ ($\tan 10^\circ = 0.1763 < \frac{7}{2}\mu = 1.75$):
$a = \frac{5}{7} \cdot 9.81 \cdot \sin(10^\circ) = 1.216782\,\mathrm{m/s^2} \approx 1.2168\,\mathrm{m/s^2}$.
TARGET tolerance (set: BD-085, GATE-TRAC-01): 0.5% relative (`rel 0.005`) on `strict` and the referee.
Owner-set negative control (N18b-32): sliding sphere without rotational inertia yields $g\sin\alpha = 1.7035\,\mathrm{m/s^2}$.
