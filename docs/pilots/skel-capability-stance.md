# Pilot Protocol: Capability Tables and the Composed Quasi-Static Screen (`PILOT-SKEL-06`)

- **Pilot ID:** `PILOT-SKEL-06`
- **Mechanism:** capability tables and the composed quasi-static screen (`frob-analyze`, §14.16)
- **Tier:** `F` (Frontier)
- **Owner:** §14.16
- **Pilot bead:** `N14b-27`
- **Gated beads:** `N14b-28` (`module.characterize` / capability tables), `N14b-29` (composed quasi-static screen)
- **Work package:** `WP-38`
- **Milestone:** `M3`
- **Kill gate:** `KILL-SKEL-CELL`
- **Freeze date:** `2026-12-03`
- **Registration ledger sequence:** `0001`
- **Load-sharing / authority model (§28.4):** independent foot-force authority (each stance foot commands any wrench inside its module capability set independently; passive equal-spring load sharing is NOT assumed and would produce different verdicts)
- **Plan provenance:** §14.16, §0.7, §28.4, §38.5

---

## 1. Frozen Machine-Readable Protocol Parameters

`tools/pilots/capability_stance.py` (invoked via `scripts/pilots/capability_stance.sh`) hashes this entire file with BLAKE3 and embeds the digest into its receipt and NDJSON event stream.

```toml
schema = "frob.skel.capability-pilot-protocol/1"
pilot_id = "PILOT-SKEL-06"
bead = "N14b-27"
authority_model = "independent-foot-forces"
gravity_num = 981
gravity_den = 100
link_length_num = 1
link_length_den = 4
torque_limit_num = 10
torque_limit_den = 1
foot_half_span_num = 1
foot_half_span_den = 5
random_cases = 1000
random_seed = 20261203
com_bound_m = "0.15"
mass_min_kg = "8.0"
mass_max_kg = "20.0"
inclined_slope_deg = "30.0"
friction_mu = "0.5"
friction_cone_sides = 16
direction_sets = [6, 26, 98]
primary_directions = 26
outer_safety_pad_n = "1e-9"
inner_safety_shrink = "1e-9"
```

---

## 2. Stated Benefit Ceiling (Frozen Before Any Measurement)

The composed screen decides only what quasi-static composition of module capability tables can decide:

- It removes whole-robot checks only for candidates that it **excludes** (`outer` infeasible with a Farkas certificate) or **admits** (`inner` feasible with an explicit convex-combination witness).
- It removes **zero** work for `unresolved` candidates (`outer` feasible, `inner` infeasible).
- Limbs coupled through a light moving base are not isolated at their ports, so **no dynamic verdict is composed**.

---

## 3. Hand-Checkable Fixture and Exact Rational Predictions

Four identical one-joint horizontal legs, each of link length $L = 1/4\text{ m}$ and joint torque limit $\tau_{\max} = 10\text{ N}\cdot\text{m}$, giving vertical foot force $f_{z,i} \in [0, 40]\text{ N}$ (unilateral contact; feet cannot pull). Square stance with foot coordinates $(x_i, y_i) \in \{(\pm 1/5, \pm 1/5)\}\text{ m}$ (`FL = (+1/5, +1/5)`, `FR = (+1/5, -1/5)`, `RL = (-1/5, +1/5)`, `RR = (-1/5, -1/5)`), gravity $g = 981/100\text{ m/s}^2$.

