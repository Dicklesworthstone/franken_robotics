+++
rows = ["KA-555"]
tests = ["frob-control::inekf::flat_trot_consistency_and_drift", "frob-control::inekf::planted_bias_sets_overconfident"]
carrier = "BD-114, N22a-02, N22a-05"
+++

# Reflex Known Answer `KA-555` (`reflex-ka-555-flat-trot-consistency`)

- **Section:** §22.3, §22.16
- **Owner gate:** GATE-REFLEX-03
- **Tier / sites:** `G1` · referee
- **Due:** `M1`
- **Carrying beads:** BD-114, N22a-02, N22a-05

## Case and Truth

- **Case:** Filter consistency on a flat trot (GATE-REFLEX-03)
- **Truth:** Normalized innovations inside chi^2 bounds; position drift under 2% of distance travelled scored by gauge rule
- **Negative control:** A planted bias raises the comparator overconfident flag (BD-114, N22a-02, N22a-05)

## Derivation

Flat-trot consistency gate (`GATE-REFLEX-03`): NEES/NIS stay inside $\chi^2$ bounds and gauge-scored position drift stays below 2% of distance travelled.
