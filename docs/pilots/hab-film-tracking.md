# PILOT-HAB-02 — Robot-Advected Films: Tracked Low-Friction Length over Admitted Parameter Ranges (`N19b-07`)

- **Pilot ID:** `PILOT-HAB-02`
- **Bead:** `N19b-07` (`WP-73`, `BD-413`, Milestone `M6`, Tier `[F]` Frontier)
- **Mechanism & tier:** Robot-advected films (`frob-scene`, §19.10.3, Frontier `[F]`)
- **Gated beads:** `["N19b-08", "N19b-09", "N19b-10"]` (excludes kill decision `N19b-11`, which closes whichever way the pilot falls, and excludes WP-73's other independent Frontier/Moonshot mechanisms so `pilots::fundable_bead` answers for `N19b-08..N19b-10` from this record alone)
- **Kill gate:** `KILL-ADVECT` (decided at M6 on `GATE-HAB-07` mass gate, added step cost, and spill-battery rank correlation; this pilot decides whether the effect can exist at all inside the admitted box)
- **Fallback (named before run, tier `[S]`):** Static film-friction patches (`KILL-ADVECT`)
- **Ceiling (computed before run):** `none on speed` — none on throughput; the count of failure classes a static patch cannot produce (§19.10.3: advection adds cost and no throughput; the clearest failure class is a robot that tracks film onto a dry floor and slips on its own second pass).
- **Status at freeze:** Registered before the admitted-box sweep runs (`ledger_seq = "0001"`, frozen `2026-12-13`). Any post-registration edit voids the pilot (`protocol-edited-after-registration`).
- **Tool:** Standalone exact-rational CPU program `tools/pilots/film_tracking` (zero workspace crates, `site = "host"`).

---

## 1. Exact Paper Model and Worked Point (§19.10.3)

A wheel of radius `r` leaves a wet region carrying film thickness `h_c`. On dry-floor revolution `k = 1, 2, ...`, it deposits a film of thickness:

```text
d_k = h_c * f * (1 - f)^(k - 1)
```

where `f in (0, 1)` is the transfer fraction deposited per wheel revolution and carried film drops by factor `(1 - f)` each revolution. The deposited film remains low-friction while `Lambda_k = d_k / sigma >= 1` (`d_k >= sigma`, inclusive boundary), where `sigma` is the combined surface roughness from the interface card.

- Number of low-friction revolutions: `N = max{ k >= 1 : h_c * f * (1 - f)^(k - 1) >= sigma }` (`N = 0` when `d_1 = h_c * f < sigma`).
- Tracked low-friction length: `l = N * 2 * pi * r` (normalized revolutions `l / (2 * pi * r) = N`).
- **Exact rational arithmetic:** Every comparison `d_k >= sigma` is evaluated in arbitrary-precision unsigned integer cross-multiplication (`h_num * f_num * s_den * (f_den - f_num)^(k - 1) >= s_num * h_den * f_den^k`), so floating-point rounding never decides any boundary.

### Plan Worked Point (Known Answer, Must Reproduce Exactly)
- `h_c = 20 um`, `f = 1/2`, `sigma = 5 um` (all `assumed`), `r = 0.10 m`:
- Deposits: `d_1 = 10 um`, `d_2 = 5 um`, `d_3 = 5/2 = 2.5 um` (`Lambda = 2, 1, 0.5`).
- Exact count: `N = 2` revolutions, tracked length `l = 2 * 2 * pi * 0.10 = 2 * pi * 0.2 = 1.256637 m` (`1.26 m`).

---

## 2. Frozen Admitted Parameter Box (with Provenance)

Because `OPEN-HAB-8` (`N19b-22`) has not yet sourced measured tribology cards for floor films, all three film parameters below are explicitly labelled `assumed` and justified at both endpoints (matching §19.10.3 DESIGN starting ranges):

| Parameter | Symbol | Admitted range | Provenance | Justification of endpoints |
|---|---|---|---|---|
| Carried film thickness | `h_c` | `[5, 100] um` | `assumed` (pending `OPEN-HAB-8`) | Lower `5 um`: thin wiped aqueous film adhering to smooth elastomer after exiting a shallow kitchen/corridor spill. Upper `100 um`: thick viscous kitchen oil/water film entrained in tread grooves (far below the `2.5 mm` lubrication-limit refusal `FROB-REF-307`). |
| Transfer fraction per revolution | `f` | `[0.10, 0.90]` (`[1/10, 9/10]`) | `assumed` (pending `OPEN-HAB-8`) | Lower `0.10`: low-wetting elastomer slowly shedding film onto smooth tile. Upper `0.90`: high-wetting transfer depositing 90% of carried film on the first dry revolution. |
| Combined surface roughness | `sigma` | `[1, 20] um` | `assumed` (pending `OPEN-HAB-8`) | Lower `1 um`: smooth glazed ceramic or sealed epoxy floor combined RMS roughness. Upper `20 um`: textured anti-slip safety flooring or brushed concrete combined RMS roughness. |
| Reference wheel radii | `r` | `{0.050, 0.060, 0.075, 0.100, 0.150} m` | `DESIGN` (design corpus wheeled archetypes + §19.10.3) | Spans §19.16 compact drive wheel (`50 mm`), §14.10/§24.10 wheeled cart Design A (`60 mm`) and Design B (`75 mm`), §19.10.3 worked-point reference wheel (`100 mm`), and heavy mobile utility wheel (`150 mm`). |

### Discrete Evaluation Grid (Exact Rationals, Including All 8 Box Corners)
- `h_c in {5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100} um` (`20` exact points)
- `f in {1/10, 3/20, 1/5, 1/4, 3/10, 7/20, 2/5, 9/20, 1/2, 11/20, 3/5, 13/20, 7/10, 3/4, 4/5, 17/20, 9/10}` (`17` exact points, step `1/20 = 0.05`)
- `sigma in {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20} um` (`20` exact points)
- Total grid points: `20 * 17 * 20 = 6,800` exact rational triples (contains all 8 corners of the admitted box and the §19.10.3 worked point `(20, 1/2, 5)`).
- **Canonical receipt:** Output canonical sorted-key JSON contains the box definition and provenance, all `6,800` exact rational grid evaluations, all 8 box corners, the summary (`min`, `median`, `max` of `l/(2*pi*r) = N`, `share_at_least_one`, exact zero sub-box `h_c * f < sigma`), the worked point, both planted-box controls, the wheel length table, and the secondary legged footfall table (`stride = 0.40 m`, since feet do not revolve).

---

## 3. Falsifier, Controls, and What the Pilot Does Not Show

### Falsifier (Frozen Before Run)
- **Falsifier holds (`verdict = "falsifier-holds"`):** If tracked low-friction length `l < 2 * pi * r` (`N = 0`, `share_at_least_one == 0`) across the entire admitted parameter box, advection changes no outcome and `N19b-08..N19b-10` are not funded (`KILL-ADVECT` fallback: static film-friction patches).
- **Falsifier rejected (`verdict = "falsifier-rejected"`):** If `share_at_least_one > 0` (`max(N) >= 1`, tracked low-friction length is at least one wheel circumference on a non-empty sub-box of the admitted ranges), the mechanism may be funded and the report identifies the exact active sub-box for the `N19b-11` spill battery.

### Mandatory Controls
1. **Worked point (`KA`):** `(20 um, 1/2, 5 um, r = 0.10 m)` -> `d = [10, 5, 5/2] um`, `N = 2`, `l = 2 * pi * 0.2 = 1.256637 m`.
2. **Planted negative box (`falsifier-holds` control):** Box `h_c in [1, 4] um`, `f in [0.1, 0.5]`, `sigma in [5, 20] um` satisfies `h_c * f <= 2 < 5 <= sigma` everywhere -> MUST produce `max_revolutions = 0`, `share_at_least_one = 0.0`, `verdict = "falsifier-holds"`.
3. **Planted positive box (`falsifier-rejected` control):** Box containing the worked point `(20 um, 1/2, 5 um)` -> MUST produce `max_revolutions >= 2`, `verdict = "falsifier-rejected"`.
4. **Closed-form cross-check:** `N_f64 = max(0, 1 + floor(ln(sigma / (h_c * f)) / ln(1 - f)))` must agree with exact rational iteration at every grid point where no deposit `d_k` equals `sigma` exactly.
5. **Edited-protocol negative control:** Any byte modification to this protocol causes non-zero exit with `protocol-edited-after-registration`.

### Explicit Limitations (What the Pilot Does Not Show)
- Does **not** show that advection changes robot design rankings (that is `KILL-ADVECT`'s measurement on the spill battery in `N19b-11`).
- Does **not** validate the geometric transfer model physically; all three film parameters are `assumed` until `OPEN-HAB-8` (`N19b-22`) supplies cited sources. If sourced ranges later move the box, the pilot must be re-run and its record amended with a new date; if the re-run falsifier holds, `KILL-ADVECT`'s fallback applies.
