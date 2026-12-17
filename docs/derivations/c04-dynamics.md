+++
[[row]]
id = "KA-047"
carrier = "SPEC-C-04"
tests = ["frob-dyn::laws_c04::s4_ballistic", "frob-dyn::laws_c04::s5_angular_impulse"]

[[row]]
id = "KA-048"
carrier = "SPEC-C-04"
tests = ["frob-dyn::laws_c04::s2_kinetic_energy", "frob-dyn::laws_c04::s3_skew"]

[[row]]
id = "KA-049"
carrier = "SPEC-C-04"
tests = ["frob-dyn::laws_c04::s6_two_link_fixture"]

[[row]]
id = "KA-050"
carrier = "SPEC-C-04"
tests = ["frob-dyn::laws_c04::s6_point_column"]

[[row]]
id = "KA-051"
carrier = "SPEC-C-04"
tests = ["frob-dyn::laws_c04::s7_limb_packet_psd"]

[[row]]
id = "KA-228"
carrier = "BD-047"
tests = ["frob-lie::planar_2r_torques_and_power (BD-047)", "frob-lie::planar_2r_lower_rows_shortcut_is_wrong (BD-047)"]
+++

# Momentum, point velocities and port reduction

**TARGET**

- KA-047 budgets 10⁻¹² for the discrete parabola and 10⁻⁹ for accumulated impulse. An omitted parent reaction survives the cancellation of internal forces.
- KA-048 checks skew symmetry exactly on rational inputs and to 10⁻¹⁰ relative after binary64 transforms. Replacing C by Ṁ leaves a symmetric term.
- KA-049 uses one expression graph. D1 requires equal bits, while D3 permits four ULPs for the evaluated point columns. The power pairing independently checks the moment arm.

These are the N10-KA1 reference values. SPEC-C-04 owns the executable checks.

For KA-047, summing the link equations about one fixed origin cancels
internal action and reaction. The remaining angular impulse equals the
change of total angular momentum. In uniform gravity the torque about
the centre of mass vanishes, and constant acceleration gives the
integrator's discrete parabola. For velocity-first Euler the displacement
at step n is nhv₀ + n(n+1)h²g/2. Dropping a reaction breaks the sum.

For KA-048 sum the transformed link energies. With body Jacobians Jᵢ
the pullback M = Σ Jᵢᵀ Iᵢ Jᵢ gives twice the kinetic energy vᵀ M v.
For the Christoffel convention,
2Cᵢⱼ = Σₖ (∂ₖMᵢⱼ + ∂ⱼMᵢₖ − ∂ᵢMⱼₖ)vₖ.
Interchanging i and j cancels the last two terms in the symmetric
sum, giving C + Cᵀ = Ṁ.

For KA-049 the two vectors from the revolute axes to the tip are
(2/5, 3/10) and (0, 3/10) m. Rotating each by a quarter turn gives the
columns (−3/10, 2/5) and (−3/10, 0). Pairing with (10, 0) N gives
(−3, −3) N m. At rates (1/5, −1/10) the tip velocity is
(−3/100, 2/25) m/s. Either pairing gives −3/10 W.

KA-050 follows from the scalar triple product
F·(v + ω × p) = v·F + ω·(p × F). The bottom block alone misses the
second term. For KA-051, with unit inertia and s the first basis vector,
elimination gives I − ssᵀ. This annihilates s and preserves its
orthogonal complement, hence the five unit eigenvalues and one zero.
