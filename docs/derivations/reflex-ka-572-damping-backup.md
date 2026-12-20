+++
rows = ["KA-572"]
pending = "N22b-24"
carrier = "N22b-24, N22c-44, N22b-32, BD-338"
+++

# Reflex Known Answer `KA-572` (`reflex-ka-572-damping-backup`)

- **Section:** §22.12, §22.16
- **Owner gate:** GATE-SHIELD-02
- **Tier / sites:** `G1` · referee
- **Due:** `M4`
- **Carrying beads:** N22b-24, N22c-44, N22b-32, BD-338

## Case and Truth

- **Case:** Damping-injection backup with gain inside sampled bound 2*M_bar - h*K_d >= 0
- **Truth:** Stored energy is non-increasing in the ledger at every tick
- **Negative control:** Negative damping or over-bound gain (300 N*s/m held 10 ms on 1 kg slider: +1 m/s -> -2 m/s, +1.5 J) breaks monotonicity and is caught (N22b-24, N22c-44, N22b-32, BD-338)

## Derivation

Sampled damping passivity condition $2\bar{M} - h K_d \succeq 0$ guarantees non-increasing stored energy at every tick. At $m=1\,\text{kg}$, $h=0.01\,\text{s}$, $K_d=300 > 200$: $v_1 = (1 - 3)\cdot 1 = -2\,\text{m/s}$, $\Delta E = \frac{1}{2}(4 - 1) = +1.5\,\text{J}$.
