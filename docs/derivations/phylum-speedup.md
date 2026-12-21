+++
[[row]]
id = "KA-373"
carrier = "BD-356, N17a-11, N17a-13"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_bounds"]

[[row]]
id = "KA-374"
carrier = "N21c-16, N21c-17, N17a-16"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_bounds"]
+++

# Speedup ceilings

For KA-373 normalize elapsed time to one. Improving fraction f by factor r leaves 1 − f + f/r plus overhead h. Inverting the remaining cost gives a ceiling. The four triples (0.85, ∞, 0), (0.97, 40, 0.02), (0.15, 4, 0.02), (0.35, 4, 0.02) leave 0.15, 0.07425, 0.9075, 0.7575 respectively. Their reciprocals round to 6.67, 13.47, 1.102 and 1.320. Count surviving work once. With 100 jobs of ten seconds and ten survivors taking five seconds each, the speedup is 1000/50 = 20. Multiplying a separate whole-population speedup by ten would count pruned work twice.

For KA-374 use the §17.9 trace inputs, 53 ns of recursion in a 262 ns step. Removing that work gives 262/(262 − 53) = 262/209 ≈ 1.2536. Halving it gives 524/471 ≈ 1.1125. For recursion share s = 0.16 in the manipulation scene, removal gives 1/(1 − s) = 25/21 ≈ 1.190. Replacing the reciprocal with 1 + s misses the higher powers. The inputs require a primary-source reread before gate use. Only the arithmetic is checked here.
