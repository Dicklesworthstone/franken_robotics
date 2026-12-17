+++
[[row]]
id = "KA-043"
carrier = "SPEC-C-03"
tests = ["frob-algebra::laws_c03::s1_roundtrip_exact", "frob-algebra::laws_c03::s2_triangle_violation"]

[[row]]
id = "KA-044"
carrier = "SPEC-C-03"
tests = ["frob-algebra::laws_c03::s3_mass_support_refused"]

[[row]]
id = "KA-045"
carrier = "SPEC-C-03"
tests = ["frob-algebra::laws_c03::s3_mass_support_equality"]

[[row]]
id = "KA-046"
carrier = "SPEC-C-03"
tests = ["frob-algebra::laws_c03::s6_shell_closed_forms", "frob-algebra::laws_c03::s7_solid_enclosure_flagged"]

[[row]]
id = "KA-238"
carrier = "N13-04, BD-051"
tests = ["frob-algebra::laws_c03::s3_mass_support_refused (BD-051)", "frob-model::mass_support_refuses_0_012_of_0_010 (N13-04)"]
+++

# Inertia and enclosing volume

**TARGET**

- KA-043 uses an exact block inverse over rationals and a relative 10⁻¹² budget for the binary64 round trip, which includes cancellation in the trace.
- KA-045 reaches equality at the sphere radius. Dropping the factor ½ incorrectly rejects this realizable shell.
- KA-046 uses exact rational volumes because a rounded 3.45 kg cannot distinguish the specified wall from a nearby thickness.

These are the N10-KA1 reference values. SPEC-C-03 owns the executable checks.

For KA-043 let P have blocks Σ, h, hᵀ and m, where Σ is the second
moment about the origin and h is the first moment. The rotational block
J = tr(Σ)I − Σ determines Σ = tr(J)I/2 − J. The cross blocks of spatial
inertia are [h]× and its transpose, and the linear block is mI. Reading
these blocks back recovers P. For positive m the Schur complement
Σ − hhᵀ/m must be positive definite in the strict interior. Its principal
values are (J₂ + J₃ − J₁)/2 and cyclic permutations for central moments.
A triangle violation therefore gives a negative eigenvalue.

For KA-044 and KA-045 the mean squared distance from the ball centre o
is ‖c − o‖² + tr(J_C)/(2m), with c the mass centre. It cannot exceed
the squared radius. The centred unit mass with J_C = 0.008 I requires
3 × 0.008/2 = 0.012 m². The ball allows only 0.010 m². For an isotropic
shell each moment is (2/3) × 1 × (1/10)² = 1/150 kg m². Its mean
squared distance is exactly 1/100 m², so equality must pass.

For KA-046 the solid mass is 2700 × 0.4 × 0.3 × 0.2 = 64.8 kg.
Subtracting the inner volume removes twice the wall thickness on each
axis. The shell mass is 2700 × (0.024 − 0.395 × 0.295 × 0.195)
= 275967/80000 kg. At three significant figures this is 3.45 kg and
the solid-to-shell ratio is 18.8.
