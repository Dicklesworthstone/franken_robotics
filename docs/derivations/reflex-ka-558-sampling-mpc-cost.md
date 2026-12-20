+++
rows = ["KA-558"]
pending = "N22a-24"
carrier = "N22a-24, N22a-25, N22a-26, BD-252, BD-331"
+++

# Reflex Known Answer `KA-558` (`reflex-ka-558-sampling-mpc-cost`)

- **Section:** §22.8, §22.16
- **Owner gate:** GATE-REFLEX-06
- **Tier / sites:** `G1` · host
- **Due:** `M3`
- **Carrying beads:** N22a-24, N22a-25, N22a-26, BD-252, BD-331

## Case and Truth

- **Case:** Sampling-controller cost rows, model steps per tick N_s*H*N_it (and x1,000 per 20 s episode at 50 Hz)
- **Truth:** 2,048*16*2 = 65,536; 2,048*25*4 = 204,800; 30*450*3 = 40,500 (episode: 6.5536e7, 2.048e8, 4.05e7)
- **Negative control:** Planted request to use the sampling controller as an acceptance evaluator is refused with FROB-REF-817 (N22a-24, N22a-25, N22a-26, BD-252, BD-331)

## Derivation

Exact integer step counts per tick: $2{,}048 \times 16 \times 2 = 65{,}536$; $2{,}048 \times 25 \times 4 = 204{,}800$; $30 \times 450 \times 3 = 40{,}500$. Over a 20 s episode at 50 Hz (1,000 ticks): $6.5536 \times 10^7$, $2.048 \times 10^8$, $4.05 \times 10^7$.
