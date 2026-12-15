+++
[[row]]
id = "KA-758"
tests = [
  "known_answers_tether::ka_758_closed_forms (N32-KA)",
  "frob_conformance::dispatcher::ka_758_mg1_table (N32a-20, BD-296)",
]
carrier = "N32a-20, BD-296"
+++

# KA-758 — Two-Class M/G/1 Dispatcher Queueing Table

- **Section:** §32.11.2, §32.20 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-10`
- **Tier / site:** `G1 · daemon` (simulated under deterministic simulation runtime with fake device; real dispatcher at M3)
- **Tolerance:** `rel 0.05` (5% per cell at $10^6$ simulated jobs, TARGET)
- **Label:** `DESIGN`
- **Due:** `M3`
- **Negative control:** Priority without preemption (`CX-351`).

## Derivation

Service mix: 90% short interactive jobs with $S_1 = 10\text{ s}$ and 10% long batch jobs with $S_2 = 30\text{ min} = 1{,}800\text{ s}$:
- $E[S] = 0.9 \times 10 + 0.1 \times 1{,}800 = 9 + 180 = 189\text{ s}$.
- $E[S^2] = 0.9 \times 10^2 + 0.1 \times 1{,}800^2 = 90 + 324{,}000 = 324{,}090\text{ s}^2$.

At total utilization $\rho \in \{0.5, 0.7, 0.8, 0.9\}$:
- Total arrival rate $\lambda = \rho / E[S] = \rho / 189\text{ s}^{-1}$.
- Short-class arrival rate $\lambda_1 = 0.9\lambda$ and short-class load $\rho_1 = \lambda_1 E[S_1] = \frac{9}{189}\rho = \frac{\rho}{21}$.
- Residual work $W_0 = \frac{1}{2}\lambda E[S^2] = \frac{324{,}090}{378}\rho = \frac{18{,}005}{21}\rho\text{ s}$.

By Pollaczek–Khinchine:
1. First-come mean wait: $W_{\text{FIFO}} = W_0 / (1 - \rho) \in \{857.4, 2000.6, 3429.5, 7716.4\}\text{ s}$ (printed `857, 2,001, 3,430, 7,716 s`).
2. Non-preemptive priority mean wait for short class: $W_{\text{prio},1} = W_0 / (1 - \rho_1) \in \{439.1, 620.9, 713.1, 806.2\}\text{ s}$ (printed `439, 621, 713, 806 s`).
3. Preempt-resume mean wait for short class (excluding quantum): $W_{\text{pre},1} = \frac{\lambda_1 E[S_1^2]}{2(1 - \rho_1)} \in \{0.122, 0.172, 0.198, 0.224\}\text{ s}$ (printed `0.12, 0.17, 0.20, 0.22 s` plus one quantum).
4. Long-job slowdown factor under preempt-resume: $\frac{1}{1 - \rho_1} - 1 = \frac{\rho_1}{1 - \rho_1} \in \{2.44\%, 3.45\%, 3.96\%, 4.48\%\}$ (printed `2.4%, 3.4%, 4.0%, 4.5%`).

```python
from fractions import Fraction

es = Fraction(9, 10) * 10 + Fraction(1, 10) * 1800
es2 = Fraction(9, 10) * 100 + Fraction(1, 10) * (1800 ** 2)
assert es == 189 and es2 == 324090

rhos = [Fraction(5, 10), Fraction(7, 10), Fraction(8, 10), Fraction(9, 10)]
exp_fifo = [857.4, 2000.6, 3429.5, 7716.4]
exp_prio = [439.1, 620.9, 713.1, 806.2]
exp_pre = [0.122, 0.172, 0.198, 0.224]
exp_slow = [2.44, 3.45, 3.96, 4.48]

rows = []
for rho, ef, ep, epr, esl in zip(rhos, exp_fifo, exp_prio, exp_pre, exp_slow):
    lam = rho / es
    lam1 = Fraction(9, 10) * lam
    rho1 = lam1 * 10
    w0 = lam * es2 / 2
    wfifo = float(w0 / (1 - rho))
    wprio = float(w0 / (1 - rho1))
    wpre = float((lam1 * 100) / (2 * (1 - rho1)))
    slow = float(rho1 / (1 - rho1)) * 100.0
    assert abs(wfifo - ef) < 0.06
    assert abs(wprio - ep) < 0.06
    assert abs(wpre - epr) < 0.0006
    assert abs(slow - esl) < 0.006
    rows.append(f"rho={float(rho):.1f}:fifo={wfifo:.1f},prio={wprio:.1f},pre={wpre:.3f},slow={slow:.2f}%")
print("KA-758 " + " ".join(rows))
```
