+++
rows = ["KA-985"]
carrier = "N23b-35, BD-328"
+++

# Cortex Known Answer `KA-985` (`cortex-winner-check-rank`)

- **Section:** §23.28
- **Owner gate:** GATE-CORTEX-21
- **Tier / sites:** `G1` · host
- **Due:** `M3`
- **Carrying beads:** N23b-35, BD-328

## Case and Truth

- **Case:** Winner check: 40 designs, cheap rung reproduces true order except true best is ranked third
- **Truth:** Among true top 10, 2 of 45 pairs inverted so tau = 41/45; containment rank k_c(1) = 3; cut keeping k = 2 loses winner and is refused, k = 3 accepted
- **Negative control:** Accepting a selection cut at k = 2 (positive regret) is the planted defect (GATE-CORTEX-21; N23b-35, BD-328)

## Derivation

Among the true top 10 designs there are $\binom{10}{2} = 45$ pairs. Moving rank 1 to rank 3 inverts exactly 2 pairs: $(1, 2)$ and $(1, 3)$, leaving 43 concordant pairs. Exact Kendall $\tau = (43 - 2)/45 = 41/45$ and containment rank $k_c(1) = 3$.
