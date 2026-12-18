# Crate Contract: `frob-nemesis`

Layer 5, Rank 3 — Decision plane — Tier Solid+Frontier (`RCB-18`, §13.13, §26, Lever M12; scope cap 10,000 lines of Rust including tests).

## Purpose

`frob-nemesis` implements Lineage-Driven Fault Injection (`ldfi.rs`, §13.13) consuming monotone provenance DNF/CNF formulas (from `AU-05` semiring provenance graphs) to extract minimal physical fault cut-sets (minimal hitting sets) and break coupled multi-factor failure modes in `<= 5` targeted probes instead of blind random fuzzing.

## Inputs

- Monotone provenance formulas (`ProvenanceClause`: sets of factor/sensor/actuator IDs required for a successful execution path) and an oracle closure testing injected fault sets.

## Outputs

- Ranked minimal fault cut-sets (`Vec<BTreeSet<u32>>`), targeted LDFI search result (`LdfiSearchOutcome`) recording exact probe count, discovered minimal failing cut-set, and mode (`ExactCutSet` vs `SobolBudgetFallback`).

## Invariants

- **Strict variable budget (`<= 64` variables):** Whenever a provenance formula spans `> 64` unique perturbation variables, LDFI transparently switches to `LdfiMode::SobolBudgetFallback` rather than risking exponential blowup.
- **Minimal hitting-set soundness:** Every returned cut-set intersects every success-lineage clause, and no proper subset of a returned cut-set hits every clause.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 5, rank 3, decision plane (zero bare `f64` in public signatures; zero upward dependency on Layer-5 rank 8 `frob-mission` or Layer-6 `frob-chronicle`); zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); over-budget inputs return structured `LdfiMode::SobolBudgetFallback`.

## Determinism class

`D0` (Exact) for minimal hitting-set extraction and deterministic LDFI probe ordering.

## Evidence class of outputs

`Tested` for verified minimal cut-sets and 2-factor coupled failure discovery tests.

## Validity domain

- Finite monotone provenance clauses over `u32` factor identifiers.

## Oracles

- Synthetic 16-factor coupled 2-factor failure broken in `<= 5` LDFI probes + `> 64`-variable budget fallback test (`tests/ldfi_cutset.rs`).

## Known gaps

- Multi-step adaptive simulator orchestration hooking live `frob-dyn` rollouts into `ldfi_search` integrates once M1 full-loop CLI links.
