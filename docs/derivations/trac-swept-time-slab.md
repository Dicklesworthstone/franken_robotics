+++
[[row]]
id = "KA-412"
carrier = "N18a-03"
pending = "N18a-03"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-03)"]
+++

# Time-Slab Separation of Swept Volumes (KA-412)

- **Section:** `§18.3` | **Owner gate:** `GATE-TRAC-07` | **Due:** `M3`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N18a-03`

## Derivation

When two trajectories cross the same spatial region at disjoint times, per-time-slab swept certification reports non-contact (`exact` verdict).
Negative control: intersecting whole-sweep spatial volumes falsely flags a collision.
