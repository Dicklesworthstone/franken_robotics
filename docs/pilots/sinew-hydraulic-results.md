# PILOT-SINEW-02 Results: Single Hydraulic Cylinder Through an Orifice (`N15b-21`)

**Pilot ID:** `PILOT-SINEW-02` (tier `M` — Moonshot, milestone `M6`, work package `N15b-20`, bead `N15b-21`)
**Frozen protocol:** `docs/pilots/sinew-hydraulic.md` (`blake3:bc1459cb726c8142b48134b13a7b245c27266334c54b1a4d564d301fb2086728`, registered in commit `a5d87aa6` prior to execution)
**Pinned tool:** `tools/pilots/sinew_hydraulic.py` (`blake3:1781d0cb49ce307e28c00d4839ff19bb657aea8ed9893684d5a00ba78bbf0fc3`)
**Receipt:** `receipts/pilots/af71c78cacdd4698e8115380dc4ecdcad3ee7a2e7f5a1bcd9546f918f279a6d2.json` (`blake3:af71c78cacdd4698e8115380dc4ecdcad3ee7a2e7f5a1bcd9546f918f279a6d2`)
**Execution date & session:** `2026-12-21`, `AntigravityPrime` (independent of any future `N15b-20` / L4 production implementation session)
**Known answer:** `KA-336` (`docs/derivations/sinew-hydraulic-orifice.md`)

## 1. Restated Benefit Ceiling and Precondition (Before Verdict)

- **Ceiling:** Opens one actuator class (hydraulic actuation, level L4); zero speed benefit and zero benefit to electric designs.
- **Fallback (tier `S`):** Electric levels L1 to L3 only (`kill_gate = "to-register"`, proposed wording: *"not built until a consumer exists"*).
- **Funding gate:** Surviving this pilot is necessary and NOT sufficient to build L4 — funding remains blocked until a consumer exists, a registered kill gate replaces `to-register`, and an M6 Moonshot slot is open.

## 2. Hand Calculations (Exact Closed Form, $b = 0$)

Using $p_L = F/A_p$, $\Delta p = p_s - p_L$, $Q = C_d A_o \sqrt{2 \Delta p / \rho}$, $v = Q / A_p$, $P_{\text{in}} = p_s Q$, $P_{\text{mech}} = F v$, $P_{\text{orifice}} = \Delta p \cdot Q$, and start chamber frequency $\omega_c = \sqrt{\beta A_p^2 / (V_0 m)}$:

| Case | $p_L$ (MPa) | $\Delta p$ (MPa) | $Q$ ($\text{m}^3/\text{s}$) | $v$ (m/s) | $P_{\text{in}}$ (W) | $P_{\text{mech}}$ (W) | $P_{\text{orifice}}$ (W) | $\omega_c$ (rad/s) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Set 1 ($F = 5\text{ kN}$) | 5.000000 | 5.000000 | $1.344969 \times 10^{-4}$ | 0.134497 | 1344.969 | 672.484 | 672.484 | 836.66 |
| Set 2 nominal ($F = 2\text{ kN}$) | 4.000000 | 6.000000 | $7.366698 \times 10^{-5}$ | 0.147334 | 736.670 | 294.668 | 442.002 | 591.61 |
| Set 2 double load ($F = 4\text{ kN}$) | 8.000000 | 2.000000 | $4.253165 \times 10^{-5}$ | 0.085063 | 425.316 | 340.253 | 85.063 | 591.61 |

All hand numbers match the registered values (`1.345e-4 m^3/s`, `0.1345 m/s`, `1345 = 672.5 + 672.5 W`; `4.000 MPa`, `0.1473 m/s`, `736.7 = 294.7 + 442.0 W`; `0.0850 m/s`; `837` and `592 rad/s`) within $10^{-3}$ relative.

## 3. Stepped Port-Hamiltonian Results ($T = 2.0\text{ s}$ from Cold Rest)

### 3.1 Summary Across All Four Registered Runs (Exact Compressible Variable-Volume PHS)

Stepped with the implicit steady-state-preserving discrete gradient $(\bar{h}, -\bar{p})$ of $U(M, V) = \beta[M/\rho_0 - V(1 + \ln(M/(\rho_0 V)))]$:

