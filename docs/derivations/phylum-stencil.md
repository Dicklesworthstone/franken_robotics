+++
[[row]]
id = "KA-383"
carrier = "BD-353"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_stencil"]

[[row]]
id = "KA-384"
carrier = "BD-353"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_stencil"]
+++

# Paired stencil

KA-383 has p = 20 parameters and S = 64 seeds. Enumerate one centre and two signs per parameter. Each seed has 1 + 2p = 41 worlds, so S(1 + 2p) = 2624. Losing the centres gives 2560. For KA-384 the random address is a function of seed and draw identity only. Every perturbation of a seed must therefore map to the same address for a given draw. Adding the stencil index creates 41 distinct addresses instead of one.
