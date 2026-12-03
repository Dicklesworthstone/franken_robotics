# Coupling-Budget Pilot Report (`PILOT-COUPLING-01`, `N25e-01`)

- **Pilot ID:** `PILOT-COUPLING-01`
- **Bead:** `N25e-01` (`WP-66`, `M4`)
- **Integrated gate (pilot reading):** `GATE-AUGUR-25`
- **Kill gate:** `KILL-COUPLING` (M4 finite clause `N25ex-01`; M8 tray clause `N25e-06`)
- **Frozen protocol:** `docs/pilots/PILOT-COUPLING-01.md` (`blake3:6a12518b797c6cccc6c51d47d3b9cbb22b3f638a8f9349b93c20fffa69f7ad79`)
- **Canonical JSON receipt:** `blake3:00bb3da07b2a047eceb56c33021667364a8050b54d01c06114690ebab6fc5f8a` (`D0`, exact rational arithmetic)
- **Evidence class:** `Tested` for "no violation on 200 finite Markov fixtures" (proves nothing about physical transfer; tray stage is `N25e-04`).

## 1. Falsifier, Outcome, and First Reading of `KILL-COUPLING`

- **Frozen falsifier:** one transported bound of 200 violated by the exact target value (`LB_chance > P_B(accept)` or `|E_B - E_A| > B * sum_eps`).
- **Outcome:** **`falsifier-rejected`** (`chance_violations = 0`, `expectation_violations = 0`, `total_violations = 0` across `200` fixtures, seeds `0..200`).
- **First reading of `KILL-COUPLING` (M4 `N25ex-01`, M8 `N25e-06`):** no violated bound (0 of 200 violated for chance and expectation bounds).

## 2. Stated Benefit Ceiling and Slack-Threshold Evidence

- **Ceiling (stated before measurement):** the budget helps only when `sum_eps` is smaller than the claim's slack; it saves one qualification study per transported skill whose `sum_eps` is below the claim slack and **no simulation time** (`none on speed`).

| Claim slack threshold | Fixtures with `sum_eps < threshold` | Exact share | Decimal share |
|---|---:|---|---:|
| `0.01` (`1/100`) | 68 / 200 | `17/50` | `0.3400` |
| `0.02` (`1/50`) | 86 / 200 | `43/100` | `0.4300` |
| `0.05` (`1/20`) | 111 / 200 | `111/200` | `0.5550` |

## 3. Distribution of Coupling Budget and Slack (`200` Fixtures)

| Quantity | Min | Median | P90 | Max |
|---|---:|---:|---:|---:|
| `sum_eps` | `0` (0.0000) | `3/100` (0.0300) | `49/50` (0.9800) | `18/5` (3.6000) |
| Chance slack `P_B - LB` | `0` (0.0000) | `589698339/20000000000` (0.0295) | `2491677/2500000` (0.9967) | `14061805036923023976000404068434333/3906250000000000000000000000000000` (3.5998) |
| Expectation slack `B*sum_eps - |E_B - E_A|` | `0` (0.0000) | `4947613560661384355742805779033/55000000000000000000000000000000` (0.0900) | `47840492723615105518239/10000000000000000000000` (4.7840) | `163083841566129633569889220080553/5500000000000000000000000000000` (29.6516) |

## 4. Known-Answer Fixtures (`augur-late-01`, `augur-late-02`)

- **Fixture 0 (`augur-late-01`, two-outcome reversal):** `sum_eps = 49/50` (`0.98`), `P_A = 99/100`, transported `LB = 1/100` (`0.01`), exact `P_B = 1/100` (`0.01`), chance slack `0`, claim `>= 95/100` transported = `false`.
- **Fixture 1 (`augur-late-02`, ten-step chain):** `sum_eps = 3/100` (`0.03`), `P_A = 99/100`, transported `LB = 24/25` (`0.96`), exact `P_B = 0.960669` (`>= 0.96`, holds = `true`), chance slack `0.000669`.

## 5. Negative Controls (Falsifier Power)

| Control | Witness seed | Reported budget | Reported `LB` | Exact `P_B` | Violations | Caught |
|---|---:|---|---|---|---:|---|
| `mean-instead-of-max` | 1001 | `1/4` | `3/4` | `1/2` | 2 | `true` |
| `universal-label` | 0 | `0` | `99/100` | `1/100` | 2 | `true` |
| `unpreserved-feature` | 1003 | `0` | `1` | `0` | 1 | `true` |

All controls caught: `true`.
