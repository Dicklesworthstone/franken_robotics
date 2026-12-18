+++
rows = ["KA-580"]
carrier = "BD-193"
+++

# Cortex Known Answer `KA-580` (`cortex-tensorview-strides`)

- **Section:** §23.4, §23.21
- **Owner gate:** GATE-CORTEX-09
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** BD-193

## Case and Truth

- **Case:** Stride conversion: contiguous 2x2 f32 view has strides (8, 4) bytes / (2, 1) elements; byte origin 4 with strides (8, -4)
- **Truth:** Index [1, 1] reads element 3; negative-stride view indexes (1, 0, 3, 2) and is materialized or refused
- **Negative control:** Verbatim copy of byte strides (8, 4) as element strides on a 16-element buffer reads element 12 in bounds (BD-193)

## Derivation

Contiguous $2 \times 2$ `f32` (4 bytes/element) has byte strides $(8, 4)$ and element strides $(2, 1)$, so `[1, 1]` addresses element $1\cdot 2 + 1\cdot 1 = 3$. Byte origin $4$ with byte strides $(8, -4)$ maps $(0,0)\to 1$, $(0,1)\to 0$, $(1,0)\to 3$, $(1,1)\to 2$.
