+++
rows = ["KA-585"]
carrier = "N23a-11, BD-197"
+++

# Cortex Known Answer `KA-585` (`cortex-packed-episodes-p6`)

- **Section:** §23.6, §23.21
- **Owner gate:** GATE-CORTEX-07
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** N23a-11, BD-197

## Case and Truth

- **Case:** Packed episodes (rule P-6): two independently reset one-step episodes packed together under a frozen policy
- **Truth:** Likelihood ratios 1 and 1
- **Negative control:** Reading recurrent hidden state across the reset boundary yields a non-unit second ratio (1.582459 on admission probe weights, FACT re-run by BD-034; N23a-11, BD-197)

## Derivation

Under frozen policy and independent reset across packed episode boundaries (rule P-6), every step has $\pi(a|s)/\pi_{\text{old}}(a|s) = 1$ for both episodes. DESIGN tolerance proposal: exact $1$ in class D2 for our implementation, $10^{-6}$ for external implementations. Control FACT note (re-run by BD-034): leaking recurrent state across reset gave 1.582459 on admission probe weights.
