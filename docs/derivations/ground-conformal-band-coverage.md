+++
[[row]]
id = "KA-728"
carrier = "N30a-36, N30a-39"
pending = "N30a-39"
tests = ["ground_ka_registry::ground_ka_arithmetic (N30-KA; binding bead: N30a-39)"]
+++

# ground-conformal-band-coverage (KA-728)

- **Section:** `§30.12, §30.21` | **Owner gate:** `GATE-GROUND-06` | **Due:** `M5`
- **Tier / sites:** `G0` · `host`
- **Carriers:** `N30a-36, N30a-39`

## Derivation

For $n = 20$ exchangeable calibration residuals and target $1 - \alpha = 0.90$, the split-conformal order statistic is $k = \lceil (n + 1)(1 - \alpha) \rceil = \lceil 18.9 \rceil = 19$. Realized coverage follows $\text{Beta}(19, 2)$: mean $19/21 \approx 0.9048$, standard deviation $\sqrt{19 \cdot 2 / (21^2 \cdot 22)} = \sqrt{38 / 9702} \approx 0.0626$, and $P(C < 0.80) = 0.8^{19}(20 \cdot 0.2 + 0.8) = 4.8 \cdot 0.8^{19} \approx 0.0692$.
