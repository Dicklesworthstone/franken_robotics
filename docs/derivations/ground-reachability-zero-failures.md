+++
[[row]]
id = "KA-732"
carrier = "N30a-33, N30a-35"
pending = "N30a-35"
tests = ["ground_ka_registry::ground_ka_arithmetic (N30-KA; binding bead: N30a-35)"]
+++

# ground-reachability-zero-failures (KA-732)

- **Section:** `§30.11, §30.21` | **Owner gate:** `GATE-GROUND-05` | **Due:** `M5`
- **Tier / sites:** `G0` · `host`
- **Carriers:** `N30a-33, N30a-35`

## Derivation

Clopper-Pearson one-sided 95% upper bound for 0 failures in $n$ trials is $1 - 0.05^{1/n}$: $13.91\%$ at $n = 20$, $9.50\%$ at $n = 30$, $5.03\%$ at $n = 58$, and $4.95\%$ at $n = 59$. Hence 'under 5%' is statistically unreachable for $n < 59$.
