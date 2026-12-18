+++
[[row]]
id = "KA-408"
carrier = "BD-086, BD-161"
pending = "BD-086"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-086, BD-161)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Thin-Barrier Continuous Collision Detection (KA-408)

- **Section:** `§18.4, §18.16` | **Owner gate:** `GATE-TRAC-06` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee, strict`
- **Carriers:** `BD-086, BD-161`

## Derivation

A sphere of radius $r = 2\,\mathrm{mm}$ moving at $5\,\mathrm{m/s}$ over $h = 2\,\mathrm{ms}$ travels $10\,\mathrm{mm}$. A $2\,\mathrm{mm}$ plate $1\,\mathrm{mm}$ ahead requires $1 + 2r + 2 = 7\,\mathrm{mm}$ to clear, leaving the end position $10 - 7 = 3\,\mathrm{mm}$ clear beyond the far face.
Transactional swept queries must report zero missed crossings over $10^6$ randomized trials (`exact` count, `GATE-TRAC-06`).
Negative control: endpoint-only discrete collision query misses the thin plate.
