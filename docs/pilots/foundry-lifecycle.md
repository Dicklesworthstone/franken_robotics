# PILOT-FOUNDRY-04 — Lifecycle Compression: Forced Oscillator with Slow Wear (`N31b-11`)

- **Pilot ID:** `PILOT-FOUNDRY-04`
- **Bead:** `N31b-11` (`BD-423`, Milestone `M6`, Tier `[M]` Moonshot)
- **Mechanism & tier:** Lifecycle compression (`frob-lifecycle`, §31.14, §31.18, §31.19 row 5, Moonshot `[M]`)
- **Integrated gate:** `GATE-FOUNDRY-12`
- **Kill gate:** `KILL-LIFECYCLE`
- **Fallback (named before run, tier `[S]`):** Aged model variants at hand-specified wear states, no time axis (no compression claim; `frob-lifecycle` is not created if falsifier holds)
- **Ceiling (computed before run):** A ratio of simulated steps only (`50x` target in this pilot; illustrative `~800x` at 1,000 hours in §31.14); **nothing on wall time, nothing on field time, and nothing on whether empirical wear laws are right**. A positive pilot on a smooth forced oscillator funds the next step only and does not predict `GATE-FOUNDRY-12` on non-smooth robot contact dynamics.
- **Status at freeze:** Registered before the 100-hour reference is integrated (`ledger_seq = "0001"`, frozen `2026-12-13`). Any post-registration edit to this file voids the pilot and must be refused by the runner (`protocol-edited-after-registration`).
- **Tool:** Standalone double-precision (`f64`), zero-workspace-crate CPU program `tools/pilots/foundry_lifecycle` (`site = "host"`).

---

## 1. System Equations and Frozen Constants (`DESIGN`, Frozen at Registration)

Fast–slow coupled forced damped oscillator with slow wear state `z(t)` and frequency-softening wear feedback:

```text
x'' + 2 * zeta * omega_0(z) * x' + omega_0(z)^2 * x = F * cos(Omega * t)
z'  = eps * a * x^2
omega_0(z)^2 = omega_00^2 * (1 - kappa * z)
```

| Quantity | Symbol | Value | Role |
|---|---|---|---|
| Forcing frequency & angular speed | `f_drive`, `Omega` | `2.0 Hz`, `4 * pi rad/s` (`T = 0.5 s`) | 2 Hz gait-like cycle |
| Fast-system integration rate & step | `f_step`, `dt` | `500.0 Hz`, `0.002 s` (`250` steps/cycle) | Reference & micro-window step |
| Reference duration & step count | `T_ref`, `N_ref` | `100.0 h = 360,000.0 s`, `1.8e8` steps | Exact 100-hour direct integration |
| Timescale separation parameter | `eps` | `1.0e-4` | Slow wear rate scaling |
| Undamped initial natural frequency | `f_00`, `omega_00` | `5.0 Hz`, `10 * pi rad/s` | Initial fast frequency (`> f_drive`) |
| Damping ratio | `zeta` | `0.15` | Moderate damping (settling in `~10` cycles) |
| Forcing amplitude | `F` | `500.0 rad^2/s^2` | Order-1 steady displacement amplitude |
| Wear-rate scale | `a` | `0.10` | Order-1 slow state growth over `100 h` |
| Initial condition | `(x_0, v_0, z_0)` | `(0.0, 0.0, 0.0)` | Deterministic start from rest |
| Nominal wear-feedback coupling | `kappa` | `0.40` | Resonance at `z* = 2.10` (never crossed; `~4.8x` rate growth over `100 h`) |
| Planted-collapse feedback coupling | `kappa_collapse` | `1.00` | Resonance `omega_0(z*) = Omega` at `z* = 0.8400` (crossed mid-run) |

---

## 2. Reference Integrator

Direct integration of the coupled 3-state ODE `(x, v, z)` in IEEE-754 double precision (`f64`) by fixed-step classical 4th-order Runge-Kutta (RK4) at `dt = 0.002 s` for `N_ref = 180,000,000` steps (`100.0 h`), recording `z_ref(h)` at every integer simulated hour `h = 1, 2, ..., 100`.

---

## 3. Compressed Two-Timescale Averaging Algorithm

### 3.1 Micro Evaluation `<g>(z)` at Fixed `z`
At fixed slow state `z` (refusing if `1 - kappa * z <= 0`):
1. Starting from `(x, v) = (0, 0)` at `t = 0`, integrate the fast subsystem `(x, v)` at `dt = 0.002 s` (RK4) cycle by cycle (`250` steps/cycle) until the period-to-period residual `max(|x(t + T) - x(t)|, |v(t + T) - v(t)| / Omega) < tol_settle = 1.0e-8` (maximum `max_settle_cycles = 40`; failing to settle triggers return to full resolution).
2. Average the **rate** `g(x) = a * x^2` (never the input `x`) over `N_avg = 20` full forcing cycles (`5,000` fast steps, trapezoidal rule over the periodic window, checking the window-end periodicity residual `< tol_settle`).
3. **Strict step accounting:** Every fast step executed during settling AND averaging across BOTH accepted AND rejected macro steps is added to `steps_compressed`.

### 3.2 Adaptive Macro Step with Step Doubling
Macro state advances by the explicit rule `z <- z + H * eps * <g>(z)` using step doubling (`H` vs two half-steps of `H/2`):
1. Given current `(t, z)` and trial macro step `H`:
   - Evaluate `g_0 = <g>(z)` -> coarse step `z_big = z + H * eps * g_0`, midpoint `z_mid = z + (H/2) * eps * g_0`.
   - Evaluate `g_mid = <g>(z_mid)` -> fine two-half-step result `z_two = z_mid + (H/2) * eps * g_mid`.
   - Evaluate `g_end = <g>(z_two)` (three micro evaluations per accepted macro step; checks rate growth across the step).
