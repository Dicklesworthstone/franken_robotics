+++
[[row]]
id = "KA-410"
carrier = "N18a-03"
pending = "N18a-03"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-03)"]
+++

# Certified Clearance Under Registration Errors (KA-410)

- **Section:** `§18.3, §18.16 (INV-TRAC-03)` | **Owner gate:** `GATE-TRAC-07` | **Due:** `M3`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N18a-03`

## Derivation

With outward registration uncertainty $\delta = 4\,\mathrm{mm}$ per body (total inflation $2\delta = 8\,\mathrm{mm}$):
- At nominal gap $6\,\mathrm{mm}$: outer enclosures overlap by $8 - 6 = 2\,\mathrm{mm}$, so certified clearance returns `unknown`.
- At nominal gap $10\,\mathrm{mm}$: outer enclosures separate by $10 - 8 = 2\,\mathrm{mm}$, so certified clearance returns `clear`.
Exact verdict (`INV-TRAC-03`). Negative control: using the uninflated nominal gap falsely certifies `clear` at $6\,\mathrm{mm}$.
