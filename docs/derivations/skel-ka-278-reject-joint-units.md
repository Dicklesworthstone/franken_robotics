+++
rows = ["KA-278"]
carrier = "N14a-08, N14a-04, N14b-18"
+++

# Skeleton Known Answer `KA-278` (`skel-ka-278-reject-joint-units`)

- **Section:** §14.14
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14a-08, N14a-04, N14b-18

## Case and Truth

- **Case:** Rejection fixture, joint: prismatic travel in millimetres read as radians
- **Truth:** Refused at stage 1 (FROB-REF-102)
- **Negative control:** Broken stage-1 dimension check admitting mm/rad unit mismatch fails to raise FROB-REF-102 (N14a-08, N14a-04, N14b-18)

## Derivation

Exact specification check for `KA-278` (§14.14, `GATE-SKEL-04`): Refused at stage 1 (FROB-REF-102). Negative control: Broken stage-1 dimension check admitting mm/rad unit mismatch fails to raise FROB-REF-102 (N14a-08, N14a-04, N14b-18).
