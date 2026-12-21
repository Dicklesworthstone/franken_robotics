+++
[[row]]
id = "KA-220"
carrier = "N12-33"
tests = [
  "frob-lie::laws_c05::s1_cayley_orthogonal_exact",
  "frob-cert::poly_identity::cli_replays_quaternion_identity_and_rejects_its_hash_consistent_mutant",
  "frob-cert::rigid_cards::t04_adjoint_composition_and_dual_with_four_falsifiers",
]
+++

# KA-220 · Three kernel certificates

For T-01 use the commuting transpose factors in KA-211. For T-03,
(qc)·conj(qc) = q(c·conj(c))conj(q) = ‖c‖²‖q‖². For T-04, conjugation
by gh composes conjugation by h then g. Differentiation gives
Ad(gh) = Ad(g)Ad(h). Preserving the wrench and twist pairing forces
the dual action to be Ad(g)⁻ᵀ.

N12-33 requires all three offline replays. A changed polynomial
coefficient must fail independently of the enclosing digest.
