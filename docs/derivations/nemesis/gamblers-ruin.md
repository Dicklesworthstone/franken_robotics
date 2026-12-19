+++
rows = ["KA-666"]
carrier = "BD-277, N26a-28, N26a-29, N26a-31"
+++

# KA-666: Gambler's Ruin on a Biased Random Walk for Multilevel Splitting (§26.9, §26.14)

- **Owner gate:** `GATE-NEMESIS-05` | **Due:** `M3` | **Tier · site:** `G0 · host` | **Label:** `DESIGN`
- **Tolerance / error budget:** `tolerance = { kind = "gate", id = "GATE-NEMESIS-05" }` (`DESIGN`: interval-membership rule — the closed-form truth $P(1 \to 20) = 1.504 \times 10^{-4}$ must lie inside the splitting estimator's nominal $(1 - \delta)$ confidence interval across seeded repetitions with fixed seeds and repetition counts chosen so a correct implementation passes with probability $> 0.999$).
- **Negative control (`CX-292`, `BD-277:nemesis-fork-same-key`):** Children forked without fresh post-fork randomness (keyed by parent address) return identical trajectories and are refused with `FROB-REF-569`.

## 1. Exact Closed-Form Hitting Probability

Let $X_t$ be a nearest-neighbor random walk on $\{0, 1, \dots, b\}$ with upward step probability $p = 0.4$ and downward step probability $q = 1 - p = 0.6$. The bias ratio is:
$$r = \frac{q}{p} = \frac{0.6}{0.4} = \frac{3}{2} = 1.5.$$

By the harmonic difference equation $h(a) = p\,h(a + 1) + q\,h(a - 1)$ with boundary conditions $h(0) = 0$ and $h(b) = 1$, the probability of hitting level $b$ before level $0$ starting from $a \in \{0, \dots, b\}$ is:
$$P(a \to b \text{ before } 0) = \frac{1 - r^a}{1 - r^b} = \frac{1 - 1.5^a}{1 - 1.5^b} = \frac{1.5^a - 1}{1.5^b - 1}.$$

For $a = 1$ and $b = 20$:
$$P(1 \to 20 \text{ before } 0) = \frac{1.5 - 1}{1.5^{20} - 1} = \frac{0.5}{(3/2)^{20} - 1} = \frac{2^{19}}{3^{20} - 2^{20}} = \frac{524{,}288}{3{,}485{,}735{,}825} = 1.5040956\dots \times 10^{-4} \approx 1.504 \times 10^{-4}.$$

## 2. Level-to-Level Splitting Factors ($1 \to 2 \to 4 \to 8 \to 16 \to 20$)

By the strong Markov property, $P(1 \to 20) = \prod_{k} P(\ell_{k-1} \to \ell_k \text{ before } 0)$ along the nested ladder $\ell = (1, 2, 4, 8, 16, 20)$:

| Transition $a \to b$ | Exact rational $(3^a 2^{b-a} - 2^b) / (3^b - 2^b)$ | Decimal (4 s.f.) |
|---|---:|---:|
| $1 \to 2$ | $2 / 5$ | `0.4` |
| $2 \to 4$ | $4 / 13$ | `0.3077` |
| $4 \to 8$ | $16 / 97$ | `0.1649` |
| $8 \to 16$ | $256 / 6817$ | `0.03755` |
| $16 \to 20$ | $(3^{16} - 2^{16}) 2^4 / (3^{20} - 2^{20})$ | `0.1973` |

Telescoping product check:
$$\frac{2}{5} \cdot \frac{4}{13} \cdot \frac{16}{97} \cdot \frac{256}{6817} \cdot \frac{16(3^{16} - 2^{16})}{3^{20} - 2^{20}} = \frac{524{,}288}{3{,}485{,}735{,}825} = 1.5041 \times 10^{-4}.$$
