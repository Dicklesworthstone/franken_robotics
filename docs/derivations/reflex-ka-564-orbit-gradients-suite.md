+++
rows = ["KA-564"]
pending = "N22a-39"
carrier = "BD-334, N22a-39"
+++

# Reflex Known Answer `KA-564` (`reflex-ka-564-orbit-gradients-suite`)

- **Section:** §22.9, §22.16
- **Owner gate:** GATE-GAIT-02
- **Tier / sites:** `G1` · referee
- **Due:** `M4`
- **Carrying beads:** BD-334, N22a-39

## Case and Truth

- **Case:** Orbit gradients on 100-case suite: 80 regular cases, 20 grazing and fold controls (GATE-GAIT-02)
- **Truth:** Cosine vs central differences >= 0.95 in >= 72/80 regular cases; all 20 grazing/fold controls labeled or refused; 0 refused for simultaneity alone
- **Negative control:** The 20 planted grazing and fold controls must be labeled or refused by the orbit gradient solver (BD-334, N22a-39)

## Derivation

Orbit-gradient 100-case suite (`GATE-GAIT-02`): cosine $\ge 0.95$ on at least 72 of 80 regular cases, all 20 grazing/fold controls labeled or refused, zero refusals for simultaneity alone.
