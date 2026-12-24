+++
pilot = "PILOT-PT-01"

[[row]]
id = "KA-019"
tests = ["ka_part0_8::stance_rows_recompute (N00-KA)", "stance_inner_set_bundle (NS-13)", "stance_verify_offline (BD-130)"]
carrier = "NS-13, BD-130"
owing = "N00p1-13"

[[row]]
id = "KA-020"
tests = ["ka_part0_8::stance_rows_recompute (N00-KA)", "stance_exclusion_dual_witness (NS-13)", "stance_exclusion_verify_offline (BD-130)"]
carrier = "NS-13, BD-130"
owing = "N00p1-13"

[[row]]
id = "KA-021"
tests = ["ka_part0_8::stance_rows_recompute (N00-KA)", "stance_quarter_meter_allocation (NS-13)"]
carrier = "NS-13"
owing = "N00p1-13"

[[row]]
id = "KA-022"
tests = ["ka_part0_8::stance_rows_recompute (N00-KA)", "stance_passive_spring_revalidate (NS-13)"]
carrier = "NS-13"

[[row]]
id = "KA-033"
tests = ["ka_doctrine::ka033_hand_optimum (N09-KA)", "pilots::stance::tests::stance_boundary_is_3_over_14 (BD-042)"]
carrier = "N09-KA, BD-042"

[[row]]
id = "KA-157"
tests = ["frob-mission::laws_c32::ka_157_stance_boundary", "frob-conformance::ka_constructions_part3::ka3_stance_witnesses"]
carrier = "SPEC-C-32, BD-042"

[[row]]
id = "KA-158"
tests = ["frob-mission::laws_c32::ka_158_dual_witness", "frob-conformance::ka_constructions_part3::ka3_stance_witnesses"]
carrier = "SPEC-C-32, BD-042"

[[row]]
id = "KA-159"
tests = ["frob-mission::laws_c32::ka_159_authority", "frob-conformance::ka_constructions_part3::ka3_stance_witnesses"]
carrier = "SPEC-C-32, BD-042"

[[row]]
id = "KA-160"
tests = ["frob-mission::laws_c32::ka_160_support_torque_sign", "frob-conformance::ka_constructions_part3::ka3_stance_witnesses"]
carrier = "SPEC-C-32, BD-042"

[[row]]
id = "bd042-ka-157"
tests = ["pilots::stance::tests::stance_boundary_is_3_over_14 (BD-042)", "pilots::stance::tests::stance_vertex_witnesses (BD-042)", "pilots::stance::tests::stance_mutation_swapped_foot_order (BD-042)"]
carrier = "BD-042, BD-130"

[[row]]
id = "bd042-ka-158"
tests = ["pilots::stance::tests::stance_dual_excludes_b_one_fifth (BD-042)", "pilots::stance::tests::stance_mutation_perturbed_multiplier (BD-042)"]
carrier = "BD-042, BD-130"

[[row]]
id = "bd042-ka-159"
tests = ["pilots::stance::tests::stance_active_midpoint_155_135_105_5 (BD-042)", "pilots::stance::tests::stance_passive_springs_175_115_85_25 (BD-042)"]
carrier = "BD-042, BD-130"

[[row]]
id = "bd042-ka-160"
tests = ["pilots::stance::tests::stance_support_torque_sign (BD-042)", "pilots::stance::tests::stance_mutation_moment_as_torque (BD-042)"]
carrier = "BD-042, BD-130"

[[row]]
id = "bd042-ka-624"
tests = ["pilots::stance::tests::stance_boundary_is_3_over_14 (BD-042)", "pilots::stance::tests::stance_vertex_witnesses (BD-042)", "pilots::stance::tests::stance_dual_excludes_b_one_fifth (BD-042)"]
carrier = "BD-042, BD-130"

[[row]]
id = "bd042-ka-625"
tests = ["pilots::stance::tests::stance_grid_counts (BD-042)", "pilots::stance::tests::stance_weak_screen_false_accepts_1596 (BD-042)"]
carrier = "BD-042, N25c-12"

[[row]]
id = "bd042-ka-626"
tests = ["pilots::stance::tests::stance_passive_springs_175_115_85_25 (BD-042)", "pilots::stance::tests::stance_active_midpoint_155_135_105_5 (BD-042)"]
carrier = "BD-042, BD-130"

[[row]]
id = "bd042-ka-658"
tests = ["pilots::stance::tests::stance_grid_classifiers_agree (BD-042)", "pilots::stance::tests::stance_feasible_iff_interval_nonempty (BD-042)"]
carrier = "BD-042, N25c-12"

[[row]]
id = "KA-207"
carrier = "BD-132, N12-34"
tests = [
  "frob-cert::lp_primal::exact_stance_vertices_accept_with_recomputed_quantities",
  "frob-cert::lp_primal::port_order_is_bound_and_swapped_coordinates_break_the_moments",
  "frob-cert::lp_primal::force_floors_and_capacities_are_query_bound_and_enforced",
  "frob-cert::lp_primal::passive_authority_is_never_inferred_from_active_force_witnesses",
  "frob-cert::lp_primal::first_moment_is_not_a_torque_and_metadata_is_not_ignored",
]

