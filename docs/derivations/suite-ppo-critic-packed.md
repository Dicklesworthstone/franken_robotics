+++
[[row]]
id = "KA-774"
tests = [
  "frob_conformance::ppo::ppo_critic_and_packed_ratio_probe (BD-034)",
  "frob_cortex::ppo::critic_gradient_and_packed_episodes (N23a-10)",
  "frob_cortex::ppo::packed_reset_boundaries (N23a-11)",
]
carrier = "BD-034, N23a-10, N23a-11"
+++

# KA-774 — Critic Value-Clip Gradient and Packed Episode Likelihood Ratio

- **Section:** §33.11 row 1 (Appendix M.32)
- **Owner gate:** `INT-FSIM-06`
- **Tier / site:** `G1 · host`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Control kind:** `mutation`
- **Expected control observation (FACT to recheck at pinned sibling commit):** The reported sibling code path gives critic bias gradient `0` (clamped value loss without unclipped max) and a second-episode likelihood ratio of `1.582459` (leaked hidden/normalization state across packed reset boundaries) instead of gradient `2` and ratio `1` on both episodes.

## Derivation

1. With critic output $V = 2$, stored value $V_{\text{old}} = 0$, and return $R = 0$, the half-squared-error objective $L_V(b) = \tfrac{1}{2}(V(b) - R)^2$ has exact derivative into the critic bias $b$:
$$\frac{\partial L_V}{\partial b} = V - R = 2 - 0 = 2.$$
Under the PPO value-clipped objective $\tfrac{1}{2}\max\!\big((V - R)^2,\, (\operatorname{clip}(V, V_{\text{old}}-\varepsilon, V_{\text{old}}+\varepsilon) - R)^2\big)$, the unclipped branch $(2)^2 = 4$ strictly dominates the clipped branch $(0.2)^2 = 0.04$, so the gradient remains $2$ (not $0$).
2. For two independently reset one-step episodes packed into one batch, evaluating a frozen policy $\pi_{\text{new}} = \pi_{\text{old}}$ yields $\log \pi_{\text{new}}(a_i | s_i) = \log \pi_{\text{old}}(a_i | s_i)$ on both episodes, so the likelihood ratio $\rho_i = \exp(\log \pi_{\text{new}} - \log \pi_{\text{old}}) = 1$ on both episodes (within $10^{-6}$).

```python
import math

v, v_old, ret, eps = 2.0, 0.0, 0.0, 0.2
def value_loss(val):
    v_clip = min(max(val, v_old - eps), v_old + eps)
    return 0.5 * max((val - ret) ** 2, (v_clip - ret) ** 2)

h = 1e-6
grad_bias = (value_loss(v + h) - value_loss(v - h)) / (2.0 * h)
ratios = [math.exp(-1.23 - (-1.23)), math.exp(-0.77 - (-0.77))]
assert abs(grad_bias - 2.0) < 1e-6
assert all(abs(r - 1.0) < 1e-6 for r in ratios)
print(f"KA-774 grad_bias={grad_bias:.6f} ratios={ratios}")
```
