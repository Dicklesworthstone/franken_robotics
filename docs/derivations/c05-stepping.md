+++
[[row]]
id = "KA-052"
tests = ["frob-lie::laws_c05::s1_cayley_orthogonal_exact", "frob-lie::laws_c05::s2_se3_cayley_group", "frob-lie::laws_c05::s3_quaternion_norm", "frob-lie::laws_c05::s7_cayley_angle", "frob-lie::laws_c05::s8_admission_bound"]
carrier = "SPEC-C-05"

[[row]]
id = "KA-053"
tests = ["frob-lie::laws_c05::s9_membership_residual"]
carrier = "SPEC-C-05"

[[row]]
id = "KA-054"
tests = ["frob-lie::laws_c05::s10_free_flight", "frob-lie::laws_c05::flight_controls_discriminate"]
carrier = "SPEC-C-05"
+++

# A rotation step and its independent checks

**TARGET**

- KA-053 measures the normalized residual in ULPs at one. Without normalization the separate 8u√N bound tracks accumulated rounding. Applying the four-ULP limit to that trajectory exposes omission of normalization.
- KA-054 checks momentum at 10⁻¹² relative and order within 0.1 of two. Step halving distinguishes a sign error in the differential from bounded energy oscillation.

## KA-052

Write the half-angle vector as w/n with n positive. Put W = [w]×,
D = n² + w·w. Since W² = wwᵀ − (w·w)I, the rotation numerator is
D I + 2n W + 2 W². The translation numerator is
(n² I + n W + wwᵀ)v. Multiplying the two numerators by n I − W gives
D(n I + W) and D n v respectively. The integer tests also check the
rotation determinant against D³, so a reflection cannot pass.

For w = (0,0,1), n = 1, v = (1,0,0), the first two columns of the
rotation are e₂ and −e₁. The translation is (1,1,0)/2. At n = 10,
cosine and sine are 99/101 and 20/101. The ratio sin/(1 + cos)
is 1/10. Adding the tangent to an identity quaternion gives squared
norm 1 + θ²/4 before projection, even though normalizing it can
produce the same final quaternion.

The stored squared bound is 5764607523034235/2⁵⁷. The sum of the
squares of 23595, 81338 and 107374149 is 11529215046068470.
Dividing these coordinates by 2²⁹ gives an exact tie. Expressing
them in units of 2⁻⁵⁵ permits integer perturbations either side.
At angular speed 2 and step 1, the stored duration 1/10 rounds up,
so ten substeps miss the bound by a fraction of an ulp. Eleven pass.
At 0.61 the minimal count is four.

## KA-053

For a half-step vector p and n = √(1 + p·p), the scalar of the
increment minus one is −(p·p)/(n(1+n)). This avoids subtracting
nearly equal numbers. Evolve two copies by q + q(c − 1) using the
same input, then divide just one copy by its norm. Compare individual
products to the library quaternion multiplication. With ε the spacing
at one, u = ε/2, hence the unprojected bound is 4ε√N. The projected
bound is 4ε at every step.

## KA-054

With I = diag(1,2,3) and zero translation, the discrete Legendre
relation is π = Iω + (h/2)ω × Iω + (h²/4)ω(ω·Iω). The drift rotates
π by the transpose of the increment, so R₊π₊ = Rπ for any chosen
increment on the group. In particular a sign error in the solve can
preserve spatial momentum. Energy and time reversal supply separate
tests of the solve.

All four endpoint comparisons use one second of physical time. If
the leading global error is A h², consecutive endpoint distances
have ratio four. The estimated order is the base-two logarithm of
that ratio. The longer run uses one million steps of 2 ms. See
C-05 §5 for the energy and drift tests.
