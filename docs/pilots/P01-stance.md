# Plan-Time Pilot P01: Static Stance Family Re-Run Record (`BD-042`)

- **Bead:** `BD-042` (`WP-37`, Milestone `M0`, Gate `GATE-GAUNT-08`)
- **Ledger Records:** `PILOT-PT-01` (`SRC-CHK-01`, static stance family) and `PILOT-PT-02` (`SRC-CHK-02`, stance falsifier)
- **Evidence Class:** `Tested`, tier `static`, determinism `D0` (exact rational arithmetic for the independent Rust re-derivation `crates/frob-conformance/src/pilots/stance.rs`; Python archive replays labelled `pilot`)
- **Scope & Limits (`synthetic`):** Scalar four-foot static-equilibrium model only. Uses **no** FrankenSim dynamics, **no** contact model, and **no** sensor pipeline; certifies neither run-up nor landing nor recovery; makes **no** speed claim. The integrated agent interface remains a hypothesis.

---

## 1. Archive Fingerprints and Discrepancy Record (`SRC-REC-05`, `NAB-15`)

Two revisions of `planning/astra-10x-reproduction.zip` exist in repository history, matching the exact pairs recorded in `SRC-REC-05`:

| Role | Git Revision | Size (bytes) | SHA-256 | Entries | `SHA256SUMS` Check | Match Status |
|---|---|---|---|---:|---|---|
| **Cited revision (compared first)** | `a635b91` | `241,568` | `0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f` | 161 (160 hashed) | ALL OK | Matched `SRC-REC-05` cited pair |
| **Working-tree revision (second result)** | `47e8e89` | `275,178` | `9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980` | 179 (178 hashed) | ALL OK | Matched `SRC-REC-05` working-tree pair (18 follow-up files added; `mor/repro/P01-inverse.py` and `mor/repro/P01-results.json` unchanged) |

Both revisions were extracted into fresh isolated directories under `target/pilots/<first-16-hex>/` (`0326e89d76b88a2a` and `9620da42ec82c175`).

---

## 2. Replay Environment and Diff Against Bundled Receipt

- **Hardware fingerprint:** `Darwin-arm64` (Apple Silicon host)
- **Repository commit:** `065e3bb7`
- **Interpreter / libraries:** `CPython 3.15.0`, `SciPy 1.18.1` (HiGHS LP backend), `NumPy 2.5.4`
- **Archive verification command:** `python3 -B -s verify.py --all` -> **exit `0`** in both `a635b91` and `47e8e89` extractions (note: `python3 -B -I` strips the extraction directory from `sys.path` and fails on sibling `import check_additions`; `python3 -B -I mor/repro/P01-inverse.py` runs in full isolated mode with exit `0`).
- **Bundled receipt `mor/repro/P01-results.json` SHA-256:** `2d9a11b6b911697fe5819e9aaaef08502ec256e5571508a2bc6867d5578fa95f` (identical in both `a635b91` and `47e8e89`).
- **Fresh `P01-inverse.py` diff vs `P01-results.json`:** **EMPTY (0-byte unified diff; exact SHA-256 `2d9a11b6b911697fe5819e9aaaef08502ec256e5571508a2bc6867d5578fa95f`)** on both `a635b91` and `47e8e89`. Even `"scipy": "1.18.1"` matched byte-for-byte.

---

## 3. Exact Figure Reconciliation (Plan vs Receipt vs Cited/Working Replays vs Rust D0)

Every figure across the plan (§25.22, §25.13, §38.5, C-32), the bundled receipt (`P01-results.json`), the cited-revision replay (`a635b91`), the working-tree replay (`47e8e89`), and the independent zero-float Rust re-derivation (`frob_conformance::pilots::stance`, `frob_cert::rational::Rational`) agrees exactly with **zero discrepancies**:

