+++
[[row]]
id = "KA-420"
carrier = "N18b-22, BD-168"
pending = "N18b-22"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-22, BD-168)"]
+++

# Contact-Cap Capacity-Bias Verdict Refusal (KA-420)

- **Section:** `§18.11, §18.17 (INV-TRAC-04, GATE-TRAC-06)` | **Owner gate:** `GATE-TRAC-06` | **Due:** `M1`
- **Tier / sites:** `G1` · `lockstep`
- **Carriers:** `N18b-22, BD-168`

## Derivation

When a tracked robot and a point-foot robot are compared under an artificially low per-step contact cap, truncation disproportionately degrades the tracked robot; the runner must tag `capacity-biased` with no winner, and citing it as a verdict returns `FROB-REF-822` (`INV-TRAC-04`, `exact`).
Negative control: silently dropping excess contacts to fit the cap.
