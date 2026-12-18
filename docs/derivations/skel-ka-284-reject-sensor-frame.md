+++
rows = ["KA-284"]
carrier = "BD-055, N14a-08, N14b-18"
+++

# Skeleton Known Answer `KA-284` (`skel-ka-284-reject-sensor-frame`)

- **Section:** §14.14
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-055, N14a-08, N14b-18

## Case and Truth

- **Case:** Rejection fixture, sensor: measurements with no timestamp or unknown frame
- **Truth:** Refused at stage 1 (FROB-REF-126)
- **Negative control:** Broken stage-1 sensor check admitting missing timestamp or unknown frame fails to raise FROB-REF-126 (BD-055, N14a-08, N14b-18)

## Derivation

Exact specification check for `KA-284` (§14.14, `GATE-SKEL-04`): Refused at stage 1 (FROB-REF-126). Negative control: Broken stage-1 sensor check admitting missing timestamp or unknown frame fails to raise FROB-REF-126 (BD-055, N14a-08, N14b-18).
