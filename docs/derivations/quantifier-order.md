+++
[[row]]
id = "KA-032"
tests = ["quantifier_order_distinction (BD-005)", "quantifier_order_auditor_battery (N00-27)"]
carrier = "BD-005, N00-27"

[[row]]
id = "KA-217"
carrier = "N12-03"
tests = [
  "frob-cert::schema::quantifier_reorder_rejects",
  "frob-cert::schema::domain_change_rejects",
  "frob-conformance::ka_registry_lemma::docking_policy_replays_only_with_original_quantifiers",
]
+++

# Quantifier-Order Distinction Fixture (`quantifier-order`, KA-032)

- **Authority:** §8.3 rule 8, Appendix M.6, `N00-KA`.

## Design rule verified (`KA-032`)

On a plant family where every individual build admits a working command (`∀w ∃u`, the easier order)
yet no single command works across all builds simultaneously (`∃u ∀w`, the stronger order):
- The two queries receive distinct verdicts (`∀w ∃u` satisfied, `∃u ∀w` falsified).
- Evidence establishing only the easier order (`∀w ∃u`) is rejected as proof of the stronger order (`∃u ∀w`).
- `frob-verify` rejects a bundle whose recorded quantifier order was altered even when every internal
  digest/hash remains consistent.
