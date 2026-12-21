+++
[[row]]
id = "KA-224"
carrier = "N12-05"
tests = [
  "frob-conformance::compendium_d6::d6_polarity_twelve_moves_docking",
  "frob-conformance::compendium_d6::d6_nc_polarity_intersect_per_world",
]
+++

# KA-224 · Polarity under perturbation

Recompute the success set before and after each of the twelve moves on
each of docking and stance. An inclusion survives when its certified set
remains inside the new success set. An exclusion survives when it remains
disjoint. Compare each result separately, since equal totals can conceal
two flipped outcomes. N12-05 owes both fixtures.

What the control gives (`N38b-30`, `KA-224`, `NC-1882`, `frob-conformance/nc-1882`): flipping one polarity entry (declaring an inclusion to survive a growing world set) is contradicted by fresh evaluation of the docking fixture.
