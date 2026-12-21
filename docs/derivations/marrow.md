+++
[[row]]
id = "KA-229"
carrier = "BD-010, BD-011"
tests = ["frob-lie::coad_components (BD-010)", "frob-lie::free_body_coad_known_answer (BD-011)"]

[[row]]
id = "KA-231"
carrier = "N13-14, N13-23, BD-325"
tests = ["frob-algebra::frobenius_schur_indicators (N13-14)", "frob-algebra::membership_c3_vs_d3 (N13-23)", "frob-algebra::c3_antisymmetric_circulant_representable (BD-325)"]

[[row]]
id = "KA-232"
carrier = "N13-14, BD-325"
tests = ["frob-algebra::formula_equals_reynolds_rank_random (N13-14)", "frob-algebra::c2xc2_regular_64_params_16384 (BD-325)"]

[[row]]
id = "KA-233"
carrier = "N13-17, BD-049"
tests = ["frob-algebra::burnside_d6_k10_86185 (N13-17)", "frob-algebra::burnside_d6_k10 (BD-049)"]

[[row]]
id = "KA-234"
carrier = "N13-17"
tests = ["frob-algebra::burnside_sagittal_k10_500500 (N13-17)"]

[[row]]
id = "KA-235"
carrier = "N13-17"
tests = ["frob-algebra::contact_strata_27_and_45 (N13-17)", "frob-algebra::one_foot_transitions_162_324 (N13-17)"]

[[row]]
id = "KA-236"
carrier = "N13-10, BD-182"
tests = ["frob-lie::f32_03_04_05_exact_sign (N13-10)", "frob-kernels::plain_kernel_shows_errors (BD-182)"]

[[row]]
id = "KA-237"
carrier = "BD-011, BD-012"
tests = ["frob-lie::cayley_step_angle (BD-011)", "frob-lie::planar_cayley_angle (BD-012)"]

[[row]]
id = "KA-239"
carrier = "BD-010, BD-012, BD-045, N13-18, N13-19"
tests = ["frob-lie::generic_matches_fsga (BD-010)", "frob-lie::from_angle_roundtrip (BD-012)", "frob-lie::extended_pose_n1_matches_se3 (BD-045)", "frob-conformance::mutation_matrix_complete (N13-18)", "frob-conformance::law_table_is_total (N13-19)", "scripts/e2e/marrow_laws.sh (N13-19)"]

[[row]]
id = "KA-240"
carrier = "BD-011, BD-045"
tests = ["frob-lie::small_angle_arms_agree (BD-011)", "frob-lie::cay_on_group_exact (BD-011)", "frob-lie::se2_laws_retraction (BD-045)"]

[[row]]
id = "KA-241"
carrier = "BD-011, BD-045"
tests = ["frob-lie::chart_cut_refusal_and_cover (BD-011)", "frob-lie::se2_laws_round_trip (BD-045)"]

[[row]]
id = "KA-242"
carrier = "BD-011"
tests = ["frob-lie::generator_of_group_coadjoint_is_minus_coad (BD-011)", "frob-lie::s1_ad_functor_exact (BD-011)"]

[[row]]
id = "KA-243"
carrier = "BD-011, BD-047"
tests = ["frob-lie::coad_dual_identity_18_variables (BD-011)", "frob-lie::generator_of_group_coadjoint_is_minus_coad (BD-011)", "frob-lie::pushforward_pullback_inverse (BD-047)"]

[[row]]
id = "KA-244"
carrier = "BD-047"
tests = ["frob-lie::pairing_invariant (BD-047)"]

[[row]]
id = "KA-245"
carrier = "BD-011"
tests = ["frob-lie::free_body_coad_known_answer (BD-011)", "frob-lie::euler_poincare_world_velocity_constant (BD-011)"]

[[row]]
id = "KA-246"
carrier = "BD-011, BD-045"
tests = ["frob-lie::dexp_matches_duals (BD-011)", "frob-lie::dcay_matches_duals (BD-011)", "frob-lie::se2_laws_jacobians (BD-045)"]

