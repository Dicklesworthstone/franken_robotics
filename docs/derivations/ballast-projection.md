+++
[[row]]
id = "KA-127"
carrier = "SPEC-C-22, N10b-12"
tests = ["frob-phylum::laws_c22_projection::p4_ballast_counts", "frob-phylum::laws_c22_projection::p2_equal_key_equal_digest", "frob-phylum::laws_c22_projection::p2_unequal_second_moment_distinct"]

[[row]]
id = "KA-698"
carrier = "BD-285"
tests = ["ka_registry_atelier::equivalent_rows_agree (N28-KA; equivalent to KA-127)"]

[[row]]
id = "KA-648"
carrier = "N25b-14, N25b-17, BD-357, BD-285, N25d-38"
tests = ["ka_registry_augur::shared_fixture_marks_resolve (N25-KA; equivalent to KA-127)"]

[[row]]
id = "KA-367"
carrier = "N17a-26, N17a-25, BD-285"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_ballast_classes_bruteforce"]
+++

# Ballast placements with a fixed read set

KA-127 chooses eight of 24 slots. A rigid body with equal point
masses at those slots uses the count, first moment and second moment.
Starting with (0, 0, 0), each slot x either leaves the key unchanged or
adds (1, x, x²). Grouping the 735,471 placements at count eight gives
24,546 keys. The largest class has 214 members. Omitting the second
moment would merge {1, 4} and {2, 3} even though their squared sums
are 17 and 13. The quotient only applies to the declared observables.

N10b-12 owns the G1 host count. N17a-25 and BD-285 own G5 replay of
merged pairs across all tiers. Equal keys alone cannot establish
bit-identical replay. A single differing digest refutes that claim.

KA-367 uses these same slots. Enumerate increasing eight-element subsets of 1 through 24, collecting the two integer moments in a set. The ratio 735471/24546 rounds to 30.0. Adding the same six other slots to {1, 4} and {2, 3} preserves the difference of four in their second moments. In the small cases, three of eight gives 56 placements and 54 keys, four of twelve gives 495 and 395. The triples {1, 5, 6} and {2, 3, 7} both yield (12, 62).
