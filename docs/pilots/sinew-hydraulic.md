# PILOT-SINEW-02: Single Hydraulic Cylinder Through an Orifice (Frozen Protocol)

**Pilot ID:** `PILOT-SINEW-02`
**Bead:** `N15b-21` (epic / work package `N15b-20`, milestone `M6`, tier `M` — Moonshot)
**Known answer:** `KA-336` (`docs/derivations/sinew-hydraulic-orifice.md`; tolerance to be set by this pilot: `0.5%` relative steady speed, `10^-9` per-step residual after start-up transient, `10^-6` accumulated residual over throughput)
**Kill gate:** `to-register` (proposed wording: *"not built until a consumer exists"*; fallback: electric levels L1 to L3 only)
**Frozen date:** `2026-12-21` (`ledger_seq = "0001"`)

> **Immutability notice (N38a-09 Rule 6):** This protocol document is frozen before any stepped run is recorded. Its BLAKE3 digest is pinned in `crates/frob-conformance/registry/pilots.toml`. Measured outputs, per-step tables, receipts, and conclusions are recorded strictly in `docs/pilots/sinew-hydraulic-results.md`, `receipts/pilots/<hash>.json`, `crates/frob-conformance/registry/pilots.toml`, and `docs/provenance/review_log.toml`.

## 1. Pre-Measurement Benefit Ceiling and Fallback

- **Benefit ceiling (restated before any measurement):** Opens one actuator class (hydraulic actuation, actuator level L4); zero speed benefit and zero benefit to electric designs.
- **Fallback (lower tier `S`):** Electric actuator levels L1 to L3 only; L4 stays unimplemented.
- **Funding precondition:** Even if this pilot survives, L4 is not built until a consumer exists, an explicit kill gate replaces `to-register`, and an M6 Moonshot slot is open.

## 2. Circuit and Closed-Form Known Answer (DESIGN, Registered Before Running)

A constant-pressure supply $p_s$ feeds the cap side of a single-acting hydraulic cylinder of piston area $A_p$ through a sharp-edged turbulent orifice of area $A_o$ and discharge coefficient $C_d$ (fluid density $\rho$, bulk modulus $\beta$); the rod side is at tank gauge pressure ($0$). The piston of moving mass $m$ pushes a constant opposing load force $F$ with viscous friction $b$ ($b = 0$ for the registered comparisons).

At steady speed ($dp/dt = 0$, $dv/dt = 0$, $F < p_s A_p$):
- Load pressure: $p_L = (F + b v) / A_p$ ($p_L = F / A_p$ when $b = 0$).
- Pressure drop across the orifice: $\Delta p = p_s - p_L > 0$.
- Turbulent orifice flow: $Q = C_d A_o \sqrt{2 (p_s - p_L) / \rho}$.
- Continuity and steady speed:
  $$v = \frac{Q}{A_p} = \frac{C_d A_o}{A_p} \sqrt{\frac{2 (p_s - F / A_p)}{\rho}}.$$
- Steady three-term power split ($b = 0$):
  $$P_{\text{in}} = p_s Q = F v + (p_s - p_L) Q = P_{\text{mech}} + P_{\text{orifice}}.$$

## 3. Registered Parameter Sets (All Illustrative, None Measured Before Registration)

