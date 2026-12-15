+++
[[row]]
id = "KA-773"
tests = [
  "frob_conformance::ppo::ppo_clip_surrogate_probe (BD-034)",
  "frob_cortex::ppo::clipped_surrogate_update (N23a-10)",
]
carrier = "BD-034, N23a-10"
+++

# KA-773 — PPO Clipped Surrogate with Negative Advantage

- **Section:** §33.11 row 1 (Appendix M.32)
- **Owner gate:** `INT-FSIM-06`
- **Tier / site:** `G1 · host`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Control kind:** `mutation`
- **Expected control observation (FACT to recheck at pinned sibling commit):** The reported sibling code path (reversed clip branch) gives finite-difference gradients `−0.25, −0.5, 0` in the log standard deviation at $\rho = 0.5, 1, 2$ instead of `0, −0.5, −1`.

## Derivation

For PPO clipped surrogate $L(\rho) = \min(\rho \hat{A}, \operatorname{clip}(\rho, 1-\varepsilon, 1+\varepsilon)\hat{A})$ with $\hat{A} = -1$ and $\varepsilon = 0.2$:
- At $\rho = 0.5$: $\rho \hat{A} = -0.5$ and $\operatorname{clip}(0.5, 0.8, 1.2)\hat{A} = 0.8(-1) = -0.8$. The clipped branch is strictly smaller ($-0.8 < -0.5$), so $L = -0.8$ and $\frac{\partial L}{\partial \rho} = 0$.
- At $\rho = 2.0$: $\rho \hat{A} = -2.0$ and $\operatorname{clip}(2.0, 0.8, 1.2)\hat{A} = 1.2(-1) = -1.2$. The unclipped branch is strictly smaller ($-2.0 < -1.2$), so $L = -2.0$ and $\frac{\partial L}{\partial \rho} = -1$.
- For a 1D Gaussian policy at $a = \mu$ (so $\log \pi = -\log \sigma - \tfrac{1}{2}\log(2\pi)$ and $\frac{d\rho}{d\log\sigma} = -\rho$, or with standardized action $z = (a-\mu)/\sigma$ having $\frac{\partial \log\pi}{\partial \log\sigma} = z^2 - 1 = 0.5$ at $z^2 = 1.5$): $\frac{\partial L}{\partial \log\sigma} = \frac{\partial L}{\partial \rho} \cdot \rho \cdot (z^2 - 1)$ evaluates to `(0, -0.5, -1)` at $\rho \in (0.5, 1, 2)$ when $z^2 - 1 = 0.5$! Under the reversed-clip bug ($\max$ instead of $\min$), the active regions invert and the same derivatives become `(-0.25, -0.5, 0)`.

```python
def ppo_loss(rho, adv=-1.0, eps=0.2):
    clipped = min(max(rho, 1.0 - eps), 1.0 + eps)
    return min(rho * adv, clipped * adv)

def ppo_loss_buggy(rho, adv=-1.0, eps=0.2):
    clipped = min(max(rho, 1.0 - eps), 1.0 + eps)
    return max(rho * adv, clipped * adv)

assert abs(ppo_loss(0.5) - (-0.8)) < 1e-12
assert abs(ppo_loss(2.0) - (-2.0)) < 1e-12
# With d(log pi)/d(log sigma) = 0.5 (i.e. z^2 - 1 = 0.5), rho(h) = rho0 * exp(0.5 * h).
h = 1e-6
def fd(fn, rho0):
    import math
    return (fn(rho0 * math.exp(0.5 * h)) - fn(rho0 * math.exp(-0.5 * h))) / (2.0 * h)

grads = [round(fd(ppo_loss, r), 6) for r in (0.5, 1.0, 2.0)]
buggy = [round(fd(ppo_loss_buggy, r), 6) for r in (0.5, 1.0, 2.0)]
assert grads == [0.0, -0.5, -1.0], grads
assert buggy == [-0.25, -0.5, 0.0], buggy
print(f"KA-773 grads={grads} buggy={buggy}")
```
