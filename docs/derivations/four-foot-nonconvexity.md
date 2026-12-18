+++
[[row]]
id = "KA-101"
carrier = "SPEC-C-17, N10b-04"
tests = ["frob-conformance::laws_c17_rules::r5_midpoint_infeasible"]

[[row]]
id = "KA-627"
carrier = "N25a-08, N25c-10, BD-130, N25a-15, N25d-37"
tests = ["ka_registry_augur::shared_fixture_marks_resolve (N25-KA; equivalent to KA-101)"]
+++

# Four capped normal forces

KA-101 balances the sum W at the origin. If F is the load on the
positive-x pair then (1 − e)F = (1 + e)(W − F), so F = W(1 + e)/2.
The pair can supply 1 N. Both endpoints need 19/20 N. At their
midpoint W = 29/20 and e = 9/20, giving 841/800 N. Convex interpolation
therefore admits an infeasible body.