[[row]]
id = "KA-247"
carrier = "BD-046"
tests = ["frob-lie::closed_map_stays_in_span (BD-046)", "frob-lie::bch_second_order_sign (BD-046)"]

[[row]]
id = "KA-248"
carrier = "N13-02"
tests = ["frob-lie::mirror_twice_identity (N13-02)", "frob-lie::parity_map_preserves_pairing_and_bracket (N13-02)", "frob-lie::mirrored_revolute_keeps_coordinate (N13-02)"]

[[row]]
id = "KA-249"
carrier = "BD-048"
tests = ["frob-algebra::representations_law_exact (BD-048)", "frob-algebra::character_self_certification_exact (BD-048)"]

[[row]]
id = "KA-250"
carrier = "N13-16"
tests = ["frob-algebra::nested_groups_law_random (N13-16)", "frob-algebra::undeclared_term_excludes (N13-16)"]

[[row]]
id = "KA-251"
carrier = "N13-14, BD-325"
tests = ["frob-algebra::formula_equals_reynolds_rank_random (N13-14)", "frob-algebra::blocks_equal_reynolds_image_random (BD-325)"]

[[row]]
id = "KA-252"
carrier = "N13-17"
tests = ["frob-algebra::orbits_law_bruteforce_all_small_cases (N13-17)"]

[[row]]
id = "KA-253"
carrier = "N13-10, N13-11, BD-182"
tests = ["frob-lie::guarded_agrees_with_exact_adversarial (N13-10)", "frob-lie::limit_predicate_adversarial_exact (N13-11)", "frob-kernels::conformance_kernel_shares_predicate_body (BD-182)"]

[[row]]
id = "KA-254"
carrier = "N13-05"
tests = ["frob-lie::curvature_sign_so3_constant (N13-05)", "frob-lie::curvature_se2_constant (N13-05)"]

[[row]]
id = "KA-255"
carrier = "N13-19, BD-050, BD-154"
tests = ["frob-conformance::law_table_is_total (N13-19)", "frob-algebra::soc_projection_known_values (BD-050)", "frob-contact::cone4_is_linear_image_of_soc (BD-154)", "frob-contact::cone4_projection_identities (BD-154)"]

[[row]]
id = "KA-256"
carrier = "BD-010"
tests = ["frob-lie::po_marrow_01_bit_parity (BD-010)"]

[[row]]
id = "KA-257"
carrier = "BD-012"
tests = ["frob-lie::po_marrow_03_turn_counter_1e9 (BD-012)"]

[[row]]
id = "KA-258"
carrier = "BD-048, N13-20"
tests = ["frob-algebra::character_self_certification_exact (BD-048)", "scripts/e2e/algebra_irreps.sh (N13-20)"]

[[row]]
id = "KA-259"
carrier = "N13-21, N13-22"
tests = ["scripts/e2e/analyze_symmetry.sh (N13-21)", "frob-conformance::planted_cases_agree_with_zoo_variants (N13-22)"]

[[row]]
id = "KA-260"
carrier = "BD-182"
tests = ["frob-kernels::adversarial_generator_within_4_ulp (BD-182)", "frob-kernels::exact_ties_are_exact (BD-182)", "frob-kernels::plain_kernel_shows_errors (BD-182)"]

[[row]]
id = "turn-A"
carrier = "N13-34, N13-36, N13-37"
tests = ["frob-actuate::torsion_spring_energy_and_torque (N13-34)", "scripts/e2e/turn_count.sh (N13-36)", "frob-kernels::spring_kernel_lifted_value_f32 (N13-37)"]

[[row]]
id = "turn-B"
carrier = "N13-35, N13-36, N13-37"
tests = ["frob-dyn::periodic_wheel_bit_identical_without_k (N13-35)", "frob-dyn::periodic_wheel_lifted_law_mutant_caught (N13-35)", "scripts/e2e/turn_count.sh (N13-36)", "frob-kernels::commit_snapshot_digest_cover_all_slabs (N13-37)"]

