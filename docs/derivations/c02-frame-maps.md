+++
[[row]]
id = "KA-040"
tests = ["frob-lie::laws_c02::s1_ad_functor_exact", "frob-lie::laws_c02::s1_ad_functor_float", "frob-lie::laws_c02::s1_coadjoint_is_inverse_transpose"]
carrier = "SPEC-C-02"

[[row]]
id = "KA-041"
tests = ["frob-lie::laws_c02::s2_pairing_invariant", "frob-lie::laws_c02::planar_two_link", "frob-lie::laws_c02::moving_body_energy"]
carrier = "SPEC-C-02"

[[row]]
id = "KA-042"
tests = ["frob-lie::laws_c02::s6_chart_loop"]
carrier = "SPEC-C-02"
+++

# Changing the origin of a motion and a load

**TARGET**

- KA-040 checks composition over rationals first. The 64 ULP binary64 and 16 ULP binary32 allowances cover rounding in the two evaluation orders.
- KA-041 applies the same budgets to power after dual transport. A nonzero offset exposes use of the motion map on both factors.
- KA-042 allows 128 scaled ULPs for the two chart transitions. Removing the 0.001 rad margin admits an ill-conditioned derivative even when the endpoint poses agree.

For the host fixture let g translate by (1,0,0), and let h use quaternion
(½,½,½,½) and translation (0,2,1). Its rotation cycles the basis axes.
Write ξ = (0,1,2,3,4,5) in angular-first order and apply a unit force
along z at the local origin. All numbers in this example are exact.

## KA-040

With g = (R,p) and h = (S,q), applying both adjoints gives angular
part RSω and linear part RSv + R(q × Sω) + p × RSω. Rotations preserve
cross products, so the last two terms sum to (Rq + p) × RSω. These are
exactly the translation and rotation of gh. The fixture has
Ad_h ξ = (2,0,1,7,5,0) and Ad_g Ad_h ξ = (2,0,1,7,4,0).
Reversing each action reverses composition order for noncommuting frames.

Independently, choose integer triples u and p with components from −4
through 4. Form the rotation from the rational quaternion ratio (3,u).
The normalization cancels in the rotation matrix. Its denominator is
d = 9 + u·u and the numerator is (9 − u·u)I + 2uuᵀ + 6û.
Store p with the same denominator. Each action then has denominator d².
On a composition the common denominator is (d₁d₂)². For a push and
pull on the same arrow it is d⁴. Comparing integer numerators on all six
basis columns detects a transposition even where two wrong routines
would invert one another.

## KA-041

Let Ω = Rω and F = Rf. The two origin-dependent terms in the pairing
are (p × F)·Ω and F·(p × Ω). Their sum vanishes by the alternating
scalar triple product. In the host case the torque becomes (0,−1,0)
and the linear velocity becomes (3,2,6). The power is −1 + 6 = 5 W.
Moving the force with the motion map drops the torque and gives 6 W.
Applying this identity to momentum gives invariance of twice the kinetic
energy when the inertia and reference point are transported together.

The two planar joint-to-tool offsets are (0.4,0.3,0) and (0,0.3,0) m.
Crossing either with (10,0,0) N gives a z moment of −3 N·m.
Their weighted sum at rates 0.2 and −0.1 rad/s is −0.3 W.
Independently the two velocity columns have x component −0.3 m/rad,
so the moving tool also receives −0.3 W.

For the generator, use R(t) = (I + tω̂/2)(I − tω̂/2)⁻¹ and p(t) = tv.
At zero the two factors contribute ω̂/2 each. Differentiating the
pushforward gives (ω × π + v × ℓ, ω × ℓ) = −ad*_ξ μ.

## Floating sample and error budget

Read both poses and all three six-vectors from the 1,000 PO-MARROW-01
records, checking their BLAKE3 digest. The first 64 are boundary records.
For index i, pair pose g in row i mod 1000 with h in row
(i + floor(i/1000)) mod 1000. After the first sweep use independent
seeded six-vectors. Replace the first two rotations of the next sweep
with near-identity inputs at the normal limits of each precision.

The measured scaled error is |lhs − rhs| divided by machine epsilon
times max(scale, |lhs|, |rhs|). Write X, Y and W for the respective
infinity norms of the two twists and the load, floored at one. Let
P and Q denote the translation infinity norms. These input scales keep
roundoff at a cancellation comparable to the operands being contracted.

| Operation | Scale |
|---|---|
| Composition | (1 + P + Q) X |
| Transpose after push | (1 + P) W |
| Bracket transport | (1 + P) X Y |
| Power | (1 + P) X W |
| Algebra dual | X Y W |
| Parity bracket and pairing | X Y and X W |

GATE-MARROW-01 sets targets of 64 and 16 scaled ulp for double and
single precision respectively. The rational model requires equality.

## KA-042

A chart based at b takes log(b⁻¹g) and returns b exp(log(b⁻¹g)).
The absolute value of the corresponding quaternion component is
cos(θ/2). Select the largest two components, then visit the first,
second and first chart. Compare the two rotation matrices and the
translated origin against their inputs. Antipodal lifts must agree.
The rotation scale is one and the translation scale is max(1, ‖p‖₂).
The loop budget is 128 double-precision ulp at those scales.

The transition margin is 0.001 rad. A scalar quaternion component of
0.00025 gives distance 2 asin(0.00025) inside the margin. A magnitude
of 0.00051 lies just outside. The inner probe must return FROB-REF-213
with the original pose and a usable alternative chart.
