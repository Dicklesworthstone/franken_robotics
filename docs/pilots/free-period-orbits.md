# Pilot Protocol: Orbits of Autonomous Loops by Section Form and Bordered Form (`PILOT-FREEPERIOD-01`)

- **Pilot ID:** `PILOT-FREEPERIOD-01`
- **Mechanism:** orbits with a free period (`frob-gait`, §22.23, C-16)
- **Tier:** `F` (Frontier)
- **Owner:** §22.23
- **Pilot bead:** `N22c-35`
- **Gated beads:** `N22c-36`, `N22c-37`, `N22c-39`, `BD-319`
- **Work package:** `WP-64`
- **Milestone:** `M3`
- **Kill gate:** `KILL-FREEPERIOD`
- **Freeze date:** `2026-12-09`
- **Registration ledger sequence:** `0001`
- **Plan provenance:** §22.23, §22.9, §0.7, §38.5, C-16, KA-560, GATE-GAIT-04, OPEN-GAIT-1

---

## 1. Frozen Machine-Readable Protocol Parameters

`tools/pilots/free_period/free_period_pilot.py` (invoked via `scripts/e2e/pilot_free_period.sh`) hashes this file with BLAKE3 before measuring and binds its digest into the emitted deterministic JSON receipt.

```toml
schema = "frob.free-period.pilot-protocol/1"
pilot_id = "PILOT-FREEPERIOD-01"
bead = "N22c-35"
kill_gate = "KILL-FREEPERIOD"
gravity_m_s2 = "9.81"
form_disagreement_max = "1e-6"
closed_form_error_max = "1e-9"
singular_det_max = "1e-12"

[planar_loop]
mus = ["0.1", "0.5", "1.0", "2.0"]
section = "y = 0, x > 0"
exact_period = "2*pi"

[rimless_wheel]
spokes = 8
alpha_rad = "pi/8"
leg_length_m = "1.0"
slope_rad = "0.08"
gravity_m_s2 = "9.81"
exact_multiplier = "0.5"

[compass_gait]
hip_mass_kg = "10.0"
leg_mass_kg = "5.0"
leg_length_m = "1.0"
com_from_foot_a_m = "0.5"
com_from_hip_b_m = "0.5"
slope_deg = "3.0"
gravity_m_s2 = "9.81"
extended_precision_digits = 45
event_bisection_tol_s = "1e-25"
central_diff_step = "1e-12"
```

---

## 2. Stated Benefit Ceiling (Frozen Before Any Measurement)

`ceiling.value = "none on speed"`. Neither the section form nor the bordered form accelerates clock-forced orbit solves. The benefit is solely qualitative and metric: periodic-orbit stability analysis (`gait.orbit`) applies to autonomous / event-driven walking controllers without a singular `I - M` matrix, and the free stride period $T^*$ becomes a differentiable metric with respect to design parameters.

---

## 3. Systems, Formulations, and Reference Truth

1. **System 1 — Planar loop (smooth autonomous limit cycle).**
   In polar coordinates $\dot{r} = r(\mu - r)$, $\dot{\varphi} = 1$, integrated in Cartesian coordinates:
   $$\dot{x} = x(\mu - r) - y, \qquad \dot{y} = y(\mu - r) + x, \qquad r = \sqrt{x^2 + y^2}.$$
   Evaluated for $\mu \in \{0.1, 0.5, 1.0, 2.0\}$. Closed forms: $r^* = \mu$, $T^* = 2\pi$, time-$2\pi$ monodromy multipliers $\{1, e^{-2\pi\mu}\}$ ($\det(I - M) = 0$), section multiplier $e^{-2\pi\mu}$ on $\Sigma = \{y = 0, x > 0\}$, and parameter sensitivities $dr^*/d\mu = 1$, $dT^*/d\mu = 0$.

2. **System 2 — Rimless wheel (`KA-560`, 1-DOF hybrid passive walker).**
   Spoke half-angle $\alpha = \pi/8$ (eight spokes), leg length $l = 1.0\text{ m}$, slope $\gamma = 0.08\text{ rad}$, $g = 9.81\text{ m/s}^2$. Between impacts $\ddot{\theta} = (g/l)\sin\theta$ from $\theta^+ = \gamma - \alpha$ to guard $g(\theta, \dot{\theta}) = \theta - (\gamma + \alpha) = 0$; impact reset $R(\theta^-, \dot{\theta}^-) = (\gamma - \alpha, \cos(2\alpha)\dot{\theta}^-)$. Closed forms: $c = \cos(2\alpha)$, $b = (4g/l)\sin\alpha\sin\gamma$, fixed point $\omega^{*2} = c^2 b / (1 - c^2) \approx 1.2000\text{ rad}^2/\text{s}^2$, monodromy multipliers $\{1, \cos^2(2\alpha) = 0.5\}$.

