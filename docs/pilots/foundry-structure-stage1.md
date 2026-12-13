# PILOT-FOUNDRY-03 — Structure Loop, Stage 1: Quadruped Lower-Leg Link vs Hand-Sized Thin-Walled Tube (`N31b-06`)

- **Pilot ID:** `PILOT-FOUNDRY-03`
- **Bead:** `N31b-06` (`WP-70`, Milestone `M4`)
- **Mechanism & tier:** Structure loop, stage 1 — three-dimensional topology optimization of a quadruped lower-leg link against an engineered hand-sized thin-walled tube under three analytic static envelope cases (Frontier `[F]`; first stage of `stage-2 topology optimization`, §31.7, §31.8, §31.19 row 1)
- **Kill gate:** `KILL-TOPOPT` (first reading; stage 2 `N31b-07` adds 1,000 simulated episodes and 5 loads–mass loop iterations; final decision at `M5` on `GATE-FOUNDRY-05`)
- **Fallback (named before run, tier `[S]`):** Beam-rung sizing of catalogue sections supplies mass and inertia feedback; three-dimensional topology optimization becomes an offline option or is dropped (`A-15` is unaffected)
- **Ceiling (computed before run):** Link structure is at most `f_L = 0.27` of robot mass on the published 15 kg quadruped (§31.2), and reported savings against engineered parts are `7%` to `30%`, so the direct robot-mass ceiling is `f_L * s <= 0.27 * 0.30 = 0.081` (`~8%` of robot mass; expected `2%` to `8%`). Zero decision-time speedup is claimed (Foundry is an output-quality subsystem, ADR-FOUNDRY-01).
- **Status at freeze:** Registered before any solve runs (`ledger_seq = "0001"`, frozen `2026-12-13`). Any post-registration edit to this file voids the pilot and must be refused by the runner (`protocol-edited-after-registration`).
- **Pinned sibling tools:** `frankensim@c680e2250e1689ad392a75469b573a001c18a59b` (`fs-topopt` with feature `cutfem-marquee`, `fs-cutfem`, `fs-rep-mesh`, `fs-mesh`, `fs-solid`, `fs-modal`, `fs-material`, `fs-math`, `fs-blake3`, `fs-exec`, `fs-ivl`, `fs-geom`, `fs-ascent`). Zero product crates in `franken_robotics` are created or modified.

---

## 1. Fixture (Frozen Design Choices)

All fixture dimensions and masses are taken from the reference quadruped design file `crates/frob-conformance/fixtures/design_golden/01_quad_a.fbot` at git commit `69dbd53d` and the wrought aluminium known-answer constants of §31.18:

| Quantity | Symbol | Value | Provenance |
|---|---|---|---|
| Lower-leg port spacing (knee to foot) | `L` | `0.210 m` (`210 mm`) | `01_quad_a.fbot` `chain[2]` capsule length `0.21 m` |
| Keep-in envelope | cylinder | `x in [0, 0.210] m`, `y^2 + z^2 <= R_env^2`, `R_env = 0.015 m` (`OD = 30.0 mm`) | Inside `01_quad_a.fbot` `0.020 m` outer capsule radius with `5 mm` clearance; matches §31.18 `15 mm` reference outer radius; solid volume `V_env = 1.4844025e-4 m^3`, solid rod mass `m_rod = 0.400789 kg` |
| Frozen knee port boss | solid | `x in [0, 0.010] m`, `y^2 + z^2 <= 0.010^2 m^2` | Clamped statically determinate knee interface (`u = 0` at `x = 0`) |
| Frozen foot port boss | solid | `x in [0.200, 0.210] m`, `y^2 + z^2 <= 0.010^2 m^2` | Foot-port traction interface (`x = 0.210 m`) |
| Reference quadruped mass & weight | `M_robot`, `W` | `M_robot = 14.0 kg`, `g = 9.81 m/s^2`, `W = 137.340 N` | `01_quad_a.fbot` `budgets.mass_max = 14 kg` |
| Foot end mass | `m_end` | `0.080 kg` (`80 g`) | `01_quad_a.fbot` `rubber-60a` sphere `r = 0.022 m` (`~0.049 kg`) + foot-contact sensor & socket (`~0.031 kg`) |
| Nominal shin inclination from vertical | `alpha` | `30.0 deg` (`pi / 6 rad`) | Inside `01_quad_a.fbot` knee joint limits `[-160 deg, -30 deg]` |
| Reference floor friction coefficient | `mu` | `0.80` | Dry `rubber-60a/default` floor contact |
| First bending frequency floor | `f_floor` | `250.0 Hz` | `5 x 50 Hz` control bandwidth of `ref-quadruped-12` (§31.6 rule 4, §31.7 A-12) |

