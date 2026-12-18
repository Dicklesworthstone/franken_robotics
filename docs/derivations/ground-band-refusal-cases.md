+++
[[row]]
id = "KA-729"
carrier = "N30a-37, N30a-39"
pending = "N30a-39"
tests = ["ground_ka_registry::ground_ka_supporting_values (N30-KA; binding bead: N30a-39)"]
+++

# ground-band-refusal-cases (KA-729)

- **Section:** `§30.12, §30.21` | **Owner gate:** `GATE-GROUND-06` | **Due:** `M5`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N30a-37, N30a-39`

## Derivation

A finite 90% split-conformal band requires $n \ge (1 - \alpha)/\alpha = 9$ calibration points, so an 8-point cell cannot produce a bounded 90% quantile (`FROB-REF-889`); an unbuilt design is refused (`FROB-REF-895`), and a new unit with only 3 calibrated units is refused (`FROB-REF-889`). DESIGN mutation control: disabling the minimum-count guard.
