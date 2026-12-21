+++
[[row]]
id = "KA-221"
carrier = "N12-11, N12-05"
tests = [
  "frob-conformance::cx_part0_8::cx_014_claim_product_weakest_input_wins",
  "frob-cert::schema::class_above_assumption_rejects",
]
+++

# KA-221 · Claim product

A combined claim depends on every factor. It can inherit a class only
when every factor supports at least that class. Consequently the greatest
admissible class is the minimum, including Estimated when the material
card is Estimated and every other input is exact.

Raising the declared class above that bound gives FROB-REF-834. N12-11
and N12-05 also require compile failures for implicit projection and
construction of Proved evidence outside frob-lemma.
