+++

[[row]]
id = "KA-191"
tests = ["frob-lie::euler_poincare_world_velocity_constant (BD-011)", "frob-conformance::conv_05_adjoint_coadjoint (N13-01)"]
carrier = "BD-011, N13-01"

[[row]]
id = "KA-192"
tests = ["frob-lie::coad_is_transpose_of_ad (BD-010)", "frob-lie::free_body_coad_known_answer (BD-011)", "frob-conformance::conv_05_adjoint_coadjoint (N13-01)"]
carrier = "BD-010, BD-011, N13-01"
+++

# Free-body transport and duality

Pair the bracket (ω × u, ω × y − u × v) with (π, ℓ). Move each cross product by cyclic invariance of the scalar triple product. The coefficients of u and y are π × ω + ℓ × v and ℓ × ω. This proves KA-192 for arbitrary components over the rationals.

For KA-191 put ℓ = mv, so ℓ × v vanishes. Then Iω̇ = (Iω) × ω and v̇ = v × ω. Differentiating Rv gives R(ω × v + v × ω) = 0. At R = I, ω = (1,1,0), v = (0,0,1), changing the sign gives (2,−2,0). The residual budget for floating arithmetic belongs to the conventions battery.
