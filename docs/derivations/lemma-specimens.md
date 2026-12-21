+++
[[row]]
id = "KA-218"
carrier = "N12-34"
tests = [
  "frob-cert::registry::specimens_in_scope",
  "frob-cert::independence_and_cli::source_scan_forbid_unsafe_and_forbidden_imports",
  "frob-cert::lp_primal::standalone_cli_audits_real_stance_bundles_in_an_empty_environment",
  "frob-cert::schema::golden_mutants_manifest_all_match",
]
+++

# KA-218 · Specimens and mutations

For each kind in use, count one acceptance and at least three rejected
mutations of that specimen. Require all four stance mutations as well as
an unknown kind and a changed quantifier to be rejected, with consistent
hashes. A missing kind fails even if all attempted mutations were caught.

N12-34 checks the complete set, the dependency list and replay with an
empty environment. The linked specimen tests cover individual cases.
