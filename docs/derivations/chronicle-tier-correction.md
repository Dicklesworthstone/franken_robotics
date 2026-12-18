+++
rows = ["KA-719"]
carrier = "BD-264, N29b-08"
+++

# KA-719: chronicle-tier-correction (§29.11, §29.19)

For $Z_i = m_i + A_i (Y_{\text{ref},i} - m_i)/p_i$: when $p_i = 1$, $A_i = 1$ deterministically and $Z_i = Y_{\text{ref},i}$ identically. Under any constant bias $m_i = \mu_i + c$, $\mathbb{E}[Z_i] = m_i + (p_i/p_i)(Y_{\text{ref},i} - m_i) = Y_{\text{ref},i}$ because $\mathbb{E}[A_i] = p_i$ (`GATE-CHRON-09`). Negative control: post-hoc audit selection without recorded probabilities.