### Material Card: Wrought Aluminium Alloy `AA6061-T6` (Wrought Only)

Comparison is made strictly for a wrought alloy (printed materials have no stress-life curve, OPEN-FOUNDRY-4 / §31.8):

| Property | Symbol | Value |
|---|---|---|
| Young's modulus | `E` | `69.0 GPa` (`6.9e10 Pa`) |
| Poisson's ratio | `nu` | `0.33` |
| Density | `rho` | `2700.0 kg/m^3` |
| Yield strength | `S_y` | `240.0 MPa` (`2.4e8 Pa`) |
| Ultimate tensile strength | `S_u` | `310.0 MPa` (`3.1e8 Pa`) |
| Static safety factor & allowable stress | `SF`, `S_allow` | `SF = 2.0`, `S_allow = S_y / SF = 120.0 MPa` |
| Basquin stress-life curve (`R = -1`, §31.18) | `N(S_a)` | `10^6 * (100 MPa / S_a)^3`, valid over `[5 MPa, 240 MPa]` (no artificial endurance-limit credit) |
| Mean-stress policy | — | Modified Goodman tension-only (`S_u = 310 MPa`), signed stress only |
| Fatigue scatter factor | `S_f` | `3.0` (utilization `U_f = S_f * D <= 1.0`) |
| Euler buckling effective length factor | `K` | `2.0` (cantilever: clamped knee, free foot), `SF_buck >= 2.0` |
| Local cylindrical wall buckling knock-down | `gamma_local` | `0.30` (NASA SP-8007), `SF_local >= 2.0` |

Link coordinate frame: `+x` runs from knee port `(0, 0, 0)` to foot port `(0.210, 0, 0)`; `+z` is the sagittal bending axis perpendicular to the shin in the leg's flexion plane; `+y` is the lateral knee hinge axis (`[0, 1, 0]`).

---

## 2. Three Analytic Envelope Load Cases (Distinct Consistent Instants)

Each case is one consistent static instant applying the foot-port force at `x = L = 0.210 m` with the knee port (`x = 0`) as statically determinate clamp (`u = 0`) and body gravity `a_g = [g * cos(alpha), 0, -g * sin(alpha)] = [8.495709, 0, -4.905000] m/s^2`. The three cases are never combined into a single synthetic peak load (ADR-FOUNDRY-03):

| Case | Physical instant | Ground force `(F_N, F_T)` [N] | Foot force in link frame `(F_x, F_y, F_z)` [N] | Service duty cycles `n_k` |
|---|---|---|---|---|
| `(a)` `four_leg_stance` | Four-leg static stance (`W/4`) | `(34.335000, 0.000000)` | `(-29.734982, 0.0, +17.167500)` | `5.0e6` |
| `(b)` `trot` | Diagonal-pair trot support (`W/2`) | `(68.670000, 0.000000)` | `(-59.469964, 0.0, +34.335000)` | `1.0e7` |
| `(c)` `trot_traction` | Diagonal-pair trot + propulsive traction (`W/2`, `mu * W/2`) | `(68.670000, 54.936000)` | `(-32.001964, 0.0, +81.910971)` | `2.0e6` |

Resolved formulas:
- `F_x = -F_N * cos(alpha) + F_T * sin(alpha)` (negative = axial compression)
- `F_z = F_N * sin(alpha) + F_T * cos(alpha)` (sagittal transverse shear producing root bending moment `M_y = F_z * L`)

---

## 3. Engineered Baseline: Hand-Sized Thin-Walled Tube (Derivation on File)

A uniform circular thin-walled seamless `AA6061-T6` tube of fixed outer radius `R_o = R_env = 15.0 mm` (`OD = 30.0 mm`) spanning `L = 0.210 m` is sized by hand across the standard metric stock wall table `t in {0.8, 1.0, 1.2, 1.5, 2.0, 2.5, 3.0} mm`:

