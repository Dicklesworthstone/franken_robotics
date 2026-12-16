+++

[[row]]
id = "KA-193"
tests = ["frob-lie::wrench_pushforward_moment_arm (BD-010)", "frob-lie::planar_2r_torques_and_power (BD-047)"]
carrier = "BD-010, BD-047"

[[row]]
id = "KA-194"
tests = ["frob-lie::s1_ad_functor_exact (BD-047)", "frob-lie::s2_pairing_invariant (BD-047)"]
carrier = "BD-047"
+++

# Frame maps and the moment arm

The twist map sends (ω,v) to (Rω,Rv + p × Rω). Multiplication gives the translation p + Rq of the composed transform. Power invariance requires the inverse transpose on loads, giving (Rτ + p × Rf,Rf). The two mixed terms in power cancel by antisymmetry, so the transpose takes the load back.

For KA-193 take p = eₓ and f = e_z. The added moment is −e_y. Using the twist map would give zero. KA-194 also requires a type error at the API boundary. The rational identities impose no floating residual tolerance, which stays with BD-047.
