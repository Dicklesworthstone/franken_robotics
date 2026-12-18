+++
[[row]]
id = "KA-389"
carrier = "BD-085, BD-161, N18b-01"
pending = "BD-085"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-085, BD-161, N18b-01)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Disk Rolling on a Plane (KA-389)

- **Section:** `§18.9, §18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee, strict, lockstep`
- **Carriers:** `BD-085, BD-161, N18b-01`

## Derivation

Pure rolling enforces $v = \omega r$ and exact SE(2) chord integration
$\Delta p = v\Delta t\,\mathrm{sinc}(\delta/2)\,(\cos(\theta + \delta/2), \sin(\theta + \delta/2))$ with $\delta = \omega\Delta t$, $\mathrm{sinc}(0) = 1$.
Tolerance: $v = \omega r$ within 0.1% (`rel 0.001`).
Owner-set negative control (N18b-32, N18b-01): polygonal rim with $m_{\text{rim}} = 8$ samples gives perimeter ratio $\frac{8\sin(\pi/8)}{\pi} = 0.97450$, a 2.55% (~2.6%) travel deficit.
