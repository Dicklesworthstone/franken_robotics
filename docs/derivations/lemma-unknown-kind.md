+++
[[row]]
id = "KA-215"
carrier = "N12-02, N12-03"
tests = [
  "frob-cert::schema::unknown_kind_consistent_hashes_rejects",
]
+++

# KA-215 · Unknown proof kind

Start with a well-formed specimen. Substitute a kind outside the closed
registry and recompute the leaf digest and Merkle root. Membership is
decided before proof dispatch. The expected refusal is FROB-REF-823.
A hash mismatch would leave this check untested.
