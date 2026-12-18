+++
rows = ["KA-576"]
carrier = "BD-192, N23a-07, BD-197"
+++

# Cortex Known Answer `KA-576` (`cortex-bootstrap-masks`)

- **Section:** §23.3, §23.21
- **Owner gate:** GATE-CORTEX-06
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** BD-192, N23a-07, BD-197

## Case and Truth

- **Case:** Bootstrap target: true 8 s deadline with terminal reward 0; external cut at same instant on continuing task with V = 10 and gamma = 0.99
- **Truth:** 0 for deadline; r + gamma*V = 9.9 for cut; termination wins when both flags are set (0)
- **Negative control:** A single done flag gives 0 for both deadline and external cut (BD-192, N23a-07, BD-197)

## Derivation

Exact arithmetic: terminal reward $0$ at true 8 s deadline (`terminated = true`) yields bootstrap target $0$; external truncation (`truncated = true`, `terminated = false`) yields $r + \gamma V = 0 + 0.99 \times 10 = 9.9$; when both flags are set, termination wins ($0$).
