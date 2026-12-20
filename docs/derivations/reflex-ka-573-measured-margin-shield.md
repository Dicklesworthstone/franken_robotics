+++
rows = ["KA-573"]
pending = "N22b-29"
carrier = "N22b-29, N22b-30, N22b-32, BD-340"
+++

# Reflex Known Answer `KA-573` (`reflex-ka-573-measured-margin-shield`)

- **Section:** §22.12, §22.16
- **Owner gate:** GATE-SHIELD-04
- **Tier / sites:** `G1` · lockstep
- **Due:** `M4`
- **Carrying beads:** N22b-29, N22b-30, N22b-32, BD-340

## Case and Truth

- **Case:** Measured-margin shield on 10^4 held-out episodes of calibrated family (GATE-SHIELD-04)
- **Truth:** Empirical coverage >= 1 - alpha - 0.01
- **Negative control:** Planted change of policy trips FROB-REF-457; planted distribution drift trips the drift alarm (N22b-29, N22b-30, N22b-32, BD-340)

## Derivation

Measured-margin shield achieves empirical coverage $\ge 1 - \alpha - 0.01$ on $10^4$ held-out episodes (`GATE-SHIELD-04`); policy swap trips `FROB-REF-457` and distribution drift trips the alarm.
