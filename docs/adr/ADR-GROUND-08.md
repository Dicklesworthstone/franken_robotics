# ADR-GROUND-08: Sibling Estimators Cross the Airlock as Whole Jobs; Every Output Is Estimated

- **ID:** `ADR-GROUND-08`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, §30.23, `OPEN-GROUND-5`
- **Enforced-by:** `N30a-01, N30a-05, N30a-06`

## Decision

Sibling estimators are invoked through the `frob-fsim` airlock strictly as whole jobs. Every public Ground output is wrapped in `GroundResult<T>::estimated(value, inputs)` and carries evidence class `Estimated` unconditionally (weakest input tier and determinism meet). Open question `OPEN-GROUND-5` (owner: proof-subsystem lead) keeps its fail-closed default: nobody promotes a sibling candidate.

## Reason

Sibling estimators expose estimated candidates only and require an external authenticated authority for any higher evidence class; whole-job calls also insulate Ground from nightly-toolchain coupling.

## Alternative excluded

Exposing a constructor on `GroundResult` that accepts an arbitrary `EvidenceClass`, or linking sibling estimators directly inside `frob-ground`.

## Enforced by

- `N30a-01` (`GroundResult<T>::estimated` sole constructor, `crates/frob-ground/tests/charter.rs`, rustdoc `compile_fail` doctests, and `crates/frob-ground/tests/compile_fail/no_constructor_takes_a_class.rs` verified by `crates/xtask/tests/ground_firewall.rs`).
- `N30a-05` and `N30a-06` (whole-job airlock adapters).
