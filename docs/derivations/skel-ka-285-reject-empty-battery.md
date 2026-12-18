+++
rows = ["KA-285"]
carrier = "N15b-03, N15b-30, BD-075, N14b-18"
+++

# Skeleton Known Answer `KA-285` (`skel-ka-285-reject-empty-battery`)

- **Section:** §14.14
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host, strict, referee
- **Due:** `M1`
- **Carrying beads:** N15b-03, N15b-30, BD-075, N14b-18

## Case and Truth

- **Case:** Rejection fixture, power source: empty battery continuing to supply commanded power
- **Truth:** Run-time refusal (FROB-REF-135)
- **Negative control:** Broken power-source exhaustion check continuing power output past zero SoC fails to raise FROB-REF-135 (N15b-03, N15b-30, BD-075, N14b-18)

## Derivation

Exact specification check for `KA-285` (§14.14, `GATE-SKEL-04`): Run-time refusal (FROB-REF-135). Negative control: Broken power-source exhaustion check continuing power output past zero SoC fails to raise FROB-REF-135 (N15b-03, N15b-30, BD-075, N14b-18).
