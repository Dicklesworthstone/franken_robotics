+++
[[row]]
id = "KA-390"
carrier = "BD-033, N18b-01, BD-109"
pending = "BD-033"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-033, N18b-01, BD-109)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Near-Straight Differential Drive Admission (KA-390)

- **Section:** `§18.9` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G2` · `host`
- **Carriers:** `BD-033, N18b-01, BD-109`

## Derivation

At initial heading $\theta_0 = 32\,\mathrm{rad}$, wheel speeds $v_L = 1\,\mathrm{m/s}$, $v_R = 1 + 6\times 10^{-13}\,\mathrm{m/s}$, track $W = 0.5\,\mathrm{m}$, and 400 steps of $\Delta t = 1/400\,\mathrm{s}$ (total time $1\,\mathrm{s}$):
$\Delta p = (\cos 32, \sin 32) = (0.83422336\ldots, 0.55142668\ldots)\,\mathrm{m} \approx (0.8342, 0.5514)\,\mathrm{m}$.
Open tolerance (`to-set`, owned by BD-033 and N18b-01); stays `obligation: tolerance` until recorded as TARGET and sibling defect rechecked.
