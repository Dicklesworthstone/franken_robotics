+++
rows = ["KA-593"]
carrier = "N23ap1-01, BD-255, N23a-05"
+++

# Cortex Known Answer `KA-593` (`cortex-streaming-past-time-stl`)

- **Section:** §23.5, §23.21
- **Owner gate:** GATE-CORTEX-10
- **Tier / sites:** `G1` · host, lockstep, cuda, metal
- **Due:** `M3`
- **Carrying beads:** N23ap1-01, BD-255, N23a-05

## Case and Truth

- **Case:** Streaming past-time robustness against offline evaluation on 10^4 random traces on every backend (Round-4 Note #1: host, lockstep, cuda, metal)
- **Truth:** Bitwise equal across all 10^4 random traces (min, max, negation are exact in IEEE-754)
- **Negative control:** A future-time online reward is refused (N23ap1-01, BD-255, N23a-05)

## Derivation

Past-time STL robustness uses only `min`, `max`, and unary negation, which are exact in IEEE-754 floating point; streaming and offline evaluations match bitwise across $10^4$ random traces on `host`, `lockstep`, `cuda`, and `metal` (Round-4 Note #1).
