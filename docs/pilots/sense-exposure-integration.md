# Pilot Protocol: Exposure Integration on the Analytic Moving-Bar Fixture (`PILOT-SENSE-01`)

- **Pilot ID:** `PILOT-SENSE-01`
- **Mechanism:** exposure integration: two or four sub-instants per row with the `mixed` mask
- **Tier:** `F` (Frontier)
- **Owner:** §20.7
- **Pilot bead:** `N20a-25`
- **Work package:** `WP-49`
- **Gated beads:** `["N20a-26"]`
- **Decision bead:** `N20a-27` (`KILL-EXPOSURE`)
- **Freeze date:** `2026-12-02`
- **Registration ledger sequence:** `0001`
- **Plan provenance:** §20.7, §0.1, §38.5, §20.21

---

## 1. Analytic Moving-Bar Fixture

A pinhole depth camera with focal length $f = 600\ \text{px}$, row width $W = 640\ \text{px}$ (pixel centers $u_i = i + 0.5$ for $i \in \{0, \dots, 639\}$), and global shutter over $[0, t_{\text{exp}}]$ observes a static background wall at depth $z_2 = 2.0\ \text{m}$. A foreground bar of physical width $w = 0.25\ \text{m}$ at depth $z_1 = 1.0\ \text{m}$ (projected image width $W_{\text{bar}} = f w / z_1 = 150.0\ \text{px}$) moves laterally at constant speed $v \ge 0$.

For sub-pixel phase $\delta_k = (k + 0.5) / 64$ ($k = 0, \dots, 63$), the bar's center at the exposure midpoint $t_{\text{exp}} / 2$ is $u_c = 320.0 + \delta_k$, so its left and right image edges evolve during $t \in [0, t_{\text{exp}}]$ as:

$$u_L(t) = u_c - \frac{W_{\text{bar}}}{2} + v_{\text{px}}\!\left(t - \frac{t_{\text{exp}}}{2}\right), \qquad u_R(t) = u_c + \frac{W_{\text{bar}}}{2} + v_{\text{px}}\!\left(t - \frac{t_{\text{exp}}}{2}\right),$$

where $v_{\text{px}} = f v / z_1$ (pixels per second). A ray at pixel center $u$ and instant $t$ observes depth $z_1$ iff $u_L(t) \le u < u_R(t)$, and $z_2$ otherwise.

### Closed-form known answers

1. **Edge sweep band width:** each edge sweeps a band of width
   $$B = \frac{f \cdot v \cdot t_{\text{exp}}}{z_1}\ \text{pixels}.$$
   Worked reference values at $f = 600\ \text{px}$, $z_1 = 1.0\ \text{m}$, $z_2 = 2.0\ \text{m}$, $t_{\text{exp}} = 10\ \text{ms}$:
   - $v = 0.1\ \text{m/s} \implies B = 0.6\ \text{px}$,
   - $v = 1.0\ \text{m/s} \implies B = 6.0\ \text{px}$,
   - $v = 3.0\ \text{m/s} \implies B = 18.0\ \text{px}$.
2. **Exact time-averaged truth:** for pixel center $u$, let $\alpha(u) \in [0, 1]$ be the exact fraction of $[0, t_{\text{exp}}]$ during which $u_L(t) \le u < u_R(t)$. Then $z_{\text{true}}(u) = \alpha(u) z_1 + (1 - \alpha(u)) z_2$.
3. **Midpoint sampler (Solid baseline):** casts one ray per pixel at $t_{\text{mid}} = t_{\text{exp}} / 2$. Produces zero `mixed` pixels at every speed.
4. **Exposure integration ($J \in \{2, 4\}$):** casts $J$ sub-instant rays per pixel at $t_j = t_{\text{exp}} (j + 0.5) / J$ ($j = 0, \dots, J - 1$). A pixel is masked `mixed` iff $\max_j z(u, t_j) - \min_j z(u, t_j) > \tau_{\text{mixed}}$ ($\tau_{\text{mixed}} = 0.05\ \text{m}$); otherwise it is valid with depth $\frac{1}{J} \sum_j z(u, t_j)$.
5. **Expected `mixed` pixels per row (phase-averaged):**
   - $J = 4$: sub-instants span $[t_{\text{exp}}/8,\ 7 t_{\text{exp}}/8]$ (duration $\frac{3}{4} t_{\text{exp}}$), giving expected count $2 \cdot B \cdot (3/4) = 1.5 B$ pixels per row (at $v = 1.0\ \text{m/s}$, $t_{\text{exp}} = 10\ \text{ms}$: $2 \times 6 \times 3/4 = 9.0\ \text{px/row}$).
   - $J = 2$: sub-instants span $[t_{\text{exp}}/4,\ 3 t_{\text{exp}}/4]$ (duration $\frac{1}{2} t_{\text{exp}}$), giving expected count $2 \cdot B \cdot (1/2) = B$ pixels per row.

