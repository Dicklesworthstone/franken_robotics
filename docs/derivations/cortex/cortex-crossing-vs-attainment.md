+++
rows = ["KA-984"]
carrier = "N23b-33, N23b-34"
+++

# Cortex Known Answer `KA-984` (`cortex-crossing-vs-attainment`)

- **Section:** §23.27
- **Owner gate:** GATE-CORTEX-20
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** N23b-33, N23b-34

## Case and Truth

- **Case:** Crossing against attainment: true success rate 0.89, target 0.90, 30 episodes/look, 50 looks; alpha_k = 0.05/[k*(k+1)]
- **Truth:** 0.05^(1/30) = 0.90497; 0.89^30 = 0.0303; 1 - (1 - 0.0303)^50 = 0.78548; alpha-spent all-success counts 36, 46, 74, 103 at looks 1, 2, 10, 50
- **Negative control:** Unadjusted first-crossing rule falsely reports attainment in ~78.5% of 2,000 simulated trainings of a non-attaining policy (GATE-CORTEX-20; N23b-33, N23b-34)

## Derivation

One-sided 95% lower bound for 30/30 successes: $0.05^{1/30} = 0.90497 > 0.90$. Single-look false-crossing probability at $p = 0.89$: $0.89^{30} = 0.030306$. Over 50 independent looks: $1 - (1 - 0.89^{30})^{50} = 0.78548$. Under $\alpha_k = 0.05 / [k(k+1)]$ and $p_0 = 0.90$, $n_k = \lceil \ln(1/\alpha_k) / \ln(1/0.90) \rceil$ yields $36, 46, 74, 103$ for $k = 1, 2, 10, 50$.
