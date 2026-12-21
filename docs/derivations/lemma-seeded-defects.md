+++
[[row]]
id = "KA-219"
carrier = "N12-35, BD-364"
tests = [
  "frob-cert::schema::golden_mutants_manifest_all_match",
  "frob-cert::finite_game::all_561_candidate_labels_match_an_independent_integer_oracle",
]
+++

# KA-219 · False certificates

Partition the corpus by the independently determined truth of each claim.
The number of accepted certificates in the false partition must be zero.
Rejecting everything would meet that bound, so the second machine must
also accept every shipped certificate with the original digest.

The mutant manifest and finite-game enumeration provide local controls.
Only N12-35 and BD-364 can supply the second machine's replay.
