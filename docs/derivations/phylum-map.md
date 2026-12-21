+++
[[row]]
id = "KA-386"
carrier = "BD-342"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_generator_and_map"]
+++

# Quality-diversity cell merge

KA-386 orders entries lexicographically by score then DesignId. A cell retains the maximum. Swapping two inputs preserves the larger entry, either grouping of three inputs keeps the largest, and merging a cell with itself preserves it. These three identities hold independently per cell. The tie (7, A) and (7, B) with A < B must yield B in either order. Keeping the first arrival yields A in one order and B in the other.
