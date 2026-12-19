+++
rows = ["KA-667"]
carrier = "N26a-27"
+++

# KA-667: Good–Turing Monitor Exact Expectations (§26.9, §26.14)

- **Owner gate:** `GATE-NEMESIS-05` | **Due:** `M3` | **Tier · site:** `G0 · host` | **Label:** `DESIGN`
- **Tolerance / error budget:** `tolerance = { kind = "gate", id = "GATE-NEMESIS-05" }` (`DESIGN`: interval-membership rule — the realized unseen mass must lie inside the Good–Turing monitor's confidence interval at the declared repetition coverage with fixed seeds so a correct implementation passes with probability $> 0.999$).
- **Negative control:** A monitor that counts distinct observed modes divided by $N$ instead of modes seen once ($N_1 / N$), giving expectation `0.230` at $N = 20$ instead of `0.0635`.

## 1. Synthetic Failure-Mode Catalogue

Six mutually exclusive modes with exact probabilities summing to $1$:
$$p = \left(\frac{1}{2},\; \frac{1}{4},\; \frac{1}{8},\; \frac{1}{16},\; \frac{1}{32},\; \frac{1}{32}\right), \qquad \sum_{i=1}^{6} p_i = 1.$$

Draw $N = 20$ independent samples from $p$. Let $C_i \sim \operatorname{Binomial}(N, p_i)$ be the count of mode $i$, $N_1 = \sum_{i=1}^{6} \mathbf{1}[C_i = 1]$ the singleton count, $D = \sum_{i=1}^{6} \mathbf{1}[C_i \ge 1]$ the distinct-mode count, and $M_0 = \sum_{i=1}^{6} p_i \mathbf{1}[C_i = 0]$ the realized unseen probability mass.

## 2. Exact Expectations at $N = 20$

1. **Expected Good–Turing estimator $\mathbb{E}[N_1 / N]$:**
   $$\mathbb{E}\!\left[\frac{N_1}{N}\right] = \frac{1}{N}\sum_{i=1}^{6} N\, p_i (1 - p_i)^{N - 1} = \sum_{i=1}^{6} p_i (1 - p_i)^{19} = 0.06347306\dots \approx 0.0635.$$

2. **Expected realized unseen mass $\mathbb{E}[M_0]$:**
   $$\mathbb{E}[M_0] = \sum_{i=1}^{6} p_i (1 - p_i)^{20} = 0.05975658\dots \approx 0.0598.$$

3. **Negative control — distinct-mode fraction $\mathbb{E}[D / N]$:**
   $$\mathbb{E}\!\left[\frac{D}{N}\right] = \frac{1}{20}\sum_{i=1}^{6}\!\left(1 - (1 - p_i)^{20}\right) = 0.22963315\dots \approx 0.230.$$

The defect inflates the unseen-mass estimate by $0.230 / 0.0598 \approx 3.84\times$, outside any valid confidence interval around $0.0598$.
