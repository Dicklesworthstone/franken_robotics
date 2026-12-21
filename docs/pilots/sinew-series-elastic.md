# Pilot Protocol: Two-Mass Resonance by Hand for Series Elasticity (`PILOT-SINEW-01`)

**Bead:** `N15b-19` (`WP-33`, Milestone M6, Tier `F` — Frontier)
**Mechanism:** Series elasticity, belt and cable compliance (L3, `N15b-18`)
**Owner subsection:** §15.9, §15.14 (Frontier table), §15.4, §0.7, §38.5
**Known answer:** `KA-335` (`docs/derivations/sinew-series-elastic.md`, relative tolerance 1% at the referee step)
**Kill gate:** `KILL-SINEW-SEA` (mode `pilot-before-funding`, decided M6, `reads = ["PILOT-SINEW-01"]` via `AMD-0026`)
**Gated beads:** `["N15b-18"]`
**Frozen status:** Registered before any stepping run or result commit. This file is immutable once hashed into `crates/frob-conformance/registry/pilots.toml`; executed measurements and verdict live separately in `docs/pilots/sinew-series-elastic-results.md`, `receipts/pilots/<blake3>.json`, `[[pilot.result]]`, and `docs/provenance/review_log.toml`.

---

## 1. Ceiling of the Benefit (Restated Before Any Measurement)

- **Statement:** Fidelity where a resonance lies inside the control bandwidth; nil for stiff drives.
- **Value:** `none on speed` (no throughput speedup is claimed; value is solely resonance-frequency fidelity on compliant transmissions whose natural mode falls inside control bandwidth).
- **Precondition:** A measured stiffness card is still required before funding production code; this pilot tests numerical frequency fidelity only and supplies no hardware stiffness measurement.

## 2. Falsifier and Fallback (Fixed Before Running)

