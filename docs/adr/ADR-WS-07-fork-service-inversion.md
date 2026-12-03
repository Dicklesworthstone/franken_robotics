# ADR-WS-07: `ForkService` L-10 Dependency Inversion in `frob-core`

**Status:** Accepted  
**Date:** 2026-12-03  
**Bead:** `N27a-01` (`WP-51`)  
**Cross-references:** Plan §27.3–§27.5, §29.8, §34.3 (L-1, L-10), §35.9, Appendix I.12; `INV-AUTOPSY-02`, `ADR-AUTOPSY-02`

## Context

Three crates across three workspace layers share one fork vocabulary and must fork recorded simulation runs without violating rule L-1 (a crate may depend only on strictly lower layers or strictly lower ranks within its own layer):

- `frob-chronicle` (Layer 6, rank 2) owns the fork *mechanism*: snapshot lookup, state restore, prefix sharing by reference, null-replay verification, and the `run.fork` verb.
- `frob-autopsy` (Layer 5, rank 2) owns the fork *semantics*: the five fork classes, earliest valid fork tick, interventions `do(factor := value)`, and counterfactual attribution.
- `frob-nemesis` (Layer 5, rank 3) and `frob-control` (Layer 4, rank 2) are callers that fork recorded runs for rare-event splitting and sampling-based predictive control.

Because Layer 4 (`frob-control`) and Layer 5 (`frob-autopsy`, `frob-nemesis`) sit strictly below Layer 6 (`frob-chronicle`), none of them may depend on `frob-chronicle` or name any of its types. Under rule L-10, a lower crate reaches a higher-layer service only through a trait defined in `frob-core` (or in the lower crate itself) and registered in `crates/xtask/src/inversions.rs`. The five standing rows of `crates/xtask/src/inversions.rs` (`N34-06`) are fixed at five; every additional inversion requires its own register row backed by an ADR.

## Decision

1. **Place the shared fork vocabulary and `ForkService` in `frob-core::fork` (Layer 0, rank 1).**
   - `frob_core::fork` defines the closed five-variant `ForkClass` enum (`Continuation < Exogenous < Information < ContactAffecting < Structural`), `Intervention`, `FactorPath`, `FieldPath`, `MechanismId`, `StageId`, `CoordId`, `StreamId`, `ForkId`, `ChildKey`, `ForkStep`, `ForkPath`, `WorldAddr`, `ChildAddr`, `NullReplay`, `ForkLabel`, `Sign`, `Perturbation`, `Classified`, `Fork`, `ForkAt`, `ForkRequest`, `SeriesTag`, `StreamMode`, `Horizon`, `ChildSpec`, `ForkPoint`, `ChildBatch`, `ChildVerdict`, and `ChildOutcome` with D0 canonical JSON codecs and zero new dependencies in `frob-core`.
   - `frob_core::fork::ForkService` carries the L-10 marker `// frob:inversion fork-service` and exposes four synchronous, object-safe methods (`classify`, `open`, `spawn`, `outcomes`) taking `&dyn frob_core::ports::JobContext` without expanding `JobContext` itself.
2. **Register `fork-service` in `crates/xtask/src/inversions.rs`:**
   - `id`: `"fork-service"`
   - `trait_path`: `"frob_core::fork::ForkService"`
   - `defining_crate`: `"frob-core"`
   - `allowed_implementors`: `&["frob-chronicle"]`
   - `authority`: `InversionAuthority::Adr("docs/adr/ADR-WS-07-fork-service-inversion.md")`
3. **Wire at the verb layer:** `frob-chronicle` implements `ForkService`; the Layer 6 verb layer links both crates and passes `&dyn ForkService` alongside `&dyn JobContext` to Layer 4 and Layer 5 entry points. If `ForkService` later needs another data record from Layer 6, the fix is a plain data type in `frob-core::fork`, never an upward dependency.

## Rejected Alternatives

1. **Define the fork vocabulary and trait in `frob-chronicle` (Layer 6):** Violates L-1 immediately; `frob-autopsy` (Layer 5), `frob-nemesis` (Layer 5), and `frob-control` (Layer 4) cannot depend on `frob-chronicle` or name its types.
2. **Define the fork vocabulary in `frob-autopsy` (Layer 5) with `frob-chronicle` depending downward on it:** Couples the M2 replay and fork-mechanism path in `frob-chronicle` to a crate whose work package starts at M3, and forces the Layer 4 sampling predictive controller (`frob-control`) to depend upward on Layer 5 (`frob-autopsy`), violating L-1.
3. **Duplicate the fork types in each crate with per-boundary conversions:** Invites the five `ForkClass` variants, wire spellings, and address derivations to drift across crates, whereas the gate register requires a single closed set of five classes defined once.

## Consequences

- `frob-autopsy`, `frob-nemesis`, and `frob-control` depend only on `frob-core::fork` and `frob-core::ports` to invoke recorded-run forks.
- `xtask check-layers` enforces that `ForkService` is defined solely in `frob-core`, implemented solely in `frob-core` (for unit/compile tests) and `frob-chronicle`, and backed by this ADR.
- The L-10 inversion register row count rises by one (from 5 to 6) in the same commit as this ADR and `crates/xtask/tests/inversions.rs`.
