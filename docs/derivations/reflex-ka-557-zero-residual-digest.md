+++
rows = ["KA-557"]
pending = "N22a-16"
carrier = "N22a-16, N22c-03, BD-251"
+++

# Reflex Known Answer `KA-557` (`reflex-ka-557-zero-residual-digest`)

- **Section:** §22.7, §22.16
- **Owner gate:** GATE-REFLEX-05
- **Tier / sites:** `G5` · referee, strict
- **Due:** `M3`
- **Carrying beads:** N22a-16, N22c-03, BD-251

## Case and Truth

- **Case:** Baseline plus residual wrapper with identically zero residual (PO-REFLEX-02)
- **Truth:** State digests and command values equal baseline bit for bit
- **Negative control:** A residual with a nonzero bias changes the state and command digest (N22a-16, N22c-03, BD-251)

## Derivation

Under `PO-REFLEX-02`, adding an identically zero residual $\Delta u = 0$ produces bitwise-identical command values and state digests on `referee` and `strict`.
