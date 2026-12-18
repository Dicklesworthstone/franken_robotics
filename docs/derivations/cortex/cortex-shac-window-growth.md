+++
rows = ["KA-986"]
carrier = "N23b-38, N23b-39"
+++

# Cortex Known Answer `KA-986` (`cortex-shac-window-growth`)

- **Section:** §23.29
- **Owner gate:** GATE-CORTEX-22
- **Tier / sites:** `G1` · host
- **Due:** `M6`
- **Carrying beads:** N23b-38, N23b-39

## Case and Truth

- **Case:** Short-horizon gradient window growth exp(0.16*K) for K = 16, 32, 128
- **Truth:** 13 at K = 16 (12.94 unrounded), 167 at K = 32 (167.3), 7.8e8 at K = 128 (7.84e8)
- **Negative control:** Run with window forced to K = 128 and monitor off drops median cosine vs paired central differences below 0.5 (GATE-CORTEX-22; N23b-38, N23b-39)

## Derivation

Sensitivity growth $e^{0.16 K}$: at $K = 16$, $e^{2.56} = 12.9358$ (printed 13); at $K = 32$, $e^{5.12} = 167.335$ (printed 167); at $K = 128$, $e^{20.48} = 7.8406 \times 10^8$ (printed $7.8 \times 10^8$).
