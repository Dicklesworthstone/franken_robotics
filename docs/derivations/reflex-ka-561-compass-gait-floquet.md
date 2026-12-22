+++
rows = ["KA-561"]
pending = "N22ap2-02"
carrier = "BD-333, N22a-33, N22ap2-02, N22a-38"
+++

# Reflex Known Answer `KA-561` (`reflex-ka-561-compass-gait-floquet`)

- **Section:** §22.9, §22.16
- **Owner gate:** GATE-GAIT-01
- **Tier / sites:** `G2` · referee
- **Due:** `M4`
- **Carrying beads:** BD-333, N22a-33, N22ap2-02, N22a-38

## Case and Truth

- **Case:** Compass-gait Floquet multipliers (GATE-GAIT-01)
- **Truth:** Agreement with independent high-precision pinned oracle computation to 1e-6
- **Negative control:** none stated

## Derivation

Compass-gait Floquet multipliers agree to $10^{-6}$ with the independent high-precision pinned oracle (`GATE-GAIT-01`). Control stays `none stated` until N38b-33.

What the control gives (`N38b-33`, `KA-561`, `NC-2658`, `frob-conformance/nc-2658`, due `M4`): forming the compass-gait monodromy without the heel-strike jump (saltation) matrix `S = R + ((f+ - R*f-) n^T)/(n^T f-)` shifts the Floquet multipliers outside `1e-6` of the independent high-precision oracle.
