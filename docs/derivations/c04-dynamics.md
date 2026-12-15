+++
rows = ["KA-047", "KA-048", "KA-049", "KA-050", "KA-051"]
pending = "SPEC-C-04"
+++

# Momentum, point velocities and port reduction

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
