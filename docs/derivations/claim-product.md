+++
[[row]]
id = "KA-027"
tests = ["claim_product_weakest_input_worked_case (BD-005)", "claim_product_battery (N00-27)", "verb_boundary_claim_product (BD-308)", "claim_product_e2e (N37-27)"]
carrier = "BD-005, N00-27, BD-308, N37-27"

[[row]]
id = "KA-028"
tests = ["claim_product_compile_fail (BD-005)"]
carrier = "BD-005"

[[row]]
id = "KA-029"
tests = ["claim_product_combine_lattice (BD-005)", "claim_product_combine_battery (N00-27)"]
carrier = "BD-005, N00-27"

[[row]]
id = "KA-030"
tests = ["no_authorization_serialization (BD-005)", "no_authorization_auditor_battery (N00-27)"]
carrier = "BD-005, N00-27"

[[row]]
id = "KA-031"
tests = ["bundle_missing_assumptions_refused (BD-005)", "missing_assumptions_auditor_battery (N00-27)"]
carrier = "BD-005, N00-27"

[[row]]
id = "KA-828"
tests = ["no_authorization_flag_true_refused (N37-23, N37p1-01, BD-303, N37-24)"]
carrier = "N37-23, N37p1-01, BD-303, N37-24"

[[row]]
id = "KA-958"
tests = ["no_authorization_zst_single_inhabitant (N37-23)"]
carrier = "N37-23"

[[row]]
id = "KA-962"
tests = ["no_authorization_canonical_92_bytes_and_banner (N37p1-01, BD-303)"]
carrier = "N37p1-01, BD-303"

[[row]]
id = "KA-214"
carrier = "N12-03, N12-11"
tests = [
  "frob-cert::schema::flag_true_rejects",
]

[[row]]
id = "KA-216"
carrier = "N12-03, N12-11"
tests = [
  "frob-cert::schema::flag_missing_rejects",
]
+++

# Claim Product, `NoAuthorization`, and Bundle Assumptions (`claim-product`, KA-027 to KA-031)

- **Authority:** §8.2, §8.3 rule 6, Appendix M.6, `N00-KA`.
- **Shared fixture & retirement notes:**
  - `KA-027` carries the exact worked case of `BD-308` (M3) and `N37-27` (M3); the safety chapter's
    former tag `SAFE-L11` is retired in favour of `KA-027` (`N37-KA`).
  - `KA-828`, `KA-958`, and `KA-962` (`N37-KA`) share this fixture with `same_as = "KA-030"` and
    append here without writing a second file.

## Design rules verified (`KA-027` to `KA-031`)

- **`KA-027` (worked claim-product case):** Combining a `Certified` kernel group-membership identity,
  an `Estimated` friction card field (`assumed`), and a `Tested` paired anytime-valid study on the GPU
  tier under class `D2` yields a `Design comparison` of class `Estimated` (weakest input: the friction
  field), tier `GPU` (provisional until promoted), and reality scope `no-claim`.
- **`KA-028` (type-level compile-fail invariants):** Three operations do not exist and are pinned by
  compile-fail tests in `BD-005`: (1) conversion from `ClaimProduct` into a `Proved` value,
  (2) a setter mutating `class`, and (3) a public constructor accepting an explicit `class`.
- **`KA-029` (`ClaimProduct::combine`):** `class`, `tier`, and `determinism` take the lattice meet
  (weakest); `scope` takes set intersection; `conditions` takes set union; mismatched quantifier order
  is refused.
- **`KA-030` (`NoAuthorization`):** Every exported artifact serializes `execution_authorized = false`,
  `hardware_safety_signoff = false`, and `sim_to_real_certified = false` as JSON literal `false`, and
  no constructor can produce `true`.
- **`KA-031` (missing assumptions):** `frob-verify` refuses any bundle whose assumption list is missing (§8.3 rule 6).

## Safety authorization rows (`KA-828`, `KA-958`, `KA-962`; `same_as = "KA-030"`)

- **`KA-828`:** Any artifact with one authorization flag set to `true` (or omitted) is refused by importers and `frob-verify` (`GATE-SAFE-01`).
- **`KA-958`:** `NoAuthorization` is zero-sized with one inhabitant whose sole serialization carries all three flags `false` (`GATE-SAFE-01`).
- **`KA-962`:** Canonical serialization is exactly 92 bytes (`{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false}`) and the generated banner matches its golden file byte-for-byte (`GATE-SAFE-01`).