| Case ID | Description | Mass (kg) | CoM $(x, y)$ (m) | Stance Set | Exact Rational Prediction |
|---|---|---:|---|---|---|
| `H1_centered_4foot` | Centre of mass centred, four feet down | `16` | `(0, 0)` | `{FL, FR, RL, RR}` | $W = 3924/25 = 156.96\text{ N}$; $f_i = 981/25 = 39.24\text{ N} \le 40\text{ N}$; **admitted** (`inner`) |
| `H2_shifted_4foot` | Centre of mass `0.05` m forward, four feet down | `16` | `(1/20, 0)` | `{FL, FR, RL, RR}` | Front pair requires $(5/8) W = 981/10 = 98.1\text{ N} > 2 \times 40 = 80\text{ N}$; **excluded** (`outer`). Exact Farkas certificate: $0.2 \sum f_i + \sum x_i f_i = 0.4(f_{\text{FL}} + f_{\text{FR}}) = 0.25 W = 981/25 = 39.24\text{ N}\cdot\text{m} > 0.4 \times 80 = 32\text{ N}\cdot\text{m}$ (deficit $181/25 = 7.24\text{ N}\cdot\text{m}$, residual `0`) |
| `H3_trot_counterexample` | Centred, trot (two diagonal feet down) | `16` | `(0, 0)` | `{FL, RR}` | Each stance foot requires $W/2 = 1962/25 = 78.48\text{ N} > 40\text{ N}$; **excluded** (`outer`). Counterexample proving a four-foot verdict cannot be reused across stance sets |
| `H4_boundary_exact` | Centred, exact boundary mass `16000/981` kg | `16000/981` | `(0, 0)` | `{FL, FR, RL, RR}` | $W = 160\text{ N}$ exact; $f_i = 40\text{ N}$ exact on boundary; **admitted** by exact solver (`outer` must NOT exclude; `inner` may admit or leave `unresolved`) |

---

## 4. Random Part (1,000 Seeded Cases — Outcome Not Known in Advance)

- **Sample count & seed:** $N = 1{,}000$ independent cases generated from deterministic SHA-256 counter stream seeded with `random_seed = 20261203`.
- **Sampling domain:**
  - Centre of mass $(x_{\text{cm}}, y_{\text{cm}})$ uniform on $[-0.15, 0.15]^2\text{ m}$.
  - Body mass $m$ uniform on $[8, 20]\text{ kg}$, weight $W = m \cdot 9.81\text{ N}$.
  - Stance set $S$ drawn uniformly from the 7 nonempty sets: `{4-foot, 4 three-foot subsets, 2 diagonal pairs}`.
- **Inclined-link 3D leg capability set $\mathcal{W}_{\text{leg}} \subset \mathbb{R}^3$:**
  - Each leg link of length $L = 0.25\text{ m}$ slopes $\alpha = 30^\circ$ below horizontal outward from hip to foot (`+x` for front legs `FL, FR`; `-x` for rear legs `RL, RR` by a $180^\circ$ $z$-rotation of the same module capability table).
  - Foot force $f = (f_x, f_y, f_z)$ in the leg's local frame (with $+x$ along the outward hip-to-foot horizontal projection) satisfies:
    1. Unilateral normal force: $f_z \ge 0$.
    2. Inscribed polyhedral 16-gon friction cone ($\mu = 0.5$): vertices on the circle $\sqrt{f_x^2 + f_y^2} = \mu f_z$ at angles $2\pi j / 16$ ($j = 0, \dots, 15$, including $(\pm 0.5 f_z, 0, f_z)$), defined by the 16 facet half-spaces $\cos((2k+1)\pi / 16)\, f_x + \sin((2k+1)\pi / 16)\, f_y \le \mu \cos(\pi / 16)\, f_z$ for $k = 0, \dots, 15$ so every feasible force strictly satisfies $\sqrt{f_x^2 + f_y^2} \le \mu f_z$.
    3. Joint torque limit ($\tau_{\max} = 10\text{ N}\cdot\text{m}$): $|L(\cos\alpha\, f_z + \sin\alpha\, f_x)| \le \tau_{\max}$.
  - Because $\tan 30^\circ = 1/\sqrt{3} \approx 0.5774 < 1/\mu = 2$ (critical unboundedness slope $\arctan(2) \approx 63.43^\circ$), $\mathcal{W}_{\text{leg}}$ is compact and bounded with maximum vertical force $f_{z,\max} = 10 / (0.25 (\cos 30^\circ - 0.5 \sin 30^\circ)) \approx 64.9324\text{ N}$ attained at $(f_x, f_y, f_z) = (-0.5 f_{z,\max}, 0, f_{z,\max})$.