[[row]]
id = "turn-C"
carrier = "N13-35, N13-37"
tests = ["frob-dyn::snapshot_restore_preserves_k_1e4 (N13-35)", "frob-kernels::teleport_carries_integer_k (N13-37)"]

[[row]]
id = "turn-D"
carrier = "N13-36"
tests = ["scripts/e2e/turn_count.sh (N13-36)"]
+++

# Marrow known answers

The calculations below give reference values. A row still needs its owning
tests, a bound and a registered control before it can count toward a gate.

## Mechanics

KA-229 and KA-245 use body momentum π = Iω = (1,2,0). With body velocity
the equation is π̇ = π × ω = (0,0,−1). Differentiating Rπ gives
R(π̇ + ω × π) = 0. Reversing the sign gives spatial rate 2 along R e₃,
even though either cross product has zero dot product with ω.

For KA-239 multiply (R,p) by (Rᵀ,−Rᵀp). Rotations cancel and the
translation is p − RRᵀp = 0. Using −p produces (1,−1,0) for a quarter
turn about z with p = e₁. The eight Marrow mutations exercise other laws.

For KA-237, KA-240 and KA-241, the unit-complex Cayley multiplier is
(1 + iθ/2)/(1 − iθ/2), of angle 2 atan(θ/2). Replacing θ by −θ inverts
the multiplier and its derivative at zero is i. Inverting the fraction
recovers θ away from the pole. The exponential likewise inverts by
negation and its logarithm requires a chart. The relative Cayley
shortfall is 1 − 2 atan(θ/2)/θ. Rounding this number for display at
0.04 and 0.2 does not settle the floating gate tolerance.

For KA-242 to KA-244, conjugation composes in group order. Write A = Ad_g.
The dual map B satisfies BᵀA = I by invariance of power, hence B = A⁻ᵀ.
Differentiating at the identity gives −adᵀ, while the body equation uses
+adᵀ. For KA-246 differentiate the matrix series term by term and the
Cayley denominator by d(X⁻¹) = −X⁻¹(dX)X⁻¹. The second-order term of
log(exp(x) exp(y)) is [x,y]/2. Its sign catches reversed arguments in
KA-247 even though bracket closure alone is insensitive to the sign.

For KA-248 the identity (Pa) × (Pb) = det(P) P(a × b) makes a revolute
axis axial. Applying the same mirror twice restores both polar and axial
vectors. The two signs in an axial pairing cancel. For KA-254, composing
the four right increments around a small positive loop gives
−∂ᵢ𝔸ⱼ + ∂ⱼ𝔸ᵢ + [𝔸ᵢ,𝔸ⱼ] per unit area. Constant noncommuting columns isolate
the bracket sign.

## Reusable channels and valid symmetries

In KA-231 the first column determines all three columns by rotation.
The constant channel has one real coefficient. On its orthogonal plane
the two choices I and the quarter turn commute with a 120° rotation.
Reflection reverses the latter. Consequently the map
(x₂−x₃,x₃−x₁,x₁−x₂) is legal under C₃ and excluded under D₃.

For KA-249, KA-251 and KA-258 average ρ_out(g) W ρ_in(g)⁻¹ over g.
Multiplication permutes the summands, so the result intertwines. Every
intertwiner is fixed, proving idempotence and equality of the images.
Character orthogonality needs the complex conjugate. Each pair of
matching copies contributes the dimension of its intertwining scalars.
The four real characters of C₂ × C₂ each occur 64 times in KA-232,
giving 4 × 64² = 16,384 weights out of 256².

KA-250 and KA-259 intersect mechanical symmetries with the stabilizers
of the mounted sensors, loads and task. An action must be defined on
each term. A forward sensor rules out a front-back swap and the half
turn that also moves it. Removing the constraints restores the full group.

For KA-233 and KA-234, a permutation with c cycles fixes 10ᶜ labelings.
The six rotations have 6,1,2,3,2,1 cycles. Three vertex reflections have
four cycles and three edge reflections have three. The mean is
1,034,220 / 12 = 86,185. Keeping only the identity and one three-pair
mirror gives (10⁶ + 10³)/2 = 500,500.

