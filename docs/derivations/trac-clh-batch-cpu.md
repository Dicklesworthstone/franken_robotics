+++
[[row]]
id = "KA-421"
carrier = "BD-386"
pending = "BD-386"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-386)"]
+++

# Non-Associated CL-H Contact Law on batch-cpu (KA-421)

- **Section:** `§18.5, §18.17 (GATE-TRAC-09)` | **Owner gate:** `GATE-TRAC-09` | **Due:** `M5`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-386`

## Derivation

The non-associated CL-H solver on `batch-cpu` exhibits zero artificial normal lift-off on a sliding block (unlike the associated model's $\mu\|u_T\|$ normal drift), zero sub-threshold creep, residual $\le 10^{-4}$ within 8 passes on $\ge 95\%$ of battery states and $\le 10^{-6}$ under `strict`, and agreement with the referee on Solid rows (`GATE-TRAC-09`).
Negative control: dropping the non-associated $\mu\|u_T\|$ correction term.