[[row]]
id = "KA-208"
carrier = "BD-132, N12-34"
tests = [
  "frob-cert::lp_farkas::ka208_accepts_with_exact_independently_recomputed_support",
  "frob-cert::lp_farkas::equality_perturbed_and_zero_duals_reject_despite_consistent_hashes",
]
+++

# North-Star Static-Stance Family (`stance-family`, KA-019 to KA-022)

- **Authority:** §7 `NS-13`, Appendix M.5, `N00-KA`.

KA-157 through KA-160 use the same geometry as the BD-042 pilot rows.
The §12.4 certificate mutations exercise foot order, the force floor,
authority and torque sign. The perturbed multiplier in §12.7 tests the
dual witness. The numbered cases retain their own control obligations.

## Problem geometry and equilibrium equations (DESIGN arithmetic)

Four point feet lie at `(+a, +b)`, `(+a, −b)`, `(−a, +b)`, `(−a, −b)` with `a = 1/3 m` and free
half-width `b > 0`. Total vertical load is `W = 400 N`; the centre of mass ranges over the rectangle
`[−0.150, +0.150] m × [−0.075, +0.075] m` (worst-case corner `(x_c, y_c) = (3/20, 3/40) m`).
Each foot's commanded normal force is bounded by `0 ≤ f_i ≤ 160 N`.

Static equilibrium at the worst-case corner `(3/20, 3/40) m`:
1. Vertical force: `f_1 + f_2 + f_3 + f_4 = 400`
2. Pitch moment: `a·(f_1 + f_2 − f_3 − f_4) = 400·(3/20) = 60` ⇒ `f_1 + f_2 − f_3 − f_4 = 180`
   ⇒ `f_1 + f_2 = 290`, `f_3 + f_4 = 110`.
3. Roll moment: `b·(f_1 − f_2 + f_3 − f_4) = 400·(3/40) = 30` ⇒ `f_1 − f_2 + f_3 − f_4 = 30/b`
   ⇒ `f_1 + f_3 = 200 + 15/b`, `f_2 + f_4 = 200 − 15/b`.

Eliminating `f_2` and `f_3` yields the exact one-parameter family in `f_4`:

```text
f_1 = 90 + 15/b + f_4
f_2 = 200 − 15/b − f_4
f_3 = 110 − f_4
f_4 = f_4
```

## Exact truths (`KA-019` to `KA-022`)

- **`KA-019` (inner set, `b ≥ 3/14 m`):** Feasibility requires `f_4 ≥ 0` and `f_1 ≤ 160`, i.e.,
  `90 + 15/b ≤ 160` ⇔ `15/b ≤ 70` ⇔ `30/b ≤ 140` ⇔ `b ≥ 3/14 m`.
  At the boundary `b = 3/14 m` (`15/b = 70`), `f_4 = 0` is forced, giving the unique witness
  `(160, 130, 110, 0) N` with zero reserve on two box constraints (`f_1 = 160`, `f_4 = 0`).
- **`KA-033` (robust comparator).** Reflecting the load across either axis permutes the same four
  forces. Each corner alone forces the same bound, so dropping one cannot detect the error.
  The lifted program gives each corner its own force variables and shares `1/b`. Projecting them
  out gives `1/b ≤ 14/3`. The pilot reports one solve per formulation and exactly `3/14 m`
  for both. The nominal control keeps only the centre load, where four equal `100 N` forces
  balance at every positive width. It has no positive minimum. The G2 check verifies the bound
  and witnesses. BD-042 owns the pilot rerun. Both rationals and solve counts allow zero error.
- **`KA-020` (exclusion, `b < 3/14 m`):** For any `b < 3/14 m`, `f_1 = 90 + 15/b + f_4 ≥ 90 + 15/b > 160`,
  certified by the LP dual vector witnessing `f_1 − f_4 = 90 + 15/b`. At `b = 0.20 m = 1/5 m`,
  `min max_i f_i = 90 + 75 = 165 N > 160 N`.
- **`KA-021` (commanded allocation at `b = 1/4 m`):** At `b = 1/4 m` (`15/b = 60`), choosing `f_4 = 5 N`
  yields the interior witness `(155, 135, 105, 5) N`, satisfying all three equilibrium equations and
  `0 ≤ f_i ≤ 160 N` with `5 N` reserve.
- **`KA-022` (passive equal-spring amendment at `b = 1/4 m`):** Four identical linear springs under a rigid
  deck produce the affine load distribution
  `f(x_i, y_i) = W/4 + (P_x / (4 a²)) x_i + (P_y / (4 b²)) y_i = 100 ± 45 ± 30 N`, where
  `(P_x, P_y) = (W·x_c, W·y_c) = (60, 30) N·m` are first moments of the load. The support torque with `+z` up is
  `(τ_x, τ_y) = (P_y, −P_x)` (`KA-160`), so a torque must not be put in their place. The formula gives
  `(175, 115, 85, 25) N`. Because `175 N > 160 N`, `result.revalidate` withdraws the earlier inner set.

## Obligation status

- `KA-019`, `KA-020`, `KA-021` have `control = none stated`; `N00p1-13` supplies their controls at M1.
