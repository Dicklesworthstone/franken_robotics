+++
[[row]]
id = "KA-009"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_controls_part0_8::control_ka009_dropped_censoring_is_caught (N00-33)", "thesis_completion_cap (N00-17)"]
carrier = "N00-17"

[[row]]
id = "KA-011"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_controls_part0_8::control_ka011_turn_omitted_is_caught (N00-33)", "thesis_design_cycle_ceiling (N00-17)"]
carrier = "N00-17"

[[row]]
id = "KA-012"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_controls_part0_8::control_ka012_numerator_without_t_is_caught (N00-33)", "thesis_agent_latency_ceiling (N00-17)"]
carrier = "N00-17"

[[row]]
id = "KA-013"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_controls_part0_8::control_ka013_cheap_rung_ignored_is_caught (N00-33)", "thesis_compute_per_decision (N00-17)"]
carrier = "N00-17"

[[row]]
id = "KA-014"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "thesis_general_bound (N00-17)"]
carrier = "N00-17"

[[row]]
id = "KA-015"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_controls_part0_8::control_ka015_one_plus_p_is_caught (N00-33)", "thesis_pruning_trivial_failures (N00-17)"]
carrier = "N00-17"

[[row]]
id = "KA-016"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_controls_part0_8::control_ka016_linear_rho_is_caught (N00-33)", "thesis_paired_tier_correction (N00-17)"]
carrier = "N00-17"

[[row]]
id = "KA-1006"
tests = ["ka_tenfold_registry::registry::tenfold_rows::shared_fixtures (N39-KA)"]
carrier = "N39b-22"
+++

# Ten-Fold Thesis Arithmetic Ceilings (`thesis-ceilings`, KA-009, KA-011 to KA-016)

- **Authority:** §2.1–§2.4, D-10, Appendix M.3, `N00-KA`.
- **Shared fixture note:** `KA-809`, `KA-819`, `KA-820` (`N36-KA`, with `same_as` KA-014, KA-013, KA-011)
  and `KA-1006` (`N39-KA`, with `same_as` KA-009) reuse this fixture and append here without creating a second file.

## Derivations (DESIGN arithmetic, exact rationals)

- **`KA-009` (completion cap, §2.1):** If a candidate misses a fraction `q` of deadlines (each censored at `T`),
  its restricted mean time is at least `q·T`, so the restricted-mean-time ratio against any incumbent bounded by `T`
  satisfies `R ≤ 1/q`.
  - At `q = 12/100 = 3/25`: `1/q = 25/3 ≈ 8.333…` (printed `8.33`).
  - At `q = 1/8`: `1/q = 8 < 10` (cannot reach ten-fold).

- **`KA-011` (design-cycle ceiling, §2.3):** A 120 s zero-training cycle compared against:
  - Incumbent quadruped cycle `360 s` to `420 s`: `360/120 = 3`, `420/120 = 7/2 = 3.5` (`3.0–3.5×`).
  - 30-minute humanoid run (`1800 s`): `1800/120 = 15` (`about 15×`).

- **`KA-012` (agent-turn latency ceiling, §2.3):** With identical agent latency `t` in both arms and incumbent
  training `T_0`, eliminating training gives at most `(T_0 + t)/t`:
  - `T_0 = 300 s`: `t = 60 s -> 360/60 = 6`; `t = 120 s -> 420/120 = 7/2 = 3.5`.
  - `T_0 = 410 s`: `t = 60 s -> 470/60 = 47/6 ≈ 7.833…` (`7.83×`); `t = 120 s -> 530/120 = 53/12 ≈ 4.416…` (`4.42×`).

- **`KA-013` (compute per decision, §2.3):** Ratio `R(f) = C / (c + c_T·f)` with `C = 410`, `c = 38`, `c_T = 410 GPU-s`:
  - At `f = 0`: `410/38 = 205/19 ≈ 10.789…` (`10.79`).
  - Solving `410 / (38 + 410·f) ≥ 10`: `38 + 410·f ≤ 41` ⇒ `f ≤ 3/410 ≈ 0.007317…` (`0.73%`).
  - For any `c > 41 GPU-s` (since `f ≥ 0`): `410 / (c + 410·f) ≤ 410/c < 10`, so no `f` reaches ten.

- **`KA-014` (general bound, §2.3, D-10):** Improving fraction `f` of wall time by factor `r` with added overhead `h`
  yields speedup ceiling `1 / (1 − f + f/r + h)`:
  - At `f = 97/100`, `r = 40`, `h = 2/100`: denominator `3/100 + 97/4000 + 2/100 = 297/4000 = 0.07425`,
    reciprocal `4000/297 ≈ 13.468…` (`13.47`).
  - At `f = 85/100`, `r → ∞`, `h = 0`: `1 / (1 − 85/100) = 20/3 ≈ 6.666… < 10`.
  - With the unremovable share `u = 1 − f + h`, ten-fold is out of reach for every finite `r` when `u ≥ 1/10`.
    At `u = 1/10` exactly (`f = 23/25`, `h = 1/50`) the ceiling is `1 / (1/10 + f/r) < 10` for finite `r`
    and equals `10` only in the limit `r → ∞`.

- **`KA-015` (pruning trivial failures, §2.2):** Eliminating `16%` degenerate candidates reduces trainings by at most
  `1 / (1 − 16/100) = 100/84 = 25/21 ≈ 1.1904…` (`1.19×`).

- **`KA-016` (paired tier correction, §2.4):** In the limit of free fast-tier samples with tier correlation `ρ`,
  a control variate with the optimal coefficient `β = ρ·σ_Y/σ_X` yields gain `1 / (1 − ρ²)`:
  - `ρ = 7/10`: `1 / (51/100) = 100/51 ≈ 1.9607…` (`1.96×`, printed `2×`).
  - `ρ = 82/100`: `1 / (819/2500) = 2500/819 ≈ 3.0525…` (`3.05×`, printed `3×`).
  - `ρ = 95/100`: `1 / (39/400) = 400/39 ≈ 10.2564…` (`10.26×`, printed `10×`).
  - Plain differencing (`β = 1`) at equal variances gains `1 / (2·(1 − ρ))` instead: `5/3 ≈ 1.67×`, `25/9 ≈ 2.78×`
    and `10×` at the same three correlations, and it loses samples (`< 1×`) for `ρ < 1/2`.

## Obligation status

- **2026-12-19 (`N00-33`):** Registered mutation controls `NC-0665` (`KA-009`, `nc-0665`), `NC-0667` (`KA-011`, `nc-0667`), `NC-0668` (`KA-012`, `nc-0668`), `NC-0669` (`KA-013`, `nc-0669`), `NC-0670` (`KA-015`, `nc-0670`), and `NC-0671` (`KA-016`, `nc-0671`) against `GATE-TENFOLD-09` and `GATE-GAUNT-02`, closing all thesis control obligations.
- `KA-014` states a negative control that has no `NC` record yet. The refusal it names is tested as a refusal
  (`thesis_arithmetic`, `compendium_d9`: `compose` rejects a speedup measured on work already removed); no
  mutation removes that refusal.

## Ten-Fold Harness Alias (`KA-1006`, `same_as = "KA-009"`)

- **`KA-1006`** (`N39-KA`, `§39.17`, owner `GATE-TENFOLD-03`, `same_as = "KA-009"`): reuses the `KA-009` completion cap derivation (`q = 12%` caps `R` at `25/3 ≈ 8.33`); tolerance is **rule 1 of N38b-27** (exact rational `25/3`).