For KA-235 and KA-252 every nonidentity leg permutation swaps two pairs,
so fixes 3² of 3⁴ states. The averages are 108/4 = 27 and 90/2 = 45.
There are 81 × 4 × 2 = 648 directed one-foot edits. Each has one changed
foot, moved by every nonidentity permutation. Applying one permutation
to both endpoints therefore gives 162 or 324 transition orbits.

## Boundaries and replay

KA-236, KA-253 and KA-260 scale the stored binary32 inputs by 2²⁵.
Their integer values are 10,066,330, 13,421,773 and 16,777,216. Squaring
and subtracting gives 13,421,773, so the residual is positive despite the
rounded binary32 sum equalling 0.25. For KA-255, projection p onto a
closed convex cone gives ⟨x−p,y−p⟩ ≤ 0 for every y in the cone. Substituting
0 and 2p gives orthogonality. Thus x−p is polar and projecting p fixes it.

KA-256 compares the actual transform bits in the common conventions.
Exchanging coadjoints, exchanging twist halves and reversing bracket
arguments are visible to that fixture. The `ad-inverse` feature in
`frob-lie` replaces the adjoint by its inverse. N38b-05 seeds this
control from KA-256 for the M0 part of GATE-MARROW-01. The three
N13-18 mutations only become available at M1.

KA-257 and the four turn cases use θ = φ + 2πk. With stiffness 1/2, the
energy θ²/4 and torque −θ/2 change by π² and −π between 0 and 2π with
identical poses. A single-turn encoder aliases those histories. Restoring
k preserves the required holding action. A periodic wheel needs only φ.
Evaluating sin(nθ) instead can leak rounding error through large lifted
angles, so the control restores at one million turns and compares every
step of the replay.

What the control gives (`N38b-30`, Marrow rows):
- `KA-239` (`NC-1885`, first control, `frob-lie/group-inverse`): replacing `(Rᵀ, −Rᵀp)` by `(Rᵀ, −p)` gives `g·g⁻¹` translation `(1, −1, 0) m` against `(0, 0, 0) m` for `R = R_z(π/2)`, `p = (1, 0, 0) m`.
- `KA-240` (`NC-1886` owner `BD-011` wrong small-angle arm; `NC-1887` second record): wrong small-angle arm yields `dτ(0) = 0.5 != 1`; Cayley numerator `I + x` in place of `I + x/2` breaks `τ(x)·τ(−x) = e`.
- `KA-241` (`NC-1888` owner `BD-011` wrong chart cut; `NC-1889` second record): wrong chart cut shifts `log` by `−2π`; omitting the factor `2` in `cay⁻¹` returns `x/2 = (0.15, −0.10, 0.05)` against `x = (0.3, −0.2, 0.1)`.
- `KA-246` (`NC-1890` owner `BD-011`/`BD-045` `dcay` sign; `NC-1891` second record): reversed `ω̂` sign in `dcay` reports `−0.4` against `+0.4`; identity `dexp` mismatches dual-number derivative `(0, sin(1), 1−cos(1))` at `‖x‖ = 1`.
- `KA-250` (`NC-1892`, linked `N13-16`): unfiltered `Γ_obs` computed before mounting a fore-facing sensor retains all `4` elements of `C_2 × C_2` instead of the `2` fixing the sensor.
- `KA-255` (`NC-1893` owner `N13-19` non-idempotent projection; `NC-1894` second record): non-idempotent pass fails `P(P(x)) = P(x)`; inscribed-pyramid projection breaks Moreau orthogonality (`⟨P_K(x), P_{K°}(x)⟩ ≠ 0`).
- `KA-257` (`NC-1895` owner `BD-012` turn-counter mutants; `NC-1896` second record): both positive-cos and sine-sign-only wrap detectors miscount turns (`2` against `1`) on a path crossing `0` and `+π`.