- **Falsifier:** The stepped model's resonance frequency differs by more than 1% from the exact analytical two-mass frequency $\omega = \sqrt{k(J_1 + J_2)/(J_1 J_2)}$ at the referee step (`|ω_h / ω - 1| > 0.01`).
- **Fallback (`KILL-SINEW-SEA`, tier `S`):** Rigid transmissions with backlash rows; results flagged `compliance not modelled`.
- **Lead ruling (Round-4 Note #1, DESIGN):** `BD-069` (`frob-actuate::card::ActuatorCard`) admits compliance fields (`series_stiffness_nm_per_rad` / `series_stiffness`) as descriptive metadata from the start, and any L3 result binding a card declaring compliance while the compliant element is not in the build carries the flag `compliance not modelled`.

## 3. Physical System and Stepping Rule Under Test

Two coaxial inertias $J_1$ (reflected rotor inertia $J_1 = N^2 J_r$) and $J_2$ (link inertia) joined by an undamped linear torsion spring of stiffness $k$ with zero external torque:

$$J_1 \ddot{\theta}_1 + k(\theta_1 - \theta_2) = 0, \qquad J_2 \ddot{\theta}_2 + k(\theta_2 - \theta_1) = 0.$$

In relative deflection $\delta = \theta_1 - \theta_2$ and total angular momentum $L = J_1 \dot{\theta}_1 + J_2 \dot{\theta}_2$:

$$\ddot{\delta} = -k\left(\frac{1}{J_1} + \frac{1}{J_2}\right)\delta = -\omega^2 \delta, \qquad \omega = \sqrt{k\frac{J_1 + J_2}{J_1 J_2}}, \qquad \dot{L} = 0.$$

**Stepping rule under test (implicit midpoint / discrete gradient):**

$$\delta^+ = \delta + \frac{h}{2}(\dot{\delta} + \dot{\delta}^+), \qquad \dot{\delta}^+ = \dot{\delta} - \frac{h}{2}\omega^2(\delta + \delta^+).$$

Solving the linear $2 \times 2$ implicit step exactly:

$$\begin{pmatrix} \delta^+ \\ \dot{\delta}^+ \end{pmatrix} = \frac{1}{1 + \alpha^2} \begin{pmatrix} 1 - \alpha^2 & h \\ -h\omega^2 & 1 - \alpha^2 \end{pmatrix} \begin{pmatrix} \delta \\ \dot{\delta} \end{pmatrix}, \qquad \alpha = \frac{\omega h}{2}.$$

This map preserves the quadratic energy $E = \frac{1}{2} J_{\text{eff}}\dot{\delta}^2 + \frac{1}{2} k \delta^2$ ($J_{\text{eff}} = J_1 J_2 / (J_1 + J_2)$) and total angular momentum $L$ to floating-point round-off, and distorts angular frequency according to the closed-form map:

$$\tan\left(\frac{\omega_h h}{2}\right) = \frac{\omega h}{2} \implies \omega_h = \frac{2}{h}\arctan\left(\frac{\omega h}{2}\right).$$

## 4. Registered Cases (Illustrative, None Measured)

All cases use reflected rotor inertia $J_1 = 0.0081\text{ kg}\cdot\text{m}^2$ ($J_r = 10^{-4}\text{ kg}\cdot\text{m}^2$, $N = 9$). Each case is stepped from rest ($\delta(0) = 0.01\text{ rad}$, $\dot{\delta}(0) = 0$, $\theta_1(0) = \frac{J_2}{J_1 + J_2}\delta(0)$, $\theta_2(0) = -\frac{J_1}{J_1 + J_2}\delta(0)$, $L(0) = 0$) for **200 full periods** ($T = 2\pi / \omega$) at both base steps $h = 2\text{ ms}$ (500 Hz default referee step) and $h = 1/480\text{ s}$ (480 Hz sibling humanoid rollout step), and also at $h/2$ and $2h$:

| Case | Description | $k$ (N·m/rad) | $J_1$ (kg·m²) | $J_2$ (kg·m²) | Hand $\omega$ (rad/s) | $\omega h$ ($h = 2\text{ ms}$) | Predicted $\omega_h / \omega$ ($h = 2\text{ ms}$) |
|---|---|---:|---:|---:|---:|---:|---:|
| A | Soft series spring | 100 | 0.0081 | 0.02 | 131.7 | 0.263 | 0.9943 |
| B | Stiffer spring | 400 | 0.0081 | 0.02 | 263.4 | 0.527 | 0.9778 |
| C | Belt stretch | 2,000 | 0.0081 | 0.02 | 589.0 | 1.178 | 0.9037 |
| D | Mid-stiffness spring | 500 | 0.0081 | 0.02 | 294.5 | 0.589 | 0.9725 |
| E | Heavy link | 2,000 | 0.0081 | 0.20 | 506.9 | 1.014 | 0.9255 |

## 5. Measurement Checks, Remedies, and Decision Rule (Fixed Now)

1. **Frequency estimation:** Estimate $\omega_h$ from linear-interpolated zero crossings of $\delta(t)$ over 200 periods; verify agreement with $(2/h)\arctan(\omega h / 2)$ within $10^{-4}$ relative.
2. **Conservation checks:** Relative energy drift $\max_n |E_n - E_0| / E_0 < 10^{-12}$ and absolute/relative total angular momentum drift $|L_n - L_0| < 10^{-12}$ over 200 periods.
3. **Convergence check:** Verify second-order convergence ($|\omega_{h/2}/\omega - 1| / |\omega_h/\omega - 1| \approx 1/4$ within 10% in the asymptotic regime).
4. **Maximum admissible midpoint step:** Determine for each case the largest step $h_{\max}$ satisfying $|\omega_h/\omega - 1| \le 0.01$ ($\omega h \le 0.35$).
5. **Candidate design consequences / remedies inside the referee's design:**
   - **Remedy R1 (sub-stepping):** Sub-step compliant elements by $m = 2$ or $m = 4$ (so $\omega h / m \le 0.35$).
   - **Remedy R2 (stiffness validity bound):** Refuse compliant cards exceeding $\omega h_{\text{sub}} > 0.35$ on a tier.
   - **Remedy R3 (exact linear exponential update):** Advance the linear two-mass spring-inertia pair via its exact symplectic rotation matrix $(\cos(\omega h), \sin(\omega h))$.
6. **Decision rule (fixed before running):**
   - Typical control bandwidth DESIGN reference: up to 50 Hz ($314.16\text{ rad/s}$).
   - If the falsifier holds for no case inside 50 Hz: `N15b-18` may be funded in plain implicit-midpoint form.
   - If the falsifier holds for some case inside 50 Hz (e.g., B or D at 2 ms): `N15b-18` is **not** funded in plain implicit-midpoint form; it must adopt a verified remedy (R3 exact linear exponential update on the referee, or R1 sub-stepping with R2 stiffness validity bound $\omega h_{\text{sub}} \le 0.35$) that brings Cases A–E inside 1%.
   - Verdict is `falsifier-rejected` (survived) if Case A passes plain midpoint and a stated remedy inside the referee's design brings B, C, D, and E inside 1%; `falsifier-holds` (falsified) if no remedy inside the referee's design does.
7. **Negative controls (must both be caught):**
   - `explicit-euler`: replacing implicit midpoint with explicit Euler on $(\delta, \dot{\delta})$ must produce energy growth exceeding the $10^{-12}$ drift check.
   - `unreflected-rotor`: replacing reflected $J_1 = 0.0081\text{ kg}\cdot\text{m}^2$ with unreflected $J_r = 10^{-4}\text{ kg}\cdot\text{m}^2$ produces $\omega \approx 2{,}242\text{ rad/s}$ for Case D (versus $294.5\text{ rad/s}$), violating the 1% resonance check.
8. **Assumptions & scope limits:** Undamped linear torsion spring (light damping shifts resonance by $O(\zeta^2)$ and does not change the 1% verdict); no damping identification, no multi-joint cables, no hardware stiffness measurement.
9. **Convention 15:** A pilot's verdict is data; `scripts/e2e/pilot_sinew_series_elastic.sh` exits 0 once measurement and pilot record are written and logs falsifier values with `e2e_metric ... --observe`.