### Closed-Form Formulas (mean radius `r = R_o - t / 2`)
1. Section properties (§31.7): `A = 2 * pi * r * t`, `I = pi * r^3 * t`, `Z = pi * r^2 * t`, `m_tube = rho * A * L`.
2. Root section resultants for case `k` (with beam self-weight `m_tube` and foot end mass `m_end` under gravity `g` at inclination `alpha`):
   - `N_k = F_{x,k} + (m_end + m_tube) * g * cos(alpha)` (root axial force; peak compressive load along the column for Euler buckling is `P_{comp,k} = max(-N_k, -(F_{x,k} + m_end * g * cos(alpha)), 0)`)
   - `V_k = F_{z,k} - (m_end + m_tube) * g * sin(alpha)`
   - `M_k = F_{z,k} * L - (m_end * L + 0.5 * m_tube * L) * g * sin(alpha)`
3. Stress check: extreme fiber normal stress `sigma_comp = max(-N_k/A, 0) + |M_k|/Z`, outer-fiber tensile stress `sigma_tens = N_k/A + |M_k|/Z`, neutral-axis transverse shear `tau_max = 2 * |V_k| / A`, von Mises check `sigma_vm = max(|N_k/A| + |M_k|/Z, sqrt((N_k/A)^2 + 3 * tau_max^2)) <= S_y / SF = 120.0 MPa`.
4. Euler buckling: `P_cr = pi^2 * E * I / (K * L)^2` with `K = 2.0`; requires `P_cr / P_{comp,k} >= 2.0`.
5. Local cylindrical wall buckling: `sigma_cr_local = gamma_local * (E / sqrt(3 * (1 - nu^2))) * (t / r)`; requires `sigma_cr_local / sigma_comp >= 2.0`.
6. First bending natural frequency with foot end mass (Rayleigh-Ritz cantilever formula):
   `f_1 = (1 / (2 * pi)) * sqrt(3 * E * I / (L^3 * (m_end + (33 / 140) * m_tube))) >= 250.0 Hz`.
7. Root fatigue utilization under the three-case service duty (each instant forms a `0 <-> max(sigma_tens, 0)` cycle with amplitude `S_a = sigma_tens / 2`, mean `S_m = sigma_tens / 2`, Goodman equivalent `S_eq = S_a / (1 - S_m / S_u)`, damage `D = sum_k n_k / (10^6 * (100 MPa / S_{eq,k})^3)`):
   `U_f = 3.0 * D <= 1.0`.

### Hand-Computed Stock Wall Table (`R_o = 15.0 mm`, `OD = 30.0 mm`, `L = 210.0 mm`)

| Wall `t` [mm] | Mean `r` [mm] | Mass `m_tube` [kg] | Peak `sigma_vm` [MPa] | `f_1` [Hz] | Euler SF | Local SF | `U_f` | Pass? |
|---:|---:|---:|---:|---:|---:|---:|---:|:---:|
| `0.8` | `14.60` | `0.041611` | `32.34` | `222.06` | `513.6` | `21.5` | `0.03556` | FAIL (`f_1 < 250 Hz`) |
| `1.0` | `14.50` | `0.051657` | `26.22` | `242.55` | `628.9` | `33.3` | `0.01848` | FAIL (`f_1 < 250 Hz`) |
| **`1.2`** | **`14.40`** | **`0.061561`** | **`22.14`** | **`259.68`** | **`739.2`** | **`47.6`** | **`0.01095`** | **PASS (baseline)** |
| `1.5` | `14.25` | `0.076150` | `18.08` | `280.75` | `895.4` | `73.7` | `0.00587` | PASS |
| `2.0` | `14.00` | `0.099752` | `14.03` | `307.09` | `1132.2` | `128.9` | `0.00270` | PASS |
| `2.5` | `13.75` | `0.122463` | `11.63` | `325.86` | `1340.7` | `198.0` | `0.00153` | PASS |
| `3.0` | `13.50` | `0.144284` | `10.04` | `339.35` | `1522.7` | `280.2` | `0.00098` | PASS |

