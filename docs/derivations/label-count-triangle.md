+++
[[row]]
id = "KA-114"
carrier = "SPEC-C-19, N10b-09"
tests = ["frob-conformance::laws_c19_labels_schedules::l1_common_point", "frob-conformance::laws_c19_labels_schedules::l2_label_count_triangle"]
+++

# Commands shared between variants

KA-114 requires x ≥ 2/3, y ≥ 2/3 and x + y ≤ 1, respectively.
The points (2/3, 2/3), (2/3, 0) and (0, 2/3) witness all pairwise
intersections. The first two constraints imply x + y ≥ 4/3, ruling
out one shared command. A command for the first two variants and a
second for the third give a two-label witness.
