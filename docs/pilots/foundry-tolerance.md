# PILOT-FOUNDRY-01 · sensitivity-driven tolerance allocation on a planar four-bar linkage

Frozen 2026-12-13 for `N31b-08`, `WP-71`, §31.11, §31.19 (pilot table row 2), C-35, GB-37.
This pilot gates `N31a-31`, `N31a-32`, `N31a-33`, `N31a-56`, and `BD-406` individually.
`N31b-18` decides `KILL-TOLERANCE` at M5.

No allocation, band-extreme evaluation, or Monte Carlo run has been executed before this
protocol is committed and hashed into `crates/frob-conformance/registry/pilots.toml`.

## 1. Frozen Fixture and Nominal Geometry

A planar Grashof crank-rocker four-bar linkage with a coupler point, assembled in the open
(elbow-up, $\sigma = +1$) branch with fixed first ground pivot $O_2 = (0, 0)$:

- Eight independent toleranced features $x = (L_1, L_2, L_3, L_4, x_{O4}, y_{O4}, c_x, c_y)$
  in metres (all exact rational nominal values):
  1. `L1`: ground-link machined span along the base rail, nominal $120/1000 = 0.120\text{ m}$.
  2. `L2`: crank length $|A - O_2|$, nominal $35/1000 = 0.035\text{ m}$.
  3. `L3`: coupler length $|B - A|$, nominal $110/1000 = 0.110\text{ m}$.
  4. `L4`: rocker length $|B - O_4|$, nominal $95/1000 = 0.095\text{ m}$.
  5. `x_O4`: second ground-pivot bore $x$-position offset from the end of link 1, nominal $0\text{ m}$,
     so the actual second ground pivot sits at $O_{4,x} = L_1 + x_{O4}$.
  6. `y_O4`: second ground-pivot bore $y$-position, nominal $0\text{ m}$, so $O_{4,y} = y_{O4}$.
  7. `cx`: coupler-point coordinate along the unit coupler axis $\hat{u}_3 = (B - A)/L_3$,
     nominal $60/1000 = 0.060\text{ m}$.
  8. `cy`: coupler-point coordinate along the perpendicular coupler axis
     $\hat{v}_3 = (-u_{3,y}, u_{3,x})$, nominal $35/1000 = 0.035\text{ m}$.
- Grashof check: shortest + longest $= 0.035 + 0.120 = 0.155\text{ m} < 0.110 + 0.095 = 0.205\text{ m}$.
  Across the full crank revolution the transmission angle stays in $[48.31^\circ, 97.98^\circ] \subset [40^\circ, 140^\circ]$.
- Five registered crank angles spanning the working stroke:
  $\theta_2 \in \{40^\circ, 60^\circ, 80^\circ, 100^\circ, 120^\circ\}$.
- Loop closure at crank angle $\theta_2$:
  - $A = (L_2 \cos\theta_2, L_2 \sin\theta_2)$, $O_4 = (L_1 + x_{O4}, y_{O4})$, $r = O_4 - A$, $d = \|r\|$.
  - $a_{\text{proj}} = (d^2 + L_3^2 - L_4^2)/(2d)$, $h = \sqrt{L_3^2 - a_{\text{proj}}^2}$ (if $h^2 \le 0$ the
    linkage fails to assemble and counts as out of specification).
  - $\hat{e} = r / d$, $B = A + a_{\text{proj}} \hat{e} + h (-\hat{e}_y, \hat{e}_x)$.
  - $\hat{u}_3 = (B - A)/L_3$, $\hat{v}_3 = (-u_{3,y}, u_{3,x})$, $P = A + c_x \hat{u}_3 + c_y \hat{v}_3$.
- Registered projection unit direction: $\hat{d} = (3/5, 4/5)$.
- Quantity of interest at angle $j \in \{1..5\}$: $q_j(x) = P(x; \theta_{2,j}) \cdot \hat{d}$,
  error $e_j(x) = q_j(x) - q_j(x_{\text{nom}})$, functional error $E(x) = \max_{j=1..5} |e_j(x)|$.
- Specification: $E(x) \le M$ with $M = 300\ \mu\text{m} = 3 \times 10^{-4}\text{ m}$, $k = 3$,
  coverage target $p^* = 0.9973$ ($\sqrt{B} \approx M/3 = 100\ \mu\text{m}$).

## 2. Exact Sensitivities and Two Arms (Sibling `fs-toleralloc`)

- Exact first-order derivatives $s^{(j)}_i = \partial q_j / \partial x_i$ are computed
  symbolically by implicit differentiation of the closed-form loop-closure equations at
  $x_{\text{nom}}$ for every angle $j \in \{1..5\}$ and cross-checked against central finite
  differences ($\Delta = 10^{-6}\text{ m}$) to relative error $< 10^{-6}$.
- Governing angle $j^* = \arg\max_{j \in \{1..5\}} \|s^{(j)}\|_2$ (worst equal-tolerance variance).
- Variance budget $B = \text{fs\_toleralloc::variance\_budget}(M, p^*)$.
- **Arm (a) — Allocated:** `fs_toleralloc::allocate` on the eight features with sensitivities
  $|s^{(j^*)}_i|$, equal cost coefficients $c_i = 1.0$, and $k = 3$, producing tolerances $t^{\text{alloc}}_i$
  and $1/t$ cost $C_{\text{alloc}} = \sum_i 1/t^{\text{alloc}}_i$.