| Run | $h$ (ms) | Steps | Settled $p$ (MPa) | Settled $v$ (m/s) | Speed rel err | Continuity $|Q - A_p v|/Q$ | Max step res ($t \ge 0.5\text{ s}$) | Accum res / $E_{\text{in}}$ | Verdict |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `set1_h2ms` | 2.0 | 1,000 | 5.000000000 | 0.134496884 | $1.10 \times 10^{-12}$ | $7.55 \times 10^{-12}$ | $2.50 \times 10^{-13}$ | $3.89 \times 10^{-17}$ | PASS |
| `set1_h0p2ms` | 0.2 | 10,000 | 5.000000000 | 0.134496884 | $8.33 \times 10^{-12}$ | $7.73 \times 10^{-12}$ | $3.22 \times 10^{-12}$ | $1.23 \times 10^{-16}$ | PASS |
| `set2_h0p1ms` | 0.1 | 20,000 | 4.000000000 | 0.147333954 | $1.79 \times 10^{-11}$ | $1.78 \times 10^{-11}$ | $5.34 \times 10^{-12}$ | $1.04 \times 10^{-16}$ | PASS |
| `set2_double_load_h0p1ms` | 0.1 | 20,000 | 8.000000000 | 0.085063298 | $5.86 \times 10^{-12}$ | $5.64 \times 10^{-12}$ | $1.36 \times 10^{-11}$ | $9.65 \times 10^{-17}$ | PASS |

Total integrated energy accounts over $2.0\text{ s}$:
- `set1_h2ms`: $E_{\text{in}} = 2688.989900\text{ J}$, $E_{\text{mech}} = 1342.709563\text{ J}$, $E_{\text{orifice}} = 1342.804970\text{ J}$, $\Delta E_{\text{stored}} = 3.475368\text{ J}$, $\sum r_k = 1.05 \times 10^{-13}\text{ J}$.
- `set2_h0p1ms`: $E_{\text{in}} = 1471.694781\text{ J}$, $E_{\text{mech}} = 588.526681\text{ J}$, $E_{\text{orifice}} = 881.823486\text{ J}$, $\Delta E_{\text{stored}} = 1.344613\text{ J}$, $\sum r_k = 1.53 \times 10^{-13}\text{ J}$.

### 3.2 First 20 Steps Balance Table (`set1_h2ms`, $h = 2\text{ ms}$, Cold Start $p(0) = 0, v(0) = 0$)

| Step | $t$ (s) | $p$ (MPa) | $v$ (m/s) | $E_{\text{in}}$ (J) | $E_{\text{mech}}$ (J) | $E_{\text{orifice}}$ (J) | $\Delta E_{\text{stored}}$ (J) | Rel residual |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 0.0020 | 6.679554 | -0.166288 | 3.100592 | -0.831439 | 2.062187 | 1.869844 | $2.89 \times 10^{-14}$ |
| 2 | 0.0040 | 9.421650 | 0.138728 | 1.683177 | -0.137801 | 0.327138 | 1.493841 | $8.98 \times 10^{-14}$ |
| 3 | 0.0060 | 5.132362 | 0.366319 | 1.988128 | 2.525231 | 0.539851 | -1.076954 | $2.03 \times 10^{-14}$ |
| 4 | 0.0080 | 1.558544 | 0.200788 | 3.099501 | 2.835533 | 2.059995 | -1.796026 | $3.57 \times 10^{-14}$ |
| 5 | 0.0100 | 3.757709 | -0.033428 | 3.254100 | 0.836799 | 2.386803 | 0.030499 | $3.04 \times 10^{-15}$ |
| 6 | 0.0120 | 7.393484 | 0.024053 | 2.531307 | -0.046878 | 1.117623 | 1.460562 | $7.89 \times 10^{-15}$ |
| 7 | 0.0140 | 6.729085 | 0.230178 | 2.065263 | 1.271156 | 0.605390 | 0.188718 | $7.53 \times 10^{-15}$ |
| 8 | 0.0160 | 3.707866 | 0.251972 | 2.630855 | 2.410751 | 1.255534 | -1.035430 | $3.51 \times 10^{-14}$ |
| 9 | 0.0180 | 3.166055 | 0.095666 | 3.078403 | 1.738188 | 2.017885 | -0.677670 | $1.66 \times 10^{-14}$ |
| 10 | 0.0200 | 5.436721 | 0.025774 | 2.870253 | 0.607200 | 1.633089 | 0.629964 | $3.09 \times 10^{-16}$ |
| 11 | 0.0220 | 6.611923 | 0.128198 | 2.400376 | 0.769860 | 0.952250 | 0.678266 | $4.67 \times 10^{-15}$ |
| 12 | 0.0240 | 5.199042 | 0.218734 | 2.435776 | 1.734662 | 0.995215 | -0.294102 | $2.60 \times 10^{-15}$ |
| 13 | 0.0260 | 3.782326 | 0.167791 | 2.822583 | 1.932626 | 1.552539 | -0.662582 | $8.47 \times 10^{-15}$ |
| 14 | 0.0280 | 4.415945 | 0.077702 | 2.920358 | 1.227464 | 1.720737 | -0.027843 | $1.03 \times 10^{-14}$ |
| 15 | 0.0300 | 5.782564 | 0.087616 | 2.663284 | 0.826592 | 1.302816 | 0.533876 | $2.18 \times 10^{-14}$ |
| 16 | 0.0320 | 5.736115 | 0.163550 | 2.478623 | 1.255834 | 1.048938 | 0.173851 | $8.19 \times 10^{-15}$ |
| 17 | 0.0340 | 4.635534 | 0.182126 | 2.639825 | 1.728380 | 1.268495 | -0.357050 | $1.73 \times 10^{-14}$ |
| 18 | 0.0360 | 4.277538 | 0.127778 | 2.831262 | 1.549521 | 1.567000 | -0.285259 | $3.74 \times 10^{-15}$ |
| 19 | 0.0380 | 5.037434 | 0.093524 | 2.779867 | 1.106511 | 1.482673 | 0.190684 | $1.44 \times 10^{-15}$ |
| 20 | 0.0400 | 5.594658 | 0.125126 | 2.604126 | 1.093250 | 1.217443 | 0.293433 | $1.17 \times 10^{-14}$ |

