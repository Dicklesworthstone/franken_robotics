+++
[[row]]
id = "KA-365"
carrier = "N17a-23, BD-285"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_orbit_counts_bruteforce"]

[[row]]
id = "KA-366"
carrier = "N17a-23, BD-285"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_orbit_counts_bruteforce"]
+++

# Hexapod orbits

The six slots are the vertices of a regular hexagon. Each slot has k choices. A permutation with c cycles fixes kᶜ labelings. Averaging those counts gives the number of orbits.

For KA-365 the identity fixes k⁶ labelings. Rotations by one or five slots fix k each, two or four fix k² each, and three fixes k³. Three vertex mirrors fix k⁴ each and three edge mirrors fix k³ each. At k = 10 the sum is 1,034,220. Division by 12 gives 86,185, so enumeration saves a factor of 11.6. Without the six reflections the count is 1,001,220/6 = 166,870. At k = 2 and 3 the full counts are 13 and 92.

For KA-366 the observable group of the front sensor contains only identity and the edge mirror exchanging three pairs. Its count is (10⁶ + 10³)/2 = 500,500. Using the mechanical group would merge distinguishable designs and must raise FROB-REF-161.

Independently, enumerate every six-digit base-k word and keep it exactly when it is minimal among its images. The four-corner check uses identity and three pair swaps. At three colours it gives (3⁴ + 3·3²)/4 = 27 orbits, or (3⁴ + 3²)/2 = 45 with one mirror.
