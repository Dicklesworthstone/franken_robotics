+++
[[row]]
id = "KA-115"
carrier = "SPEC-C-19, N10b-09"
tests = ["frob-conformance::laws_c19_labels_schedules::l3_six_events", "frob-conformance::laws_c19_labels_schedules::l4_digest_per_class"]
+++

# Event orders modulo independent swaps

KA-115 TARGET (N10b-09). Six distinct events have 6! = 720 orders.
Within each of three disjoint conflicting pairs, the relative order
cannot change under independent swaps. Each of the eight possible
orientations has 90 interleavings. Calling a delivery independent
of its read merges two different observations and halves the count.
