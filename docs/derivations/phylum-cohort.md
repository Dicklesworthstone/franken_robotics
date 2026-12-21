+++
[[row]]
id = "KA-375"
carrier = "N17a-10, BD-170, BD-183"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_cohort_and_reuse"]

[[row]]
id = "KA-376"
carrier = "N17a-03, N17a-10"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_cohort_and_reuse"]
+++

# World identity under packing

KA-375 compares the digest of world w in a homogeneous run to the digest of w in a mixed run on the same backend. Cross 512 designs with three capacities and 100 co-tenancies, for 153,600 comparisons per backend. A capacity-dependent reduction changes binary32 addition. With a = 10⁸, b = −10⁸, c = 1, the rounded sum b + c equals b, so (a + b) + c = 1 while a + (b + c) = 0.

For KA-376 let π permute the slots. Sorting pairs of world address and result by address cancels π exactly. Adding the slot to the result breaks this argument even for two swapped worlds. Host examples witness the defects. Lockstep and device carriers must still compare the actual envelopes.
