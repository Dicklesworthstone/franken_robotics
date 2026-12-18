+++
[[row]]
id = "KA-731"
carrier = "N30a-42, N30a-44"
pending = "N30a-44"
tests = ["ground_ka_registry::ground_ka_arithmetic (N30-KA; binding bead: N30a-44)"]
+++

# ground-miss-monitor-arithmetic (KA-731)

- **Section:** `§30.13, §30.21` | **Owner gate:** `GATE-GROUND-07` | **Due:** `M5`
- **Tier / sites:** `G0` · `host`
- **Carriers:** `N30a-42, N30a-44`

## Derivation

With $p_0 = 0.22$ (95th percentile of $\text{Beta}(2, 19)$ at $n = 20$) and $p_1 = 0.5$: $p_1 / p_0 = 2.2727\ldots$, $(1 - p_1)/(1 - p_0) = 0.5 / 0.78 = 0.6410\ldots$, $(p_1/p_0)^4 = 26.68 > 20$ (retires), $(p_1/p_0)^3 = 11.74 < 20$ (does not). Using nominal $p_0 = 0.10$ gives $(0.5/0.10)^2 = 25 > 20$ after two misses (DESIGN control); inverting the ratio gives $(p_0/p_1)^4 = 0.0375$ and $(p_0/p_1)^3 = 0.0852$ (N38b-34 second control).
