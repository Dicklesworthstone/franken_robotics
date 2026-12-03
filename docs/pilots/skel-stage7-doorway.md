# Pilot Protocol: Preflight Stage 7 Doorway Clearance Complex (`PILOT-SKEL-03`)

- **Pilot ID:** `PILOT-SKEL-03`
- **Mechanism:** preflight stage 7 against clearance complexes (`frob-analyze`, §14.15, §19.11)
- **Tier:** `F` (Frontier)
- **Owner:** §14.15
- **Pilot bead:** `N14b-14`
- **Gated beads:** `N14b-12` (preflight stage 7: reach, coverage, swept-body clearance; refusal 119 with bottleneck)
- **Work package:** `WP-38`
- **Milestone:** `M3`
- **Kill gate:** `KILL-FCLEAR`
- **Freeze date:** `2026-12-03`
- **Registration ledger sequence:** `0001`
- **Plan provenance:** §14.15, §19.11, §0.7, §38.5

---

## 1. Frozen Machine-Readable Protocol Parameters

`tools/pilots/stage7_doorway.py` (invoked via `scripts/pilots/stage7_doorway.sh`) hashes this entire file with BLAKE3 and embeds the digest into its NDJSON stream and JSON receipt.

```toml
schema = "frob.skel.stage7-doorway-pilot-protocol/1"
pilot_id = "PILOT-SKEL-03"
bead = "N14b-14"
box_width_m = "0.48"
box_length_m = "0.64"
reference_radius_m = "0.40"
door_passable_m = "0.54"
door_impassable_m = "0.46"
corridor_x_half_m = "0.45"
corridor_y_half_m = "0.35"
field_error_m = "0.0"
registration_error_m = "0.0"
lattices = [
  { name = "default", delta_mm = "50.0", headings = 32, expected_e_mm = "74.6", expected_passable = "unresolved", expected_impassable = "unresolved" },
  { name = "medium",  delta_mm = "12.5", headings = 128, expected_e_mm = "18.7", expected_passable = "witness",    expected_impassable = "unresolved" },
  { name = "finest",  delta_mm = "5.0",  headings = 512, expected_e_mm = "6.0",  expected_passable = "witness",    expected_impassable = "cut" },
]
brute_force_refinement_factor = 4
stage_budget_s = "2.0"
near_fit_home_door_min_m = "0.70"
near_fit_home_door_max_m = "0.90"
near_fit_base_min_m = "0.45"
near_fit_base_max_m = "0.70"
```

---

## 2. Stated Benefit Ceiling (Frozen Before Any Measurement)

Preflight stage 7 removes designs that cannot pass a doorway before any rollout; the gain is the share of candidates that fail on clearance, which is task-dependent and may be nil.

---

## 3. Fixture, Cell Rule, and Hand-Checkable Predictions

- **Robot footprint:** rigid box base of width $0.48\text{ m}$ and length $0.64\text{ m}$, giving exact half-diagonal reference radius $\rho = \sqrt{0.24^2 + 0.32^2} = 0.40\text{ m}$.
- **Environment:** thin vertical wall at $x = 0$ with centred opening $|y| < d/2$ (obstacles $W_+ = \{(0, y) : y \ge d/2\}$ and $W_- = \{(0, y) : y \le -d/2\}$), approached along a straight corridor wide enough not to constrain passage.
- **Two doorways:**
  - $d = 0.54\text{ m}$: centre clearance $(0.54 - 0.48)/2 = +0.030\text{ m} = +30\text{ mm}$ lengthwise (passable).
  - $d = 0.46\text{ m}$: centre clearance $(0.46 - 0.48)/2 = -0.010\text{ m} = -10\text{ mm}$ lengthwise and no orientation fits since minimum projected width $\min_\psi (0.48|\cos\psi| + 0.64|\sin\psi|) = 0.48\text{ m} > 0.46\text{ m}$ (not passable).