---

## 2. Sweep Protocol (Frozen Before Execution)

1. **Speed range:** `0.05` to `3.0` m/s in 12 logarithmically spaced steps:
   $v_m = 0.05 \times (3.0 / 0.05)^{m/11}$ for $m = 0, \dots, 11$.
   *(Provenance: default hazard-list speed range per §20.7 / `N20a-25`; `registries/hazards/` has not yet landed at M0/M2 pilot execution time and is recorded as default-assumed.)*
2. **Exposures and phases:** $t_{\text{exp}} \in \{2, 8, 16\}\ \text{ms}$ (36 `(speed, exposure)` cells total, plus the worked verification at $10\ \text{ms}$), each averaged over 64 uniform sub-pixel phases $\delta_k = (k + 0.5) / 64$.
3. **Per-cell metrics:** for each `(v, t_exp)` cell, record for both midpoint and four-sample samplers:
   - mean `mixed` pixel count per row and masked-pixel fraction (`mixed / 640`),
   - mean absolute depth error against $z_{\text{true}}(u)$ over valid (unmasked) pixels, in metres.
4. **Noise scales (`assumed`):**
   - Depth noise at $z_1 = 1.0\ \text{m}$: $\sigma_z = 0.005\ \text{m}$ (`5.0 mm`, `assumed` reference depth card; replaced if a measured depth card lands before re-execution).
   - Static-scene baseline masked-pixel rate on the same two-edge geometry at $v = 0$: $p_{\text{static}} = 2 / 640 = 0.003125$ (one grazing/shadow dropout pixel per depth discontinuity), with binomial row sampling variation $\sigma_{\text{mask}} = \sqrt{p_{\text{static}}(1 - p_{\text{static}}) / 640} \approx 0.0022063$ (`0.2206%`, `assumed`).
5. **Candidate-only ray cost estimate:** if sub-instants are cast only for candidate pixels within $\pm \lceil B_{\max} \rceil$ pixels of each depth discontinuity (2 edges), the candidate count on a $W = 640$ row is $\min(W, 2 \cdot (2 \lceil B_{\max} \rceil + 1))$ and candidate fraction is $c = \text{candidates} / W$. Because the midpoint $t_{\text{exp}}/2$ is not one of the $J$ sub-instants for even $J \in \{2, 4\}$, each candidate costs $J$ additional rays, so the extra ray fraction is $J \cdot c$.
   - Worked reference row ($W = 640$, 2 edges, $B_{\max} = 18$ at $v = 3.0\ \text{m/s}$, $t_{\text{exp}} = 10\ \text{ms}$): $2 \times (2 \cdot 18 + 1) = 74$ candidates (`11.5625%`, printed `11.6%`); $J = 4$ adds `+46.25%` (`+46.3%`, above 25%); $J = 2$ adds `+23.125%` (`+23.1%`, below 25%).
   - Exposure sweep maxima ($v = 3.0\ \text{m/s}$): recorded for $t_{\text{exp}} \in \{2, 8, 16\}\ \text{ms}$ alongside the worked reference row.

---

## 3. Pilot Falsifier and Reachable Verdicts

Integration is **not built** (`do not build`, recorded in `pilots.toml` as `falsifier-holds`) if and only if, over the entire 12-speed × 3-exposure sweep:
- **(a)** the difference in mean absolute depth error between midpoint sampling and four-sample integration is strictly below $\sigma_z$ (`0.005 m`) at every `(v, t_exp)` cell, **and**
- **(b)** the difference in masked-pixel fraction between four-sample integration and midpoint sampling is strictly below $\sigma_{\text{mask}}$ (`0.0022063`) at every `(v, t_exp)` cell.