| Quantity | Set 1 (primary) | Set 2 (nominal) | Set 2 (double load) |
|---|---:|---:|---:|
| Supply pressure $p_s$ (MPa) | 10.0 | 10.0 | 10.0 |
| Opposing load force $F$ (N) | 5,000 | 2,000 | 4,000 |
| Piston area $A_p$ ($\text{m}^2$) | $1.0 \times 10^{-3}$ | $5.0 \times 10^{-4}$ | $5.0 \times 10^{-4}$ |
| Orifice discharge coeff. $C_d$ | 0.62 | 0.62 | 0.62 |
| Orifice area $A_o$ ($\text{m}^2$) | $2.0 \times 10^{-6}$ | $1.0 \times 10^{-6}$ | $1.0 \times 10^{-6}$ |
| Fluid density $\rho$ ($\text{kg/m}^3$) | 850 | 850 | 850 |
| Bulk modulus $\beta$ (GPa) | 1.4 | 1.4 | 1.4 |
| Moving mass $m$ (kg) | 20 | 20 | 20 |
| Dead length $x_0$ (m) / dead volume $V_0$ ($\text{m}^3$) | $0.1$ / $1.0 \times 10^{-4}$ | $0.1$ / $5.0 \times 10^{-5}$ | $0.1$ / $5.0 \times 10^{-5}$ |
| Viscous friction $b$ ($\text{N}\cdot\text{s/m}$) | 0 | 0 | 0 |
| Predicted steady $p_L$ (MPa) | 5.000 | 4.000 | 8.000 |
| Predicted steady $Q$ ($\text{m}^3/\text{s}$) | $1.345 \times 10^{-4}$ | $7.367 \times 10^{-5}$ | $4.254 \times 10^{-5}$ |
| Predicted steady $v$ (m/s) | 0.1345 | 0.1473 | 0.0850 |
| Predicted $P_{\text{in}} = P_{\text{mech}} + P_{\text{orifice}}$ (W) | $1345 = 672.5 + 672.5$ | $736.7 = 294.7 + 442.0$ | $425.4 = 340.3 + 85.1$ |
| Start chamber frequency $\omega_c = \sqrt{\beta A_p^2 / (V_0 m)}$ (rad/s) | $\approx 837$ | $\approx 592$ | $\approx 592$ |

## 4. Port-Hamiltonian Stepped Model and Discrete Energy Balance

States: piston position $x$, piston momentum $p_m = m v$, chamber volume $V(x) = A_p (x + x_0)$, and chamber fluid mass $M$ (equivalently compressed volume excess $q_f = M/\rho_0 - V(x)$).

1. **Variable-volume compressible port-Hamiltonian formulation (primary):**
   For a liquid of constant bulk modulus $\beta = \rho\,dp/d\rho$ ($\rho(p) = \rho_0 e^{p/\beta}$, $p = \beta \ln(M/(\rho_0 V))$), the chamber's exact stored elastic energy is
   $$U(M, V) = \beta \left[\frac{M}{\rho_0} - V\left(1 + \ln\frac{M}{\rho_0 V}\right)\right] = \frac{V p^2}{2\beta}\left(1 + O\!\left(\frac{p}{\beta}\right)\right),$$
   whose exact canonical efforts are $-\partial U/\partial V = p$ (piston transformer of modulus $A_p$) and $\partial U/\partial M = h(p) = (\beta/\rho_0)(1 - e^{-p/\beta})$ (specific hydraulic enthalpy).
   Stepping $(M, x, v)$ over step $h_{\text{step}}$ with the exact steady-state-preserving discrete gradient $(\bar{h}, -\bar{p})$ of $U(M, V)$ ($\bar{p} = \beta[s_m + 1 - z/\tanh(z)]$, $p_{\text{eff}} = \beta[s_m + \ln(\sinh(z)/z)]$, $\bar{h} = h(p_{\text{eff}})$ where $s_m = (s_0 + s_1)/2$, $z = (s_1 - s_0)/2$, $s = \ln(M/(\rho_0 V))$) and midpoint velocity $v_{1/2} = (v_n + v_{n+1})/2$ yields:
   - Hydraulic energy in: $E_{\text{in}} = h(p_s)\,\Delta M$.
   - Mechanical work out: $E_{\text{mech}} = F\,\Delta x + b\,v_{1/2}^2\,h_{\text{step}}$.
   - Orifice dissipation: $E_{\text{orifice}} = (h(p_s) - \bar{h})\,\Delta M \ge 0$ (monotone resistive relation for forward and reverse flow).
   - Stored energy change: $\Delta E = \Delta(\tfrac{1}{2} m v^2 + U(M, V))$.
   - Per-step residual: $r_k = E_{\text{in},k} - E_{\text{mech},k} - E_{\text{orifice},k} - \Delta E_k$.
