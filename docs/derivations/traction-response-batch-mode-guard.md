+++
[[row]]
id = "KA-941"
carrier = "N18b-40, N18b-42"
pending = "N18b-40"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-40, N18b-42)", "traction_known_answers::ka_traction_late_rows_recompute (N18-KA)"]
+++

# Response-Batch Stick/Slide Mode Guard (KA-941)

- **Section:** `§18.19` | **Owner gate:** `GATE-TRAC-11` | **Due:** `M4`
- **Tier / sites:** `G1` · `strict`
- **Carriers:** `N18b-40, N18b-42`

## Derivation

With friction limit $\mu N = 5\,\mathrm{N}$ and anchor state in stick:
- Counterfactual load $4\,\mathrm{N} \le 5\,\mathrm{N}$: accepted in the linearised sticking set with friction reaction $4\,\mathrm{N}$ and slack $5 - 4 = 1\,\mathrm{N}$.
- Counterfactual load $6\,\mathrm{N} > 5\,\mathrm{N}$: cone violation ($6 - 5 = 1\,\mathrm{N}$ excess) triggers rerouting to the full nonlinear solve, sliding under net $1\,\mathrm{N}$.
- Negative control: frozen sticking set accepts $6\,\mathrm{N}$ with zero motion.