### 3.3 Fixed-Compliance Reference and Moving-Boundary Enthalpy Finding (Handoff Note for `N15b-20`)

1. **Fixed-compliance acoustic capacitor ($C_0 = V_0/\beta$, implicit midpoint):** closes $p_s Q = F v + (p_s - p)Q + \Delta(\tfrac{1}{2} m v^2 + \tfrac{V_0 p^2}{2\beta})$ to $1.09 \times 10^{-14}$ (Set 1, $1344.969 = 672.484 + 672.484\text{ W}$) and $3.94 \times 10^{-14}$ (Set 2, $736.670 = 294.668 + 442.002\text{ W}$).
2. **Design finding for variable-$V(x)$ chambers:** When chamber volume $V(x) = A_p(x + x_0)$ grows during stroke, stored fluid compression energy increases at steady rate $\dot{V} p^2/(2\beta) \approx +1.20\text{ W}$ in Set 1. Pairing variable $V(x)$ with fixed-density port power $p_s Q$ without the advected hydraulic enthalpy flux $h(p) = (\beta/\rho_0)(1 - e^{-p/\beta})$ leaves a steady-state energy leak of $-8.93 \times 10^{-4}$ ($-2.40\text{ J}$ over 2 s), failing the $10^{-9}$ criterion by five orders of magnitude. Using the exact compressible Helmholtz energy $U(M, V)$ with enthalpy ports closes the account to $\le 1.36 \times 10^{-11}$ per step and $\le 1.23 \times 10^{-16}$ accumulated.
3. **Stiff pressure dynamics:** Because $\omega_c \approx 837\text{ rad/s}$ ($\omega_c h = 1.67$ at $h = 2\text{ ms}$), an implicit discrete-gradient solve on the pressure/mass state is mandatory; no sub-stepping is needed for energy closure, and scalar 1D elimination in $s = p/\beta$ converges to $10^{-15}$ in 3–5 Newton iterations.

## 4. Negative Controls (All 4 Caught)

| Control | Defect planted | Observed failure | Status |
|---|---|---|---|
| `explicit-pressure` | Explicit Euler pressure update at $h = 2\text{ ms}$ | Diverges at step 10 (`max_rel_residual = 1.55e+5`) | CAUGHT |
| `reverse-sign` | Wrong dissipation sign in reverse flow ($p_{\text{init}} = 15\text{ MPa} > 10\text{ MPa}$) | Negative orifice heat `-0.1247 J`, accum res `2.88e-2` | CAUGHT |
| `supply-pressure-loss` | Orifice dissipation booked at $p_s$ instead of $p_s - p$ | Energy balance opens by `-672.50 J` (`accum_rel = 0.5004`) | CAUGHT |
| `laminar-orifice` | Linear laminar orifice law at MPa pressures | Settled speed `3.0074 m/s` vs `0.1345 m/s` (`2136%` err) | CAUGHT |

## 5. Verdict and Consequence for `N15b-20` and `KA-336`

- **Verdict:** **`falsifier-rejected`** (max per-step residual $1.36 \times 10^{-11} \ll 10^{-9}$; max accumulated residual $1.23 \times 10^{-16} \ll 10^{-6}$; max speed error $1.79 \times 10^{-11} \ll 0.005$; all 4 controls caught).
- **Consequence for `KA-336`:** Tolerance updated from `to-set` to `rel 0.005` (with `1e-9` settled per-step and `1e-6` accumulated port-balance residual tolerances documented in `docs/derivations/sinew-hydraulic-orifice.md`), linked to `PILOT-SINEW-02`.
- **Consequence for `N15b-20`:** Port-Hamiltonian accounting carries over to a nonlinear hydraulic orifice when implemented with compressible enthalpy ports $h(p)$ and an implicit discrete-gradient pressure solve. Level L4 remains unbuilt until a consumer exists, a registered kill gate replaces `to-register`, and an M6 Moonshot slot opens.