- **Arm (b) — Equal tolerances:** uniform $t_{\text{eq}} = k \sqrt{B / \sum_i (s^{(j^*)}_i)^2}$
  meeting the exact same variance budget $B$ at $j^*$, with $1/t$ cost $C_{\text{eq}} = 8 / t_{\text{eq}}$
  and cost ratio $C_{\text{alloc}} / C_{\text{eq}}$.

## 3. Band-Extreme Linearization Check (`N31a-33` Rule)

Evaluated for Arm (a) at every crank angle $j \in \{1..5\}$:
- Every single-feature extreme ($\pm t^{\text{alloc}}_i$, all other features nominal; 16 evaluations/angle):
  feature $i$ fails if $|q_j(x_{\text{nom}} \pm t^{\text{alloc}}_i e_i) - q_j(x_{\text{nom}}) \mp s^{(j)}_i t^{\text{alloc}}_i| > 0.1 M$
  (or closure fails).
- Every corner $c \in \prod_{i=1}^8 \{-t^{\text{alloc}}_i, +t^{\text{alloc}}_i\}$ ($2^8 = 256$ corners/angle):
  compute discrepancy $d_j(c) = |q_j(x_{\text{nom}} + c) - q_j(x_{\text{nom}}) - \sum_{i=1}^8 s^{(j)}_i c_i|$.
  Whenever $d_j(c) > 0.1 M$ (or closure fails), attribute the corner by testing single-feature
  returns to nominal (every feature $i$ whose return lowers $d_j$ to $\le 0.1 M$ is attributed);
  if no single feature suffices, take the smallest subset greedily in order of largest reduction
  in $d_j$ until $d_j \le 0.1 M$.
- A feature failing at any of the five angles counts once. Failing-feature share $f_{\text{fail}} = n_{\text{fail}}/8$.
  `KILL-TOLERANCE` band-extreme clause fires when $f_{\text{fail}} > 1/5$ (2 or more of 8 features).

## 4. Held-Out Monte Carlo

- Sample size: $N = 100{,}000$ independent draws of $\delta x_i \sim \mathcal{N}(0, (t_i/3)^2)$.
- Held-out PRNG: deterministic `SplitMix64` + Box-Muller transform in IEEE-754 `f64`, seeded with
  frozen held-out seed `0x4E33316230380001` (`5634901381148442625`). This seed is registered here
  before any allocation runs and is never used for tuning or controls (control seed is distinct:
  `0x4E333162303800FF`; seed reuse is refused).
- Each draw is evaluated through exact nonlinear loop closure at all five registered crank angles.
  Coverage is the fraction of draws with valid closure and $|e_j| \le M$ for all $j \in \{1..5\}$.
- Target threshold: $p_{\text{min}} = p^* - z_{0.99}\sqrt{p^*(1-p^*)/N}$ where
  $z_{0.99} = \Phi^{-1}(0.99) = 2.3263478740408408$, giving $p_{\text{min}} = 0.99691709...$
  (`0.99692` to five decimal places; unrounded value used for exact comparison).

## 5. Falsifier, Controls, and Decision Rule

- **Falsifier:** held-out coverage of the allocated arm $< p_{\text{min}}$ (`0.99692`), OR
  band-extreme failing-feature share $> 1/5$ ($\ge 2$ of 8 features).
- **Controls (all four must pass before accepting any verdict):**
  1. *Known answer:* two-feature worked case ($s = [1, 4], c = [1, 1], k = 3, \sqrt{B} = 10\ \mu\text{m}$)
     through `fs_toleralloc::allocate` gives $15.990412\ \mu\text{m}$ and $6.345799\ \mu\text{m}$
     and cost ratio $0.8008$.
  2. *Potency:* near-singular four-bar configuration at transmission angle $\mu = 10^\circ$
     (evaluated with distinct control seed `0x4E333162303800FF`) fails coverage ($< p_{\text{min}}$).
  3. *Null:* equal-tolerance arm on the registered non-singular linkage meets coverage ($\ge p_{\text{min}}$).
  4. *Zero sensitivity:* adding a ninth feature with zero first-order sensitivity ($q + x_9^2$ at $x_9 = 0$)
     is refused by `fs_toleralloc::allocate` (`ScalarIssue::NonPositive`), never loosened.
- **Verdict mapping (`frob.gauntlet.pilot/1`):**
  - `falsifier-rejected` iff allocated coverage $\ge p_{\text{min}}$ and failing-feature share $\le 1/5$
    and all self-checks and controls pass.
  - `falsifier-holds` if allocated coverage $< p_{\text{min}}$ or failing-feature share $> 1/5$
    (consequence recorded: worst-case boxes per interface via interval evaluation).
- **Ceiling:** lower cost under an assumed $1/t$ cost law only ($19.9\%$ cheaper on the two-feature
  worked case); no speed gain and no currency figure is claimed.
- **Tool:** standalone Rust pilot runner `tools/pilots/foundry_tolerance` linked directly against
  pinned sibling `frankensim/crates/fs-toleralloc` (`efa657c166071826221ebf8936254fd28947fca7`),
  driven by `scripts/pilots/foundry_tolerance.sh`.