**Baseline recorded values:** `t_tube = 1.2 mm`, `r_tube = 14.40 mm`, **`m_tube = 0.061561 kg`**, **`f_tube = 259.68 Hz`**, **`U_tube = 0.01095`**, peak von Mises `22.14 MPa`.

---

## 4. Optimized Candidate Pipeline (Sibling Libraries Directly)

Executed in standalone crate `tools/pilots/foundry_structure_stage1` (excluded from root Cargo workspace, zero product crate edits):

1. **3D density optimization (`fs_topopt::sdf3`, feature `cutfem-marquee`):**
   - Cylindrical keep-in domain `x in [0, 0.210] m`, `y^2 + z^2 <= 0.015^2 m^2` via exact `CutSdf3` (`y^2 + z^2 - 0.015^2`), clamped at `x = 0`, frozen solid port bosses (`PhysicalRegion3::Solid`) at `x <= 0.010 m` and `x >= 0.200 m` (`y^2 + z^2 <= 0.010^2 m^2`).
   - Independent multi-load formulation across the three distinct static cases `(a)`, `(b)`, `(c)` with gravity body load, Helmholtz density filter enforcing minimum length scale `r_min = 4.5 mm`, Heaviside projection `eta = 0.5`, stress cap `S_allow = 120.0 MPa`, and first-mode floor `f_tube = 259.68 Hz` (enforced via `Sdf3EigenfrequencyDesign3` / stress-and-modal constrained continuation with up to 3 tightening retries if independent verification shows `f_opt < f_tube`, `U_opt > U_tube`, or `sigma_vm_opt > S_allow`).
2. **Surface extraction at level `0.5` (`fs_rep_mesh::contour`):**
   - Trilinear density interpolation field `phi_iso(x) = 0.5 - rho_proj(x)` intersected with the cylindrical keep-in boundary, dual-contoured to a closed 2-manifold triangle `Soup` (any smoothing restricted to `<= 1%` volume change).
3. **Independent body-fitted tetrahedral mesh (`fs_mesh::volumetric::volumetricize`):**
   - Conforming Delaunay tetrahedralization and audit of the extracted closed surface, promoted to quadratic 10-node tetrahedra (`fs_solid::linear3::tet10::promote_p1_to_p2`).
4. **Independent stress, modal, and fatigue evaluation (`fs_solid`, `fs_modal`, `fs_material::fatigue`):**
   - Static stress on the body-fitted `tet10` mesh for each of the three distinct static instants (`QuadraticTetProblem::solve_thermal_response_with_nodal_forces` with zero thermal strain) -> peak von Mises `sigma_vm_opt` and signed axial root stress `sigma_xx` for each case.
   - Modal check on the body-fitted `tet10` `(K, M)` pencil with lumped foot end mass `m_end = 0.080 kg` via `fs_modal` -> `f_opt`.
   - Fatigue utilization on signed root tensile axial stress across the three-case duty cycle via `fs_material::fatigue::{SnCurve, RainflowMiner}` -> `U_opt`.
   - Candidate mass `m_opt = rho * sum(V_tet)` computed directly from the audited body-fitted tetrahedral mesh.
5. **Honest tool-outcome rule (N31b-06 Considerations):**
   - Because `fs-topopt::sdf3` is feature-gated Frontier upstream and `fs-mesh` boundary conformity on arbitrary optimized surfaces is `OPEN-FOUNDRY-1`, if the 3D lane cannot complete the optimization or `fs-mesh::volumetricize` refuses/fails to mesh the extracted surface cleanly within the E0 compute envelope, the run records `meshed = false` (or the exact tool stage failure) and verdict `inconclusive` (`inconclusive: tool`) with full diagnostics — never substituting an unmeshed surrogate or hand-tuned geometry.

---

## 5. Falsifier, Controls, Known Answers, and Downstream Consequence

### Falsifier (Stage 1)
Define mass saving `s = (m_tube - m_opt) / m_tube` read at equal first bending frequency (`f_opt >= f_tube = 259.68 Hz`), equal fatigue utilization (`U_opt <= U_tube = 0.01095`), and static stress admissibility (`sigma_vm_opt <= 120.0 MPa`):

