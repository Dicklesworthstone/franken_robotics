+++
[[row]]
id = "KA-222"
carrier = "N12-04"
tests = [
  "frob-cert::schema::golden_files_roundtrip",
  "frob-cert::finite_game::standalone_auditor_checks_real_files_offline_and_preserves_canonical_bytes",
]
+++

# KA-222 · Canonical bundle bytes

For each canonical specimen b, parse it, serialize the result and compare
the entire byte sequence to b. The canonical representation fixes key
order and number spellings. Equality of parsed objects alone would miss
both changes. Apply the comparison to every specimen, including docking.
