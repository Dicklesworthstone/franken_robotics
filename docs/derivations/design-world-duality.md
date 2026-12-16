+++
[[row]]
id = "KA-107"
carrier = "SPEC-C-18, N10b-06"
tests = ["frob-conformance::laws_c18_duality::s6_galois_exhaustive", "frob-conformance::laws_c18_duality::s7_closure_identities"]
+++

# Designs and worlds

Write R(x,v) for success of loop x in world v. Both V ⊆ X↑ and X ⊆ V↓
expand to ∀x ∈ X, ∀v ∈ V, R(x,v).

KA-107 TARGET (N10b-06). With one world and two loops, only one of
which succeeds, an existential upward map includes that world while
the downward map excludes the failing loop. The equivalence breaks.
