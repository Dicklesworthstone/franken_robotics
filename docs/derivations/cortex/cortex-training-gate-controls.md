+++
rows = ["KA-590"]
carrier = "BD-198, BD-323, N23a-13"
+++

# Cortex Known Answer `KA-590` (`cortex-training-gate-controls`)

- **Section:** §23.16, §23.21
- **Owner gate:** GATE-CORTEX-01
- **Tier / sites:** `G1` · lockstep
- **Due:** `M2`
- **Carrying beads:** BD-198, BD-323, N23a-13

## Case and Truth

- **Case:** Training gate controls: zero-weight, random, and shuffled-label policies on flat velocity task
- **Truth:** Zero-weight, random, and shuffled-label policies all fail the return threshold (GATE-CORTEX-01, GATE-CORTEX-14)
- **Negative control:** An exported all-zero policy head passes a plumbing test and fails this gate (BD-198, BD-323, N23a-13)

## Derivation

Zero-weight, uniform-random, and shuffled-label baseline policies fail the flat-velocity return threshold (`GATE-CORTEX-01` at M2; shuffled-label re-run under `GATE-CORTEX-14` at M4).