| Metric / Witness | Plan Printed | Receipt (`P01-results.json`) | Cited `a635b91` | Working `47e8e89` | Rust `pilots::stance` (D0) | Status |
|---|---|---|---|---|---|---|
| Validation grid bodies (`bodies_total`) | `2,304` | `2304` | `2304` | `2304` | `2304` | Exact match |
| Covering bodies (`bodies_covering_mission`) | `114` | `114` | `114` | `114` | `114` | Exact match |
| Body–load states (`states_total`) | `11,520` | `11520` | `11520` | `11520` | `11520` | Exact match |
| Two-classifier agreements (`states_agreed`) | `11,520` | `11520` (`exact_mismatches=0`) | `11520` | `11520` | `11520` (`exact_mismatches=0`) | Exact match |
| Feasible primal-verified states (`feasible_allocations`) | `2,254` | `2254` | `2254` | `2254` | `2254` | Exact match |
| HiGHS fixed-LP spot checks (`solver_spot_checks_agreed / total`) | `102 / 102` | `102` | `102` | `102` | Python pilot (`pilot`) | Exact match |
| Weak-screen false approvals (`weak_screen_false_accepts`) | `1,596` | `1596` | `1596` | `1596` | `1596` | Exact match |
| First weak counterexample | `u=v=2`, `(80,80,80,160)` @ `(400,60,30)`, `t ∈ [180,80]` | `[2,2,80,80,80,160]`, `[400,60,30]`, `["180",80]` | Identical | Identical | Identical | Exact match |
| Projected formulation (`variables, eq, ineq, calls, v`) | `6, 0, 32, 1, 14/3` | `6, 0, 32, 1, 4.666666666666667` | Identical | Identical | Exact `v = 14/3` | Exact match |
| Lifted formulation (`variables, eq, ineq, calls, v`) | `22, 12, 16, 1, 14/3` | `22, 12, 16, 1, 4.666666666666667` | Identical | Identical | Exact `v = 14/3` | Exact match |
| Exact minimum half-width (`half_width`) | `3/14 m` | `"3/14"` | `"3/14"` | `"3/14"` | `3/14` | Exact match |
| Boundary witnesses at `b = 3/14 m` | `(160,130,110,0)`, `(130,160,0,110)`, `(110,0,160,130)`, `(0,110,130,160)` N | Identical | Identical | Identical | Identical | Exact match |
| Dual exclusion at `b = 1/5 m` (`v = 5`) | `y = (0, 1/2, 1/2)`, `y^T A = (1,0,0,-1)`, `165 > 160` N | `[165, 160]` | `[165, 160]` | `[165, 160]` | `165 > 160` N | Exact match |
| Active midpoint at `b = 1/4 m` (`active_allocation_peak`) | `(155, 135, 105, 5)` N (`t ∈ [150, 160]`, peak `155` N) | `["150", 160, ["155","135","105","5"]]` | Identical | Identical | `(155, 135, 105, 5)` N | Exact match |
| Passive equal springs at `b = 1/4 m` (`spring_load_1..4`) | `(175, 115, 85, 25)` N (`15` N over `160` N rating) | `["175","115","85","25"]`, excess `15` | Identical | Identical | `(175, 115, 85, 25)` N, excess `15` N | Exact match |
| Right-handed support torque at `b = 3/14 m`, `P = (60, 30)` | `(30, -60, 0)` N·m | Analytic sign check (C-32 / KA-160) | — | — | `(30, -60, 0)` N·m | Exact match |

---

## 4. Registered Controls, Known Answers, and Ledger Entries

- **Pilot ledger (`crates/frob-conformance/registry/pilots.toml`):** Results appended strictly via `cargo run -p frob-conformance --example pilots -- append-result` for both `a635b91` (cited) and `47e8e89` (working tree) on `PILOT-PT-01` (`SRC-CHK-01`) and `PILOT-PT-02` (`SRC-CHK-02`); both derive `reproduced`.
- **Known answers (`crates/frob-conformance/registry/known_answers.toml` + `docs/derivations/stance-family.md`):** Recorded under `N38a-12` provisional slugs `bd042-ka-157`, `bd042-ka-158`, `bd042-ka-159`, `bd042-ka-160`, `bd042-ka-624`, `bd042-ka-625`, `bd042-ka-626`, `bd042-ka-658` (corresponding to `KA-157..160`, `KA-624..626`, `KA-658` without introducing a plan-time contiguity gap ahead of `N09-KA`/`N25-KA`) with `label = "FACT pilot re-run BD-042"`.
- **Negative controls (`crates/frob-conformance/registry/controls.toml`):**
  - `NC-0431` (`planted-input`, `fixtures/pilots/nc_0431_stance_weak_screen.toml`): weak support-polygon + total-capacity screen offered as classifier (caught: 1,596 false acceptances, first counterexample `t_lo=180 > t_hi=80`).
  - `NC-0432` (`planted-input`, `fixtures/pilots/nc_0432_stance_passive_authority.toml`): active-authority inclusion certificate offered for equal-spring passive suspension (caught: authority mismatch + 175 N > 160 N cap).
- **Witness mutation checks (in `pilots::stance`):** swapped foot order fails naming the `y-moment` row (`80` vs `140`); perturbed dual multiplier `(0, 1/2, 49/100)` fails with `not-a-witness`; first moment `(60, 30, 0)` offered as support torque fails against `(30, -60, 0)`.