Otherwise the falsifier is rejected (`build`, recorded in `pilots.toml` as `falsifier-rejected`). The ray-count cost estimate is recorded for `KILL-EXPOSURE` (`N20a-27`) and does not enter the pilot falsifier verdict.

### Negative control (planted defect)

A planted four-sample sampler that evaluates all four sub-instants at $t_{\text{exp}} / 2$ instead of $t_{\text{exp}} (j + 0.5) / 4$ must yield zero `mixed` pixels and zero depth-error difference against midpoint sampling at every `(v, t_exp)` cell, causing the falsifier evaluator to return `do not build` (`falsifier-holds`).

---

## 4. Frozen `KILL-EXPOSURE` Decision Rule (For `N20a-27`)

This section freezes the `KILL-EXPOSURE` decision rule before the pilot's first run so `N20a-27` verifies this document's BLAKE3 digest and applies the rule unchanged.

### 4.1 Fallback (defined first)

**Midpoint sampling** (`[S]`, `GATE-SENS-06`): row $r$ of a frame starting at $t_s$ is cast from the sensor pose at $t_s + r t_{\text{row}} + t_{\text{exp}} / 2$. It represents motion during exposure as displacement, produces zero `mixed` pixels, costs one retraction per row and zero additional rays, and ships on either branch.

### 4.2 Trigger readings (either fires)

1. **Mask-statistic trigger ("changes no mask statistic beyond noise"):** fires iff `PILOT-SENSE-01` records status `falsifier-holds` (verdict `do not build`) over the frozen speed range (`0.05` to `3.0` m/s) and exposures (`{2, 8, 16}` ms).
2. **Cost trigger ("costs more than 25% of the ray stage"):**
   - **M2 paper-scale reading:** evaluated from `PILOT-SENSE-01`'s candidate-only ray-count estimate for the cheapest configuration ($J \in \{2, 4\}$ sub-instants, with any stated candidate-capacity bound that avoids truncating `mixed` edge bands on the fixture) that reproduces the fixture's `mixed` statistics; fires if every admissible configuration exceeds `25%` (`0.25`) added ray cost.
   - **Device confirmation reading:** re-evaluated from the measured ray-stage ratio once `N20a-26` exists on device; fires if the measured added ray-stage cost exceeds `25%` (`0.25`).

### 4.3 Reachable verdicts (`N40-03`)

- `not-fired`: `PILOT-SENSE-01` is `falsifier-rejected` **and** at least one admissible configuration stays at or below `25%` added ray cost (for example: two sub-instants with $\le 12.5\%$ candidate pixels, e.g., the worked $B_{\max} = 18$ row at $11.6\%$ candidates / $+23.1\%$ rays; or four sub-instants with a $\le 6.25\%$ candidate cap). `N20a-27` lists the admissible configurations in `docs/adr/ADR-KILL-EXPOSURE-M2.md`.
- `fired` (branch `"no mask statistic changed"`): `PILOT-SENSE-01` is `falsifier-holds`. `N20a-26` is not started; midpoint sampling ships as the sole camera exposure model.
- `fired` (branch `"cost above 25%"`): every truncation-free configuration exceeds `25%` added ray cost (at M2 paper estimate or on device re-read). `N20a-26` is cancelled or retired; midpoint sampling ships.

### 4.4 Re-arming clause

1. **Device measurement re-arming:** a `not-fired` M2 decision made from the paper-scale ray-count estimate automatically re-arms when `N20a-26` produces its first measured device ray-stage timing. Both the M2 paper estimate and the measured device ratio are recorded on `KILL-EXPOSURE`; if the measured ratio exceeds `0.25`, `KILL-EXPOSURE` fires (`cost above 25%`) via a dated ADR amendment (`N40-03`).
2. **Scope/card amendment re-arming:** if a registered task requires relative lateral speeds exceeding `3.0` m/s, or if a measured depth sensor card replaces the `assumed` $\sigma_z$ / static baseline, the pilot and decision may be re-opened only through a dated protocol/kill-gate amendment (`N40-03`) preserving this frozen protocol's digest and prior records append-only.