2. Step-doubling error estimate (local order `O(H^2)`): `err_est = |z_two - z_big|`.
3. Rate-change guard: `rel_rate_change = max(|g_mid - g_0|, |g_end - g_mid|) / max(|g_0|, 1.0e-12)`.
4. Acceptance rule:
   - Accept step (`z <- z_two`, `t <- t + H`, hourly marks interpolated piecewise-linearly over `[t, t + H/2]` and `[t + H/2, t + H]`) if `err_est <= tol_macro * max(1.0, |z_two|)` AND `rel_rate_change <= rate_change_limit`.
   - Otherwise reject and halve `H <- 0.5 * H` (keeping all fast steps spent in `steps_compressed`).
   - Adjust next step size after acceptance via standard order-2 controller `H_next = clamp(H * 0.9 * sqrt(tol_macro * max(1.0, |z_two|) / max(err_est, 1e-15)), H_min, H_max)`.
5. **Return-to-full-resolution trigger (generic, no hardcoded `z*`):** If a rejected macro step would require `H < H_min` (with `H_min = 60.0 s`), if `1 - kappa * z_trial <= 0.0` (stiffness loss), or if micro settling fails to reach `tol_settle` within `max_settle_cycles`, the solver leaves macro stepping and returns to direct 500 Hz RK4 integration, recording `returned_to_full_resolution_at_z`.

### 3.3 Frozen Compressed-Run Parameters (50-Fold Target)
- `tol_macro = 2.0e-4`
- `rate_change_limit = 0.20`
- `H_init = 2000.0 s`, `H_min = 60.0 s`, `H_max = 4000.0 s`
- Target step budget: `steps_compressed <= N_ref / 50 = 3,600,000` (compression `>= 50.0` in simulated steps).

---

## 4. Measures and Falsifier (`TARGET`)

- **Compression:** `C = N_ref / steps_compressed` (ratio of simulated fast steps, NOT wall time).
- **Error:** `z_error_max = max_{h=1..100} |z_comp(h) - z_ref(h)| / max(|z_ref(h)|, 1.0e-12)`.
- **Falsifier:** Holds if `C < 50.0` OR `z_error_max > 0.05` (`5%`), OR if any of the four mandatory controls fails to behave as stated.

---

## 5. Known Answers and Four Mandatory Controls

### Known Answers
1. **Averaged growth (`KA-750`, no feedback `kappa = 0`, `x = sin(Omega * t)`):** Exact `z(T) = eps * a * (T/2 - sin(2*Omega*T)/(4*Omega))`; over whole periods `z(T) = eps * a * T / 2`; micro average returns `a / 2` within `1e-6` relative.
2. **Linearized wear feedback (`KA-751`, `z' = eps * (c_0 + c_1 * z)`):** Exact `z(t) = (z_0 + c_0/c_1) * exp(eps * c_1 * t) - c_0/c_1`; for `c_0 = 1, c_1 = 0.5, eps = 1e-4, z_0 = 0, t = 10^4`, `z = 2 * (e^0.5 - 1) = 1.2974425414...`; matched by direct 500 Hz integration within `1%` (in fact `< 1e-9`).
3. **Rate averaging (`KA-752` / `CX-344`):** Insulation life halving per `10 K`; half time at `T_ref` and half at `T_ref + 20 K` gives mean rate `2.5 / tau_ref`, whereas evaluating at the mean temperature gives `2.0 / tau_ref` (25% overstatement of service life).

### Four Mandatory Controls
1. **Averaging the input (`plants=average-input`):** Variant averaging `x` over the 20-cycle window and squaring (`a * <x>^2`) produces near-zero growth (`z_error_max > 0.99`) and is caught and reported as wrong.
2. **Planted collapse (`plants=step-across-collapse`):** On the `kappa_collapse = 1.00` variant (`z* = 0.8400`), the compressed run must leave macro stepping and return to full resolution strictly before `z*` (`returned_to_full_resolution_at_z < 0.8400`). Stepping across `z*` is a failure regardless of final error.
3. **Potency at 500-fold compression (`plants=compression-500`):** Forcing the compressed run to `<= 3.6e5` fast steps (`C >= 500`, via large fixed/relaxed macro step `H_potency = 30,000 s` with `tol_macro = 10.0`) must yield `z_error_max > 0.05` (or step refusal), proving the comparison can fail.
4. **Non-integer averaging window (`plants=window-20.125`):** Evaluating `20.125` cycles (`5,031.25` steps -> `5,031` steps or continuous `20.125 * T`) must be flagged by the periodicity check (`residual > tol_settle`) and reproduce the analytic `KA-750` bias `1 / (4 * pi * 20.125) = 0.003954` (`0.3954%`) on pure `sin(Omega * t)`, while `20.5` cycles (`41` half-periods of `x^2`) is confirmed unbiased.

### Verdict Vocabulary and Consequence
- `falsifier-rejected`: `C >= 50.0`, `z_error_max <= 0.05`, all known answers within tolerance, and all four controls behave as stated. Funds the next step (`BD-423` / `frob-lifecycle` behind feature `lifecycle`).
- `falsifier-holds`: `C < 50.0` or `z_error_max > 0.05` while all four controls behave as stated. Epic `BD-423` is NOT funded, `frob-lifecycle` is NOT created, and aged model variants at hand-specified wear states (no time axis) are the fallback (`KILL-LIFECYCLE`).
- `inconclusive`: Any of the four controls fails to behave as stated.
