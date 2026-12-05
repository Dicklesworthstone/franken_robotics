# Pilot Protocol: Clearance Complexes Certified from Both Sides (`PILOT-C-33`)

- **Pilot ID:** `PILOT-C-33`
- **Mechanism:** clearance complexes (`.fclear`) (`frob-scene`, §19.11, C-33)
- **Tier:** `F` (Frontier)
- **Owner:** §19.11
- **Pilot bead:** `N19b-25`
- **Gated beads:** `BD-233`, `N19b-26`, `N19b-27`, `N19b-28`, `N19b-29`, `N19b-30`, `N19b-31`, `N19b-32`, `N19b-33`, `N19b-34`, `N19b-35`, `N19b-36`
- **Work package:** `WP-53`
- **Milestone:** `M3`
- **Kill gate:** `KILL-FCLEAR`
- **Freeze date:** `2026-12-05`
- **Registration ledger sequence:** `0001`
- **Plan provenance:** §19.11, §10 C-33, §14.15, §0.7, §38.5, KA-448, KA-449, KA-451, CX-193, CX-194

---

## 1. Frozen Machine-Readable Protocol Parameters

`tools/pilots/clearance/clearance_pilot.py` (invoked via `scripts/e2e/pilot_clearance.sh`) hashes this file with BLAKE3 and binds its digest into the emitted JSON receipt and NDJSON telemetry log.

```toml
schema = "frob.clearance-complex.pilot-protocol/1"
pilot_id = "PILOT-C-33"
bead = "N19b-25"
lattices = [
  { name = "default", delta_m = "0.05", headings = 32, expected_e_mm_rho04 = "74.6" },
  { name = "fine", delta_m = "0.0125", headings = 128, expected_e_mm_rho04 = "18.7" },
]
reference_rho_m = "0.40"
fine_band_e_mm_rho04 = "6.0"
fine_band_headings = 512
fine_band_delta_m = "0.005"
corridor_width_a_m = "0.90"
rectangle_width_b_m = "0.60"
rectangle_closed_form_limit_m = "1.345584412271571"
rectangle_pass_len_m = "1.30"
rectangle_fail_len_m = "1.40"
brute_force_refinement_factor = 4
home_door_min_m = "0.70"
home_door_max_m = "0.90"
base_width_min_m = "0.45"
base_width_max_m = "0.70"
```

---

## 2. Stated Benefit Ceiling (Frozen Before Any Measurement)

The saving is bounded by the share of candidate designs that geometry alone excludes, which is unknown and is measured on the M3 design corpus; an application built on an incumbent planning library could build the same index; no multiplier is claimed (`ceiling.value = "none on speed"`).

---

## 3. Exact Geometric Rule & Fixtures

Over an SE(2) grid cell with translation edge $\Delta$ and heading bin width $\delta = 2\pi / H$ around cell centre $q_0 = (x_0, y_0, \psi_0)$, a rigid polygonal footprint of maximum radius $\rho = \max_{p \in F}\|p - p_0\|_2$ satisfies the exact Lipschitz clearance bound:
$$|c(q) - c(q_0)| \le e = \frac{\Delta}{2}\sqrt{2} + \rho \frac{\delta}{2}.$$
- **Inner cell ($\mathcal{C}_{\mathrm{in}}$):** $c(q_0) - e > 0$ (guaranteed collision-free everywhere in cell).
- **Outer cell ($\mathcal{C}_{\mathrm{out}}$):** $c(q_0) + e > 0$ (superset of every collision-free pose in cell).
- **Verdict:** face-connected 6-neighbour path in $\mathcal{C}_{\mathrm{in}}$ (periodic in $\psi$) $\implies$ `witness`; disconnected start/goal in $\mathcal{C}_{\mathrm{out}}$ $\implies$ `cut`; otherwise `unresolved`.

Five required exact-polygon fixtures evaluated at both $(\Delta = 50\text{ mm}, H = 32)$ and $(\Delta = 12.5\text{ mm}, H = 128)$ against $4\times$-finer brute-force SE(2) exact polygon collision search:
1. **Ladder** ($L \le 2\sqrt{2}a$ around a $90^\circ$ corner, defeating both inscribed and circumscribed scalar discs).
2. **Rectangle round the corner** ($a = 0.90\text{ m}, b = 0.60\text{ m} \implies L_{\max} = 2\sqrt{2}a - 2b \approx 1.346\text{ m}$ `KA-448`; $L = 1.30\text{ m}$ passes despite diagonal $1.432\text{ m} > a$, while $L = 1.40\text{ m}$ fails despite width $b < a$ `CX-193`).
3. **Doorway** (head-on crossing of width-$w$ rectangular body through opening $D$; witness below $D - 2e$ width margin, cut above $D + 2e$, `unresolved` inside $2e \approx 149\text{ mm}$ `KA-451`, `CX-194`).
4. **Planted wall** (closing a single outer-complex gap cell flips outer connectivity from connected to `cut`).
5. **Hand-authored Home Plan** (rooms off a hallway $0.85$–$1.20\text{ m}$ wide with doors $0.70$–$0.90\text{ m}$ wide; brute-force ground-truth cross-check and measured `unresolved` share vs near-fit arithmetic).

---

## 4. Falsifier & Fallback (Frozen Before Any Measurement)

- **Falsifier:** one false route (a witness through a configuration that collides) or one false impossibility (a cut where the fine brute-force search finds a collision-free path) on any fixture.
- **Fallback (`KILL-FCLEAR`, tier `S`):** the route-graph traversability check for a nominal footprint, labelled heuristic. If the falsifier holds, `BD-233` and its children close with reason `fallback`.