2. **Fixed-compliance reference ($C_0 = V_0/\beta$) and naive variable-$V$ diagnostic:**
   The pilot also evaluates the fixed-compliance acoustic capacitor ($U_0(p) = V_0 p^2/(2\beta)$, $P_{\text{in}} = p_s Q$, $P_{\text{orifice}} = (p_s - p)Q$) and diagnoses the moving-boundary error ($-\dot{V} p^2/(2\beta) \approx -1.20\text{ W}$ in Set 1) that arises if variable $V(x)$ is paired with $p_s Q$ without the advected elastic-energy enthalpy flux.
3. **Run matrix (from rest: $x(0) = 0, v(0) = 0, p(0) = p_L$ or $0$ — registered start from rest at $x = 0, v = 0, p = p_L$ with step-load transient and cold start $p = 0$):**
   Run duration $T = 2.0\text{ s}$ (start-up transient window $t \in [0, 0.5\text{ s}]$, settled window $t \in [0.5\text{ s}, 2.0\text{ s}]$):
   - `set1_h2ms`: Set 1 at $h = 2\text{ ms}$ (1,000 steps) from cold rest ($x = 0, v = 0, p = 0$).
   - `set1_h0p2ms`: Set 1 at $h = 0.2\text{ ms}$ (10,000 steps) from cold rest.
   - `set2_h0p1ms`: Set 2 nominal ($F = 2,000\text{ N}$) at $h = 0.1\text{ ms}$ (20,000 steps) from cold rest.
   - `set2_double_load_h0p1ms`: Set 2 double load ($F = 4,000\text{ N}$) at $h = 0.1\text{ ms}$ (20,000 steps) from cold rest.

## 5. Falsifier, Decision Rule, and Negative Controls

- **Falsifier:** Relative per-step energy residual $|r_k| / E_{\text{in},k} > 10^{-9}$ after the start-up transient ($t \ge 0.5\text{ s}$), OR accumulated residual $|\sum_k r_k| / \sum_k E_{\text{in},k} > 10^{-6}$ over the full 2 s run (including the transient), at either step size ($h = 2\text{ ms}$ or $h = 0.2\text{ ms}$ on Set 1, or $h = 0.1\text{ ms}$ on Set 2).
- **Known-answer speed check (setting KA-336):** Settled speed $v(T)$ within $0.5\%$ relative of closed form on all runs, and Set 2 steady $p = 4.000\text{ MPa}$ and $Q = A_p v$ to $10^{-9}$.
- **Decision rule:**
  - *Falsifier rejected:* L4 may be funded only once a consumer exists, a kill gate replaces `to-register`, and an M6 Moonshot slot is open; `KA-336` receives its expression and `rel 0.005` tolerance in `known_answers.toml`.
  - *Falsifier holds:* L4 is not funded, the offending term is recorded, and the fallback (electric levels L1–L3 only) stands.
- **Four negative controls (each must be caught):**
  1. `explicit-pressure`: Explicit Euler update of the stiff pressure state at $h = 2\text{ ms}$ diverges and fails the energy balance.
  2. `reverse-sign`: Orifice law with wrong dissipation sign under reverse flow ($p > p_s$) produces negative orifice heat and is rejected.
  3. `supply-pressure-loss`: Orifice loss mistakenly booked at supply pressure ($p_s Q$ instead of $\Delta p \cdot Q$) opens the energy balance by the full mechanical load power and is rejected.
  4. `laminar-orifice`: Linear laminar orifice law substituted at operating pressures misses the closed-form steady speed by well over $0.5\%$ and is rejected.

## 6. Known Gaps Noted for Epic N15b-20

- Near $\Delta p = 0$ the square-root turbulent orifice law has infinite slope; real valves transition to laminar flow near zero drop.
- Friction ($b > 0$), internal leakage, spool valve dynamics, cavitation, fluid heating, and unequal-area double-acting cylinders are outside this paper-scale pilot.
