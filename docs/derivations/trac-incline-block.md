+++
[[row]]
id = "KA-387"
carrier = "BD-085, BD-161, BD-168"
pending = "BD-085"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-085, BD-161, BD-168)"]
+++

# Block on an Incline (KA-387)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee, strict, lockstep`
- **Carriers:** `BD-085, BD-161, BD-168`

## Derivation

Static equilibrium along an incline of angle $\alpha$ with Coulomb friction $\mu$ requires
$mg\sin\alpha \le \mu mg\cos\alpha \iff \tan\alpha \le \mu$.
Below threshold ($\tan\alpha < \mu$) the block stays with creep bounded by the card's stiction speed (zero under CL-H); above threshold ($\tan\alpha > \mu$) it slides.
Measured threshold tolerance: within 1% of $\mu$ (`rel 0.01`).
Owner-set negative controls: BD-085 disables friction (slides at every angle); N18b-32 selects a coefficient from the wrong card.
