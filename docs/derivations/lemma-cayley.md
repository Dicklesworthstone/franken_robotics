+++
[[row]]
id = "KA-211"
carrier = "N12-33, CARD-T-01"
tests = [
  "frob-lie::laws_c05::s1_cayley_orthogonal_exact",
]
+++

# KA-211 · Cayley rotation

Write A = I − Ω/2 and B = I + Ω/2. Skew symmetry gives Aᵀ = B and
Bᵀ = A. The two factors commute and have the same nonzero determinant.
Thus R = A⁻¹B satisfies RᵀR = I and det R = 1. For Ω₁₂ = −2, Ω₂₁ = 2
and all other entries zero, R takes the first basis vector to the second.

The host law checks the identity. N12-33 owes its offline certificate
and a replay with a changed coefficient.
