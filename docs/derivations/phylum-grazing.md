+++
[[row]]
id = "KA-382"
carrier = "BD-353"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_stencil"]
+++

# Grazing contact

For KA-382 index both worlds by the same step n and record their active contact sets A⁺ₙ and A⁻ₙ. Stop at min{n : A⁺ₙ ≠ A⁻ₙ}. For sets (∅, {floor}, ∅) and (∅, ∅, ∅) the first disagreement is step one with zero-based indexing. Report truncated-horizon there. Even though both sets are empty at the last step, averaging over all three samples would include trajectories from different contact regimes.