- **Chapter clause (§31.19 row 1, governs stage-2 funding):** Falsifier holds if `s < 0.05` (`5%`), or if no feasible candidate satisfies `f_opt >= f_tube` and `U_opt <= U_tube` within three tightening retries.
- **Construction / kill-gate clause (C-35, BET-29, `KILL-TOPOPT`):** Stricter threshold `s < 0.07` (`7%`) at equal stiffness and peak stress. The record reports `s` explicitly against **both** `0.05` and `0.07`.
- **Deferred stage-2 clauses (explicitly recorded as not readable in stage 1):** The loop-convergence clause (`mass change > 2% between iterations 4 and 5`) and the fatigue window-halving clause (`damage change > 5% when window length is halved`) require recorded episode time histories and are read in stage 2 (`N31b-07`, 1,000 simulated episodes).

### Mandatory Controls and Known Answers
1. **Potency control (solid rod):** Against a solid rod of the tube's outer radius `R_o = 15.0 mm` (`m_rod = 0.400789 kg`), the same pipeline must report `s_potency = (m_rod - m_opt) / m_rod > 0.30` (> `30%`). Recorded explicitly as meaningless as an engineering saving; proves the pipeline measures mass.
2. **Null control (relaxed constraints):** With the stress cap relaxed 10× (`1200 MPa`) and the mode floor removed (`0 Hz`), the optimizer must produce a strictly larger saving (`s_null > s`), proving the constraints bind.
3. **Independence control (planted overstress, §31.18):** The exact same independent body-fitted `tet10` stress evaluator run on the thinned cantilever (`L = 0.20 m`, `b = 20 mm`, `h = 4 mm`, `E = 69 GPa`, `P = 80 N`, `S_y = 240 MPa`) must report root stress `300 MPa` and utilization `1.25 +/- 5%` (`[1.1875, 1.3125]`) located at the root (`x < 0.025 m`), while the unthinned `h = 10 mm` beam passes (`0.20`).
4. **Known answers:**
   - Cantilever (`L = 0.20 m`, `20 x 10 mm`, `E = 69 GPa`, `P = 50 N`): body-fitted `tet10` tip deflection within `2%` of `1.15942 mm` and root bending stress within `5%` of `30.0 MPa`.
   - Two-bar optimum (load `P` at distance `L` from clamped wall, height `2L`): `fs-topopt` produces symmetric bars within `5 deg` of `45 deg`, matching analytic minimum volume `2 * P * L / sigma_allow` and compliance `4 * P^2 * L^2 / (E * V)`.
   - Self-checks before solves: `tube_section_formulas` (`r = 15 mm, t = 2 mm` -> `A = 1.885e-4 m^2`, `Z = 1.414e-6 m^3`), `three_cases_are_distinct_instants`, `baseline_is_lightest_passing_stock`, `saving_definition` (`0.20 kg -> 0.18 kg` = `10%`).
5. **Edited-protocol negative control:** Modifying a single byte of `docs/pilots/foundry-structure-stage1.md` causes the runner to exit non-zero with `protocol-edited-after-registration`.
6. **Determinism:** Seed-free execution; two runs on one host produce byte-identical canonical JSON receipts and identical masses.

### Verdict Vocabulary and Downstream Consequence
- `falsifier-rejected` (positive stage 1: `meshed == true`, `f_opt >= f_tube`, `U_opt <= U_tube`, `sigma_vm_opt <= 120 MPa`, and `s >= 0.05`; also notes whether `s >= 0.07`): funds stage 2 (`N31b-07`, 1,000 simulated episodes and 5 loop iterations), NOT the `WP-70` topology work package directly.
- `falsifier-holds` (negative stage 1: `meshed == true`, controls pass, and `s < 0.05` or constraints cannot be met within 3 retries): topology optimization rung is not funded; beam-rung catalogue sizing ships (`KILL-TOPOPT` fallback).
- `inconclusive` (`inconclusive: tool`, e.g., `fs-topopt::sdf3` or `fs-mesh::volumetricize` cannot complete the 3D fixture cleanly within E0 bounds): topology rung remains blocked pending upstream `FD-FSIM-28` / `FD-FSIM-30` / `OPEN-FOUNDRY-1` (`N31b-24`) resolution; beam-rung fallback holds until cleared.