- **Two-sided cell clearance rule (§19.11):** For a C-space cell in $(x, y, \psi)$ with translation edge $\Delta$ and heading width $\delta = 2\pi / N_\psi$ (zero field/registration error on paper):
  $$e = \frac{\Delta}{2}\sqrt{2} + \rho \frac{\delta}{2}.$$
  - **Certainly free (inner complex):** $c(q_0) - e > 0$. A **witness** exists iff a face-connected path of certainly free cells links start ($x < -\rho$) to goal ($x > +\rho$).
  - **Certainly blocked:** $c(q_0) + e \le 0$. A **cut** exists iff start and goal lie in different face-connected components of cells that are NOT certainly blocked ($c(q_0) + e > 0$).
  - Otherwise: **`unresolved`**.

| Lattice | Translation Term $(\Delta/2)\sqrt{2}$ | Rotation Term $\rho(\delta/2)$ | Total $e$ | Door `0.54 m` (`+30 mm`) | Door `0.46 m` (`-10 mm`) |
|---|---:|---:|---:|---|---|
| $\Delta = 50\text{ mm},\ 32\text{ headings}$ | `35.4 mm` | `39.3 mm` | `74.6 mm` | `unresolved` ($30 - 74.6 < 0$) | `unresolved` ($-10 + 74.6 > 0$) |
| $\Delta = 12.5\text{ mm},\ 128\text{ headings}$ | `8.8 mm` | `9.8 mm` | `18.7 mm` | `witness` ($30 - 18.7 = +11.3 > 0$) | `unresolved` ($-10 + 18.7 > 0$) |
| $\Delta = 5\text{ mm},\ 512\text{ headings}$ | `3.5 mm` | `2.5 mm` | `6.0 mm` | `witness` ($30 - 6.0 = +24.0 > 0$) | `cut` ($-10 + 6.0 = -4.0 \le 0$) |

---

## 4. Independent Brute-Force Ground Truth

Without using the cell rule or error bound $e$, evaluate exact rectangle-vs-thin-wall collision on a grid **four times finer** than the finest lattice ($\Delta_{\text{bf}} = 1.25\text{ mm}$, $N_{\psi,\text{bf}} = 2{,}048$ headings) across the doorway crossing throat and corridor, verifying independently that:
- `0.54 m` door is **passable** (`true`).
- `0.46 m` door is **not passable** (`false`).

---

## 5. Falsifier, Near-Fit Reporting, and Negative Controls

- **Falsifier:** Any lattice reports a **witness** for the `0.46 m` door (a route through a gap narrower than the `0.48 m` body), OR any lattice reports a **cut** for the `0.54 m` door.
- **Reported (not a falsifier):**
  - Unresolved share per lattice across the two fixture doors and the analytic near-fit share of uniform home doors $[0.70, 0.90]\text{ m}$ vs uniform bases $[0.45, 0.70]\text{ m}$ with total margin $|d - w| < 2e \approx 149.25\text{ mm}$ (plan estimate $\approx 22\%$).
  - Wall-clock sweep time per lattice compared against the stage's `2.0 s` budget per doorway.
- **Negative controls (mutants inside the pilot that MUST trip the falsifier):**
  - `mutant-a` (**outer-complex witness**): builds its witness from cells with $c(q_0) + e > 0$ instead of $c(q_0) - e > 0$; must falsely report a witness on the `0.46 m` door at the two coarser lattices (`50 mm / 32` and `12.5 mm / 128`).
  - `mutant-b` (**reference-point footprint**): tests the single reference point $(x, y)$ instead of the $0.48 \times 0.64\text{ m}$ box footprint; must falsely report a witness through the `0.46 m` door at every lattice.

---

## 6. Explicit Scope Limits (What This Pilot Does Not Do)

This pilot intentionally excludes:

- Scene compiler (analytic thin wall directly, no compiled Habitat scene).
- Distance field or brick approximation (exact closed-form signed clearance to the thin wall).
- Field discretization error and registration error (both set to `0` on paper).
- Articulated or multi-body footprints (single rigid 2D box base only).
- Thick-wall right-angle corridor jamming (covered by the mechanism's own closed-form tests).
- Rigid-body dynamics or contact mechanics (pure geometric C-space clearance).
- Production workspace code (`frob-analyze` stage 7 and `.fclear` clearance complexes deferred to `N14b-12` and `BD-233`).