- **Direction sets for outer/inner table construction:**
  - `6` directions: normalized unit vectors of $\{0, \pm 1\}^3$ with $\|v\|_1 = 1$.
  - `26` directions (primary): all normalized nonzero vectors of $\{-1, 0, 1\}^3$.
  - `98` directions (refinement comparison): all 98 primitive normalized nonzero lattice vectors of $\{-2, -1, 0, 1, 2\}^3$.
- **Table construction & composed screen:**
  - **Outer half-spaces:** for each unit direction $u_k$, solve $h(u_k) = \max_{f \in \mathcal{W}_{\text{leg}}} u_k^\top f$ via `scipy.optimize.linprog(..., method="highs")`, padded outward by $\varepsilon_{\text{out}} = 10^{-9}\text{ N}$ so $\mathcal{W}_{\text{leg}} \subseteq \mathcal{W}_{\text{outer}}$ strictly despite floating-point rounding.
  - **Inner vertex hull:** collect all distinct attaining feasible vertices $v_k \in \mathcal{W}_{\text{leg}}$ (plus the zero wrench $0 \in \mathcal{W}_{\text{leg}}$), verified against every exact constraint and contracted strictly inward toward an interior centroid by $10^{-9}$ so $\mathcal{W}_{\text{inner}} \subseteq \mathcal{W}_{\text{leg}}$ strictly.
  - **Three LPs per case** (exact static equilibrium $\sum f_{x,i} = 0$, $\sum f_{y,i} = 0$, $\sum f_{z,i} = W$, $\sum y_i f_{z,i} = y_{\text{cm}} W$, $\sum (-x_i f_{z,i}) = -x_{\text{cm}} W$, $\sum (x_i f_{y,i} - y_i f_{x,i}) = 0$ over $i \in S$):
    1. Exact program ($f_i \in R_i \mathcal{W}_{\text{leg}}$).
    2. Outer program ($f_i \in R_i \mathcal{W}_{\text{outer}}$) $\implies$ verdict `outer` if infeasible.
    3. Inner program ($f_i \in R_i \mathcal{W}_{\text{inner}}$) $\implies$ verdict `inner` if feasible.
    4. Otherwise verdict `unresolved`.

---

## 5. Falsifier and Reported Quantities

- **Falsifier (grounds for rejecting funding):**
  - Any `outer` exclusion of a case (hand or random) that the exact program or hand distribution satisfies (**unsound exclusion**), OR
  - Any `inner` admission of a case (hand or random) that the exact program refutes (**unsound admission**).
  - Required threshold: `0` unsound exclusions and `0` unsound admissions across all 4 hand cases and all 1,000 random cases.
- **Reported (not a falsifier):**
  - Full confusion matrix (`exact_feasible` / `exact_infeasible` $\times$ `outer` / `inner` / `unresolved`) for the primary 26-direction table (cells summing to 1,000).
  - `unresolved` share across `6`, `26`, and `98` directions for comparison against the usefulness clause of `KILL-SKEL-CELL`.

---

## 6. Declared Negative Controls (`E2E_PLANT_FAILURE`)

1. `inward-outer`: shrink outer half-space bounds inward by 1% ($h'(u) = 0.99 \cdot h(u)$) — must produce at least one unsound exclusion on `H4_boundary_exact` (and trigger the falsifier).
2. `outward-inner`: scale inner vertices outward by 1% ($v'_k = 1.01 \cdot v_k$) — must produce at least one unsound admission on the exact-infeasible cases (and trigger the falsifier).
3. `stance-blind`: ignore the stance set and always compose all four feet — must falsely admit `H3_trot_counterexample` (and trigger the falsifier).

---

## 7. Explicit Scope Limits (What This Pilot Does Not Do)

This pilot intentionally excludes:

- Hardware / actuator / material cards (nominal paper numbers only).
- Joint velocities, speed-torque curves, duty cycles, thermal/heat limits, and power-bus budgets.
- Pose cells (one fixed pose per leg rather than a workspace pose box).
- Rigid-body dynamics, contact impulse transitions, or moving-base coupling (force-only quasi-static equilibrium).
- Passive compliance or equal-spring load sharing (verdicts hold under independent foot-force authority only).
- Production workspace code (`frob-analyze` capability tables and composed screen are deferred to `N14b-28` and `N14b-29`).