3. **System 3 — Compass gait (2-DOF hybrid passive dynamic walker, Goswami–Thuilot–Espiau benchmark).**
   Two point-mass rigid legs ($m = 5\text{ kg}$ at mid-leg $a = b = 0.5\text{ m}$, $l = a + b = 1.0\text{ m}$) joined at a frictionless hip ($m_H = 10\text{ kg}$) walking downhill on a flat slope of $\gamma = 3^\circ$ under $g = 9.81\text{ m/s}^2$, with state $(\theta_{\text{ns}}, \theta_{\text{s}}, \dot{\theta}_{\text{ns}}, \dot{\theta}_{\text{s}})$, foot-strike guard $g(q) = \theta_{\text{ns}} + \theta_{\text{s}} + 2\gamma = 0$ (crossing with $\dot{g} < 0$ after mid-stance clearance $\theta_{\text{s}} < -\gamma$), and plastic inelastic heel-strike angular-momentum reset with leg swap. Reference truth: independent extended-precision integration (45 decimal digits using Python's `decimal` module, Gragg–Bulirsch–Stoer extrapolation, heel-strike event bisected to $\le 10^{-25}\text{ s}$) computing the fixed point and central-difference return-map Jacobian in extended precision.

4. **Two formulations under test:**
   - **Section form:** Newton solve of $P_\Sigma(x) = x$ on $\Sigma$; full cycle monodromy $M = \Phi_{\text{post}} \Xi \Phi_{\text{pre}}$ with saltation matrix
     $$\Xi = DR + \frac{(f^+ - DR\,f^-)\,Dg}{Dg\,f^-},$$
     and projected return-map Jacobian $DP_\Sigma = \left(I - \frac{f^+ \nabla g^\top}{\nabla g^\top f^+}\right) M$ restricted to $T_x \Sigma$.
   - **Bordered form:** Newton solve on unknowns $(x, T)$ with transverse phase condition $s(x) = \langle x - x_{\text{ref}}, f(x_{\text{ref}})\rangle = 0$ and bordered matrix
     $$B = \begin{bmatrix} M - I & f(x_T) \\ \nabla s(x)^\top & 0 \end{bmatrix}, \qquad B \begin{bmatrix} \delta x \\ \delta T \end{bmatrix} = -\begin{bmatrix} \phi_T(x) - x \\ s(x) \end{bmatrix}.$$
     For hybrid systems, $x$ sits at an interior mid-stance transverse phase so $\phi_T$ crosses the guard once with reset $R$ cleanly inside $(0, T)$. Nontrivial multipliers are the eigenvalues of $M$ excluding the trivial eigenvalue $+1$ identified by alignment with the flow eigenvector $f(x^*)$.

5. **Mandatory negative controls:**
   - **Clock-forced stroboscopic control:** fixed period $T = 2\pi$ on the planar loop gives $\det(I - M) = 0$ (to $\le 10^{-12}$), demonstrating the singular matrix / spurious fold that autonomous analysis eliminates.
   - **No-saltation mutant control (`omit-saltation`):** replacing $\Xi$ with the bare reset Jacobian $DR$ on the hybrid systems (rimless wheel and compass gait) must disagree with the bordered form by strictly more than $10^{-6}$.

---

## 4. Falsifier & Fallback (Frozen Before Any Measurement)

- **Falsifier:** the section form and bordered form disagree on any nontrivial Floquet multiplier of any of the three systems by more than $10^{-6}$ (or disagree with the closed-form / extended-precision references beyond their tolerances: $10^{-9}$ for Systems 1–2, $10^{-6}$ for System 3).
- **Verdict vocabulary (`frob.gauntlet.pilot/1`):** `falsifier-rejected` if all agreements hold and both negative controls behave as stated; `falsifier-holds` if any nontrivial multiplier disagrees beyond threshold; `inconclusive` if a negative control fails to fire.
- **Fallback (`KILL-FREEPERIOD`, tier `S`):** autonomous loops are analysed on an event section only; a loop with no repeatable transverse event is reported `unsupported` and routed to finite-disturbance recovery tests (evidence class `Tested`).
